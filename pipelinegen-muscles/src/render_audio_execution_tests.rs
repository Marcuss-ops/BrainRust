use super::{
    bgm_loudness_trim_db, duck_envelope, event_filter, fade_envelope, final_mix_script,
    linear_gain, linear_plan, loudness_trim_filter, parse_volumedetect_mean, part_path,
    partition_stems,
    segmented::{
        block_mixer_enabled_from, plan_segments, segment_chain, segment_filter_script, Segment,
        SegmentChain,
    },
    silence_bed_filter, single_pass_filter_script, source_normalize, stem_count_from,
    stem_filter_script, track_gain_expr, volume_eval_mode, Automation, ChainSpec, PrepareTiming,
    RenderContext, SourceProbe, BGM_SOURCE_LOUDNESS_TARGET_DB, STEM_FANOUT,
};

fn chain(path: &str) -> ChainSpec {
    ChainSpec {
        path: path.to_string(),
        source_in_us: 0,
        source_end_us: 1_000_000,
        delay_samples: 0,
        gain: "1.000000".to_string(),
        eval_mode: "eval=once",
        normalize: String::new(),
    }
}

/// One continuous voiceover timeline: every event starts where the previous
/// one ended, which is the 2026-12-03 shape that paid a 277 s mix + 277 s AAC
/// round trip through the stem FIFOs for 47 minutes of speech.
fn linear_chains(count: usize, event_ms: i64) -> Vec<ChainSpec> {
    (0..count)
        .map(|index| {
            let mut c = chain("voice.mp3");
            c.source_end_us = event_ms * 1000;
            c.delay_samples = index as i64 * event_ms * 48;
            c
        })
        .collect()
}

#[test]
fn plan_segments_splits_a_long_master_into_contiguous_windows() {
    let segments = plan_segments(1_050.125).expect("a 17.5-minute master must split");
    // ceil(1050.125 / 72) = 15 windows, one ffmpeg each.
    assert_eq!(segments.len(), 15);
    assert_eq!(segments[0].start_sample, 0);
    assert_eq!(segments.last().unwrap().end_sample, 50_406_000);
    for pair in segments.windows(2) {
        assert_eq!(
            pair[0].end_sample, pair[1].start_sample,
            "windows must be contiguous"
        );
    }
    for segment in &segments {
        assert!(segment.end_sample > segment.start_sample);
        // Equal split on the canonical sample grid.
        assert_eq!(segment.end_sample - segment.start_sample, 3_360_400);
    }
    // Deterministic: the same master always produces the same windows.
    assert_eq!(segments, plan_segments(1_050.125).unwrap());
}

#[test]
fn plan_segments_keeps_short_masters_in_one_encode() {
    assert!(plan_segments(120.0).is_none());
    assert!(plan_segments(179.999).is_none());
    assert_eq!(plan_segments(180.0).map(|segments| segments.len()), Some(3));
    // The lane is bounded: an hour-long master still uses at most 16 windows.
    assert_eq!(
        plan_segments(3_600.0).map(|segments| segments.len()),
        Some(16)
    );
}

#[test]
fn block_mixer_is_opt_in_until_longform_benchmark_gate_passes() {
    assert!(!block_mixer_enabled_from(None));
    assert!(!block_mixer_enabled_from(Some("0")));
    assert!(!block_mixer_enabled_from(Some("false")));
    assert!(block_mixer_enabled_from(Some("1")));
    assert!(block_mixer_enabled_from(Some("true")));
}

#[test]
fn segment_chain_clips_to_the_window_and_seeks_into_the_source() {
    let mut chain = chain("/tmp/voice.m4a");
    chain.delay_samples = 4_800_000; // starts at 100 s on the timeline
    chain.source_in_us = 0;
    chain.source_end_us = 50_000_000; // plays 50 s of source
                                      // Window 120..192 s: the chain overlaps with its last 30 s, and the source
                                      // seek must skip the 20 s the window already played.
    let clipped = segment_chain(
        &chain,
        Segment {
            start_sample: 5_760_000,
            end_sample: 9_216_000,
        },
    )
    .expect("overlap must clip");
    assert_eq!(clipped.delay_samples, 0);
    assert_eq!(clipped.seek_secs, "20.000000000");
    assert_eq!(clipped.duration_samples, 1_440_000);
    // A window outside the chain clips to nothing.
    assert!(segment_chain(
        &chain,
        Segment {
            start_sample: 0,
            end_sample: 4_800_000,
        },
    )
    .is_none());
}

#[test]
fn segmented_filter_keeps_absolute_automation_time_and_defers_limiter() {
    let segment = Segment {
        start_sample: 4_800_000,
        end_sample: 5_280_000,
    };
    let chains = [SegmentChain {
        path: "/tmp/bgm.wav".into(),
        seek_secs: "100.000000000".into(),
        duration_samples: 480_000,
        delay_samples: 0,
        gain: "0.25*if(between(t,101.000000,105.000000),0.5,1)".into(),
        eval_mode: "eval=frame",
        normalize: String::new(),
    }];
    let graph = segment_filter_script(&chains, segment);
    assert!(graph.contains("adelay=0S|0S"), "{graph}");
    assert!(graph.contains("asetpts=PTS+100.000000000/TB"), "{graph}");
    assert!(
        graph.contains("volume='0.25*if(between(t,101.000000,105.000000),0.5,1)':eval=frame"),
        "{graph}"
    );
    assert!(graph.contains("asetpts=PTS-100.000000000/TB"), "{graph}");
    assert!(graph.contains("atrim=end_sample=480000"), "{graph}");
    assert!(
        !graph.contains("alimiter"),
        "limiter state must span all blocks: {graph}"
    );
}

#[test]
fn pcm_blocks_match_one_pass_mix_and_publish_one_aac_encode() {
    use std::io::Read;

    if std::process::Command::new("ffmpeg")
        .arg("-version")
        .output()
        .is_err()
    {
        return;
    }
    let root = std::env::temp_dir().join(format!(
        "pipelinegen-audio-block-parity-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let voice = root.join("voice.wav");
    let bgm = root.join("bgm.wav");
    for (frequency, path) in [(440, &voice), (880, &bgm)] {
        let output = std::process::Command::new("ffmpeg")
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                &format!("sine=frequency={frequency}:sample_rate=48000:duration=180"),
                "-ac",
                "2",
                "-c:a",
                "pcm_s16le",
                path.to_str().unwrap(),
            ])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "fixture generation: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let plan: crate::render_audio_plan::Plan = serde_json::from_value(serde_json::json!({
        "audio_plan_version": "compiled-audio-plan.v2",
        "duration_us": 180_000_000,
        "tracks": [{"track_id":"voice","role":"voiceover","events":[]}],
        "canonical_audio_profile": {
            "codec":"aac","profile":"LC","sample_rate":48000,
            "channels":2,"channel_layout":"stereo","bitrate":"192k"
        }
    }))
    .unwrap();
    let chains = vec![
        ChainSpec {
            path: voice.to_string_lossy().into_owned(),
            source_in_us: 0,
            source_end_us: 180_000_000,
            delay_samples: 0,
            gain: "0.5".into(),
            eval_mode: "eval=once",
            normalize: String::new(),
        },
        ChainSpec {
            path: bgm.to_string_lossy().into_owned(),
            source_in_us: 0,
            source_end_us: 180_000_000,
            delay_samples: 0,
            gain: "0.2*if(between(t,60.000000,120.000000),0.25,1)".into(),
            eval_mode: "eval=frame",
            normalize: String::new(),
        },
    ];
    let no_assets = std::collections::HashMap::new();
    let segmented_path = root.join("segmented.m4a");
    let single_path = root.join("single.m4a");
    let segmented_context = RenderContext {
        output: segmented_path.to_str().unwrap(),
        plan: &plan,
        master_secs: 180.0,
        by_id: &no_assets,
        ffmpeg: "ffmpeg",
    };
    let segmented = segmented_context
        .render_segmented(
            &chains,
            &plan_segments(180.0).unwrap(),
            &part_path(segmented_path.to_str().unwrap()),
            PrepareTiming {
                prepare_ms: 0,
                loudness_ms: 0,
            },
        )
        .unwrap_or_else(|error| panic!("sample-block mix failed: {}", error.message));
    let single_context = RenderContext {
        output: single_path.to_str().unwrap(),
        plan: &plan,
        master_secs: 180.0,
        by_id: &no_assets,
        ffmpeg: "ffmpeg",
    };
    let single = single_context
        .render_single_pass(
            &chains,
            &part_path(single_path.to_str().unwrap()),
            PrepareTiming {
                prepare_ms: 0,
                loudness_ms: 0,
            },
        )
        .unwrap_or_else(|error| panic!("single-pass reference failed: {}", error.message));
    assert!(
        segmented.ok,
        "segmented render failed: {:?}",
        segmented.error
    );
    assert!(single.ok, "single-pass render failed: {:?}", single.error);
    let metadata = segmented.metadata.unwrap();
    assert_eq!(metadata.audio_encode_passes, Some(1));
    assert_eq!(metadata.audio_encode_segments, Some(3));
    assert_eq!(
        metadata.audio_recipe_version.as_deref(),
        Some("sample-block-mix.v1")
    );
    assert_eq!(metadata.sample_rate, Some(48_000));
    assert_eq!(metadata.channels, Some(2));
    eprintln!(
        "audio_block_fixture_seconds=180 blocks=3 segmented_mix_ms={:?} segmented_encode_ms={:?} single_mix_ms={:?} single_encode_ms={:?}",
        metadata.mix_ms,
        metadata.aac_encode_ms,
        single.metadata.as_ref().and_then(|value| value.mix_ms),
        single.metadata.as_ref().and_then(|value| value.aac_encode_ms),
    );

    let decode = |input: &std::path::Path, output: &std::path::Path| {
        let result = std::process::Command::new("ffmpeg")
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-y",
                "-i",
                input.to_str().unwrap(),
                "-f",
                "f32le",
                "-ar",
                "48000",
                "-ac",
                "2",
                output.to_str().unwrap(),
            ])
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "decode: {}",
            String::from_utf8_lossy(&result.stderr)
        );
    };
    let segmented_pcm = root.join("segmented.f32");
    let single_pcm = root.join("single.f32");
    decode(&segmented_path, &segmented_pcm);
    decode(&single_path, &single_pcm);
    let left_len = std::fs::metadata(&segmented_pcm).unwrap().len();
    let right_len = std::fs::metadata(&single_pcm).unwrap().len();
    assert_eq!(left_len, right_len, "decoded duration/sample count differs");
    let mut left = std::fs::File::open(&segmented_pcm).unwrap();
    let mut right = std::fs::File::open(&single_pcm).unwrap();
    let mut left_buf = vec![0u8; 256 * 1024];
    let mut right_buf = vec![0u8; left_buf.len()];
    let (mut squared_error, mut samples, mut peak_error) = (0.0f64, 0u64, 0.0f32);
    loop {
        let count = left.read(&mut left_buf).unwrap();
        if count == 0 {
            break;
        }
        right.read_exact(&mut right_buf[..count]).unwrap();
        for (a, b) in left_buf[..count]
            .chunks_exact(4)
            .zip(right_buf[..count].chunks_exact(4))
        {
            let error = (f32::from_le_bytes(a.try_into().unwrap())
                - f32::from_le_bytes(b.try_into().unwrap()))
            .abs();
            squared_error += f64::from(error * error);
            samples += 1;
            peak_error = peak_error.max(error);
        }
    }
    let rms_error = (squared_error / samples as f64).sqrt();
    assert!(
        rms_error <= 0.002 && peak_error <= 0.03,
        "PCM parity: rms={rms_error}, peak={peak_error}"
    );
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn linear_plan_accepts_contiguous_events() {
    assert!(linear_plan(&linear_chains(47, 60_000)));
}

#[test]
fn linear_plan_rejects_overlapping_events() {
    let mut chains = linear_chains(3, 10_000);
    chains[2].delay_samples = 15_000 * 48; // overlaps the second event [10s, 20s)
    assert!(!linear_plan(&chains));
}

#[test]
fn linear_plan_rejects_an_empty_plan() {
    assert!(!linear_plan(&[]));
}

#[test]
fn linear_plan_rejects_more_inputs_than_the_single_pass_bound() {
    assert!(!linear_plan(&linear_chains(129, 1_000)));
}

#[test]
fn single_pass_graph_sums_events_without_stems() {
    let chains = linear_chains(2, 5_000);
    let graph = single_pass_filter_script(&chains, 10.0);
    assert!(graph.contains("amix=inputs=3"), "graph = {graph}");
    assert!(
        graph.contains("[1:a]atrim"),
        "each input keeps its own event chain: {graph}"
    );
    assert!(graph.contains("[aout]"), "graph = {graph}");
    assert!(
        graph.contains("alimiter=limit=0.95"),
        "one limiter on the total mix: {graph}"
    );
}

#[test]
fn fade_envelope_ramps_from_and_to_silence() {
    // Gate A's contract: 800ms fade-in, 1000ms fade-out over [0,25s).
    let expr = fade_envelope(0, 25_000_000, 800_000, 1_000_000);
    assert!(
        expr.starts_with("if(between(t,0.000000,25.000000),"),
        "envelope must be unity outside its window: {expr}"
    );
    assert!(
        expr.contains("min(min((t-0.000000)/0.800000,(25.000000-t)/1.000000),1)"),
        "envelope must ramp from silence and back: {expr}"
    );
}

#[test]
fn fade_envelope_without_ramps_is_unity() {
    assert_eq!(fade_envelope(0, 10_000_000, 0, 0), "1");
}

#[test]
fn duck_envelope_holds_ratio_with_edge_ramps() {
    // Duck to -28dB against a -18dB base over [0,15s): 120ms attack,
    // 350ms release.
    let ratio = 10f64.powf((-28.0 - -18.0) / 20.0);
    let expr = duck_envelope(0, 15_000_000, 120_000, 350_000, ratio);
    assert!(
        expr.contains("1+(0.316228-1)*min((t-0.000000)/0.120000,1)"),
        "attack must ramp base→duck: {expr}"
    );
    assert!(
        expr.contains("if(lt(t,14.650000),0.316228,"),
        "the ducked level must hold between the ramps: {expr}"
    );
    assert!(
        expr.contains("0.316228+(1-0.316228)*min((15.000000-t)/0.350000,1)"),
        "release must ramp duck→base: {expr}"
    );
}

#[test]
fn duck_envelope_without_ramps_is_the_plain_step() {
    let expr = duck_envelope(5_000_000, 9_000_000, 0, 0, 0.25);
    assert_eq!(
        expr, "if(between(t,5.000000,9.000000),0.250000,1)",
        "zero attack/release must keep the historical step semantics"
    );
}

#[test]
fn track_gain_expr_multiplies_the_static_gain_by_every_targeting_envelope() {
    let fade = Automation {
        target_track_id: "bgm".into(),
        target_layer: String::new(),
        trigger_track_id: String::new(),
        start_us: 0,
        end_us: 25_000_000,
        gain_db: -18.0,
        attack_us: 800_000,
        release_us: 1_000_000,
    };
    let duck = Automation {
        target_track_id: "bgm".into(),
        target_layer: String::new(),
        trigger_track_id: "voiceover".into(),
        start_us: 0,
        end_us: 15_000_000,
        gain_db: -28.0,
        attack_us: 120_000,
        release_us: 350_000,
    };
    let expr = track_gain_expr(-18.0, &[(&fade, false), (&duck, true)]);
    assert!(expr.starts_with("0.125893*"), "static gain first: {expr}");
    assert!(
        expr.contains("if(between(t,0.000000,25.000000)"),
        "fade shape: {expr}"
    );
    assert!(
        expr.contains("0.316228"),
        "duck ratio is relative to the base gain: {expr}"
    );
}

#[test]
fn event_filter_plays_only_the_declared_source_range_once() {
    // The fundamental expansion's 2nd BGM event ([20s, 40s), source
    // restarting from 0) must be a single atrim of exactly [0,20s)
    // delayed to 20s — the whole 20s source played once, never looped.
    let filter = event_filter(1, 0, 20_000_000, 960_000, "0.063096", "eval=once", "");
    assert!(filter.contains("atrim=start=0:end=20,"), "{filter}");
    assert!(filter.contains("adelay=960000S|960000S"), "{filter}");
    assert!(filter.contains("volume='0.063096':eval=once"), "{filter}");
    assert!(filter.ends_with("[a1]"), "{filter}");
}

#[test]
fn event_filter_keeps_eval_frame_for_automated_gains() {
    // An event whose gain expression depends on absolute output time
    // (duck/fade automation targeting its track) must keep eval=frame:
    // only the per-frame evaluation makes between(t, ...) windows land
    // at the declared absolute positions after the adelay.
    let filter = event_filter(
        1,
        0,
        20_000_000,
        960_000,
        "0.063096*if(between(t,0.000000,15.000000),0.316228,1)",
        "eval=frame",
        "",
    );
    assert!(
        filter
            .contains("volume='0.063096*if(between(t,0.000000,15.000000),0.316228,1)':eval=frame"),
        "{filter}"
    );
    assert!(filter.contains("adelay=960000S|960000S"), "{filter}");
}

#[test]
fn event_filter_truncates_the_last_loop_event_not_the_source() {
    // The fundamental expansion's 4th event covers [60s, 75s): a 15s
    // trim from the same 20s source, delayed to 60s. Rust renders the
    // declared 15s — it never plays the whole 20s source again nor
    // loops it to fill the timeline.
    let filter = event_filter(3, 0, 15_000_000, 2_880_000, "0.063096", "eval=once", "");
    assert!(filter.contains("atrim=start=0:end=15,"), "{filter}");
    assert!(filter.contains("adelay=2880000S|2880000S"), "{filter}");
}

#[test]
fn event_filter_applies_declared_source_trim_for_sfx() {
    // An SFX with source_in_ms=250, duration_ms=900 is trimmed to the
    // declared [0.25s, 1.15s) slice of its source — the source is never
    // played beyond the compiled event.
    let filter = event_filter(0, 250_000, 1_150_000, 576_000, "0.398107", "eval=once", "");
    assert!(filter.contains("atrim=start=0.25:end=1.15,"), "{filter}");
    assert!(filter.contains("adelay=576000S|576000S"), "{filter}");
}

#[test]
fn event_filter_never_invents_a_loop() {
    // The renderer must never add a loop/aloop/stream_loop filter: a
    // compiled plan carries N explicit events for N repeats, and Rust
    // executes them verbatim.
    for filter in [
        event_filter(0, 0, 20_000_000, 0, "0.063096", "eval=once", ""),
        event_filter(3, 0, 15_000_000, 2_880_000, "0.063096", "eval=frame", ""),
    ] {
        assert!(!filter.contains("loop"), "filter must never loop: {filter}");
    }
}

#[test]
fn source_normalize_skips_conversion_for_canonical_assets() {
    let canonical = SourceProbe {
        duration_sec: 10.0,
        sample_rate: Some(48000),
        channels: Some(2),
        channel_layout: Some("stereo".into()),
    };
    assert_eq!(source_normalize(&canonical), "");
}

#[test]
fn source_normalize_keeps_conversion_for_non_canonical_assets() {
    // Mono 24 kHz voiceover: must be resampled AND upmixed to stereo.
    let voiceover = SourceProbe {
        duration_sec: 10.0,
        sample_rate: Some(24000),
        channels: Some(1),
        channel_layout: Some("mono".into()),
    };
    assert_eq!(
        source_normalize(&voiceover),
        "aresample=48000,aformat=channel_layouts=stereo,"
    );
    // Stereo 44.1 kHz BGM: resample needed.
    let bgm = SourceProbe {
        duration_sec: 10.0,
        sample_rate: Some(44100),
        channels: Some(2),
        channel_layout: Some("stereo".into()),
    };
    assert_eq!(
        source_normalize(&bgm),
        "aresample=48000,aformat=channel_layouts=stereo,"
    );
    // 48 kHz 2ch with unknown layout: pin the stereo layout explicitly.
    let ambiguous = SourceProbe {
        duration_sec: 10.0,
        sample_rate: Some(48000),
        channels: Some(2),
        channel_layout: None,
    };
    assert_eq!(
        source_normalize(&ambiguous),
        "aresample=48000,aformat=channel_layouts=stereo,"
    );
}

#[test]
fn event_filter_skips_normalize_for_canonical_sources() {
    let filter = event_filter(1, 0, 20_000_000, 960_000, "0.063096", "eval=once", "");
    assert!(!filter.contains("aresample"), "{filter}");
    assert!(!filter.contains("aformat"), "{filter}");
    assert!(
        filter.contains("asetpts=PTS-STARTPTS,adelay=960000S|960000S"),
        "{filter}"
    );
}

#[test]
fn event_filter_normalizes_non_canonical_sources() {
    let filter = event_filter(
        1,
        0,
        20_000_000,
        960_000,
        "0.063096",
        "eval=once",
        "aresample=48000,aformat=channel_layouts=stereo,",
    );
    assert!(
            filter.contains("asetpts=PTS-STARTPTS,aresample=48000,aformat=channel_layouts=stereo,adelay=960000S|960000S"),
            "{filter}"
        );
}

#[test]
fn volume_eval_mode_is_frame_only_with_automation() {
    // Static gains (no targeting entries) evaluate once; any automation
    // envelope references t and must re-evaluate per frame.
    assert_eq!(volume_eval_mode(false), "eval=once");
    assert_eq!(volume_eval_mode(true), "eval=frame");
}

#[test]
fn linear_gain_maps_zero_db_to_unity() {
    assert_eq!(linear_gain(0.0), "1.000000");
}

#[test]
fn linear_gain_maps_policy_duck_levels() {
    assert_eq!(linear_gain(-12.0), "0.251189");
    assert_eq!(linear_gain(-18.0), "0.125893");
    assert_eq!(linear_gain(-24.0), "0.063096");
}

#[test]
fn linear_gain_is_never_negative() {
    for db in [-30.0, -18.0, -6.0, 0.0, 3.0, 12.0] {
        let value: f64 = linear_gain(db).parse().unwrap();
        assert!(value.is_finite() && value > 0.0);
    }
}

#[test]
fn bgm_loudness_trim_lands_any_source_at_the_canonical_target() {
    // The bed's whole point: a full-scale tone (-3 dB mean), a curated
    // quiet bed (-37 dB mean) and a hot source all end up entering the
    // mix at the SAME loudness, so BackgroundMusicGainDB is
    // source-independent.
    for mean_db in [-3.0, -37.0, -18.0, 0.0] {
        let trim = bgm_loudness_trim_db(mean_db).expect("finite mean must trim");
        assert!(
            ((mean_db + trim) - BGM_SOURCE_LOUDNESS_TARGET_DB).abs() < 1e-9,
            "mean {mean_db} dB + trim {trim} must reach {BGM_SOURCE_LOUDNESS_TARGET_DB} dB"
        );
    }
}

#[test]
fn bgm_loudness_trim_is_clamped_to_the_headroom_budget() {
    // A near-silent source must not be boosted more than ±24 dB: the
    // clamp keeps its noise floor from rising into audibility, and
    // keeps a loud source from eating the limiter's headroom.
    let silence = bgm_loudness_trim_db(-91.0).expect("finite mean must trim");
    assert_eq!(silence, 24.0);
    let loud = bgm_loudness_trim_db(6.0).expect("finite mean must trim");
    assert_eq!(loud, -24.0);
}

#[test]
fn bgm_loudness_trim_fails_open_on_non_finite_measurement() {
    // volumedetect reports digital silence as -inf: no trim, the
    // render proceeds exactly as it did before normalization existed.
    assert_eq!(bgm_loudness_trim_db(f64::NEG_INFINITY), None);
    assert_eq!(bgm_loudness_trim_db(f64::NAN), None);
}

#[test]
fn parse_volumedetect_mean_reads_the_mean_line() {
    let stderr = b"[Parsed_volumedetect_0 @ 0x0] n_samples: 480000\n\n[Parsed_volumedetect_0 @ 0x0] mean_volume: -23.4 dB\n[Parsed_volumedetect_0 @ 0x0] max_volume: -3.0 dB\n";
    assert_eq!(parse_volumedetect_mean(stderr), Some(-23.4));
}

#[test]
fn parse_volumedetect_mean_fails_open_on_silence_or_missing_stat() {
    assert_eq!(
        parse_volumedetect_mean(b"[Parsed_volumedetect_0] mean_volume: -inf dB\n"),
        None
    );
    assert_eq!(parse_volumedetect_mean(b"no volumedetect here\n"), None);
}

#[test]
fn loudness_trim_filter_is_a_volume_fragment_for_the_normalize_prefix() {
    assert_eq!(loudness_trim_filter(-19.99), "volume=-19.990000dB,");
    // The fragment must compose into the event filter chain before
    // adelay without disturbing the canonical volume expression.
    let filter = event_filter(
        0,
        0,
        10_000_000,
        0,
        "0.5",
        "eval=once",
        &loudness_trim_filter(-20.0),
    );
    assert!(
        filter.contains("volume=-20.000000dB,adelay=0S|0S"),
        "{filter}"
    );
    assert!(filter.contains("volume='0.5':eval=once"), "{filter}");
}

// ── Stem fan-out ──────────────────────────────────────────────────────

#[test]
fn stem_count_caps_the_fanout_and_shrinks_with_the_chain_count() {
    assert_eq!(stem_count_from(0, None), 0);
    assert_eq!(stem_count_from(1, None), 1);
    assert_eq!(stem_count_from(STEM_FANOUT - 1, None), STEM_FANOUT - 1);
    assert_eq!(stem_count_from(58, None), STEM_FANOUT);
    // The host override is clamped to the chain count and must be >= 1.
    assert_eq!(stem_count_from(58, Some(8)), 8);
    assert_eq!(stem_count_from(2, Some(8)), 2);
    assert_eq!(stem_count_from(58, Some(0)), STEM_FANOUT);
}

#[test]
fn partition_stems_cover_every_chain_exactly_once() {
    let chains: Vec<ChainSpec> = (0..7).map(|index| chain(&format!("p{index}"))).collect();
    let stems = partition_stems(chains, 3);
    assert_eq!(stems.len(), 3);
    let mut seen: Vec<String> = stems.iter().flatten().map(|c| c.path.clone()).collect();
    seen.sort();
    assert_eq!(
        seen,
        (0..7).map(|index| format!("p{index}")).collect::<Vec<_>>()
    );
    // Round-robin balances the stems to within one chain.
    let sizes: Vec<usize> = stems.iter().map(Vec::len).collect();
    assert_eq!(sizes, vec![3, 2, 2]);
}

#[test]
fn partition_stems_with_zero_chains_is_empty() {
    assert!(partition_stems(Vec::new(), 0).iter().all(Vec::is_empty));
}
#[test]
fn stem_filter_script_remaps_stream_indices_to_stem_local_inputs() {
    // A stem's argv only opens ITS sources: a stem carrying global
    // chains 0 and 2 must reference [0:a]/[1:a] — its own two argv
    // positions — with matching stem-local output labels, never [2:a].
    let stems = partition_stems(vec![chain("a"), chain("b"), chain("c")], 2);
    assert_eq!(stems[0].len(), 2);
    let script = stem_filter_script(&stems[0], 10.0);
    assert!(script.contains("[0:a]atrim=start=0:end=1"), "{script}");
    assert!(script.contains("[1:a]atrim=start=0:end=1"), "{script}");
    assert!(!script.contains("[2:a]"), "{script}");
    assert!(
        script.contains("[a0][a1][asilence]amix=inputs=3"),
        "{script}"
    );
}

#[test]
fn stem_filter_script_sums_chains_plus_silence_and_pins_the_master() {
    let script = stem_filter_script(&[chain("a"), chain("b")], 10.0);
    assert!(script.contains("anullsrc=r=48000:cl=stereo"), "{script}");
    assert!(
        script.contains("amix=inputs=3:duration=longest:normalize=0[mixed]"),
        "{script}"
    );
    assert!(
        script.contains("apad=whole_dur=10,atrim=duration=10[astem]"),
        "{script}"
    );
    // The limiter belongs to the final pass over the TOTAL mix only.
    assert!(!script.contains("alimiter"), "{script}");
}

#[test]
fn final_mix_script_pins_the_master_and_limits_the_total_mix_once() {
    for count in 0..=3 {
        let script = final_mix_script(count, 5.5);
        assert!(
                script.contains(
                    "apad=whole_dur=5.5,atrim=duration=5.5,alimiter=limit=0.95,aformat=sample_fmts=s16[aout]"
                ),
                "{script}"
            );
        assert_eq!(script.matches("alimiter").count(), 1, "{script}");
        // The s16 conversion belongs to the encode boundary only — the
        // stems themselves stay lossless float.
        assert_eq!(script.matches("aformat").count(), 1, "{script}");
    }
    assert!(
        final_mix_script(2, 5.5).contains("amix=inputs=2"),
        "{}",
        final_mix_script(2, 5.5)
    );
    // A plan with no audible events renders pure silence, still pinned.
    assert!(final_mix_script(0, 5.5).contains(&silence_bed_filter(5.5)));
}
