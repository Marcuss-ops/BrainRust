//! End-to-end tests for the combined-audio render (`render_audio_plan`) on
//! the parallel stem fan-out path: the compiled plan is split into stems,
//! mixed concurrently to lossless PCM and encoded to the canonical AAC-LC
//! master in ONE encode.
//!
//! These tests drive the production dispatcher (`process`) over synthetic
//! lavfi fixtures, then inspect the real output with ffprobe/ffmpeg and the
//! certified response metadata: exactly one AAC encode, measured stage
//! timings, a deterministic master, a pinned silent master for a
//! silence-only plan, and fail-closed cleanup with no temporaries left.

use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn ffmpeg_available() -> bool {
    Command::new("ffmpeg")
        .arg("-version")
        .output()
        .map(|output| output.status.success())
        .unwrap_or(false)
}

fn work_dir(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join(".cache")
        .join("render-audio-plan-tests")
        .join(name);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create test directory");
    dir
}

/// Mono 24 kHz voiceover (non-canonical: the graph must normalize it) and a
/// stereo 44.1 kHz BGM bed — the two source shapes the mix policy supports.
fn make_assets(dir: &Path) -> (String, String) {
    let vo = dir.join("vo.m4a");
    let status = Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=330:duration=3",
            "-ar",
            "24000",
            "-ac",
            "1",
            "-c:a",
            "aac",
            vo.to_str().unwrap(),
        ])
        .status()
        .expect("generate voiceover fixture");
    assert!(status.success());
    let bgm = dir.join("bgm.mp3");
    let status = Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=110:duration=6",
            "-ar",
            "44100",
            "-ac",
            "2",
            "-c:a",
            "libmp3lame",
            bgm.to_str().unwrap(),
        ])
        .status()
        .expect("generate BGM fixture");
    assert!(status.success());
    (
        vo.to_string_lossy().into_owned(),
        bgm.to_string_lossy().into_owned(),
    )
}

/// The canonical compiled plan: [SILENCE 1s | VOICEOVER 2s | SILENCE 1s]
/// plus a 4s BGM event ducked under the voiceover track, 26 automations
/// semantics covered by the unit tests — here one triggered duck and one
/// fade keep the real graph on the automation path.
fn compiled_plan() -> Value {
    json!({
        "audio_plan_version": "compiled-audio-plan.v2",
        "duration_us": 4_000_000i64,
        "master_duration_us": 4_000_000i64,
        "tracks": [
            {
                "track_id": "voiceover",
                "role": "VOICEOVER",
                "events": [
                    {"event_id": "sil-1", "type": "SILENCE", "asset_id": null,
                     "timeline_start_us": 0, "duration_us": 1_000_000,
                     "source_in_us": 0, "source_duration_us": 0,
                     "use_original_audio": false, "gain_db": 0.0},
                    {"event_id": "vo-1", "type": "VOICEOVER", "asset_id": "vo",
                     "timeline_start_us": 1_000_000, "duration_us": 2_000_000,
                     "source_in_us": 0, "source_duration_us": 2_000_000,
                     "use_original_audio": false, "gain_db": 0.0},
                    {"event_id": "sil-2", "type": "SILENCE", "asset_id": null,
                     "timeline_start_us": 3_000_000, "duration_us": 1_000_000,
                     "source_in_us": 0, "source_duration_us": 0,
                     "use_original_audio": false, "gain_db": 0.0}
                ]
            },
            {
                "track_id": "bed",
                "role": "BGM",
                "events": [
                    {"event_id": "bgm-1", "type": "BGM", "asset_id": "bgm",
                     "timeline_start_us": 0, "duration_us": 4_000_000,
                     "source_in_us": 0, "source_duration_us": 4_000_000,
                     "use_original_audio": false, "gain_db": -18.0}
                ]
            }
        ],
        "background_music": [],
        "sfx": [],
        "automation": [
            {"target_track_id": "bed", "target_layer": "",
             "trigger_track_id": "voiceover",
             "start_us": 0, "end_us": 4_000_000,
             "gain_db": -12.0, "attack_us": 120_000, "release_us": 350_000},
            {"target_track_id": "bed", "target_layer": "", "trigger_track_id": "",
             "start_us": 0, "end_us": 2_000_000,
             "gain_db": -18.0, "attack_us": 200_000, "release_us": 200_000}
        ],
        "canonical_audio_profile": {
            "codec": "aac", "profile": "lc", "sample_rate": 48000,
            "channels": 2, "channel_layout": "stereo", "bitrate": "128k"
        }
    })
}

fn request(output: &str, plan: Value, assets: Value) -> pipelinegen_muscles::Request {
    serde_json::from_value(json!({
        "version": "mediaexec.v2",
        "operation": "render_audio_plan",
        "ffmpeg_path": "ffmpeg",
        "output_path": output,
        "audio_plan": plan,
        "audio_assets": assets,
    }))
    .expect("decode render_audio_plan request")
}

fn response_value(response: &impl serde::Serialize) -> Value {
    serde_json::to_value(response).expect("encode render_audio_plan response")
}

fn probe_field(path: &str, field: &str) -> String {
    let output = Command::new("ffprobe")
        .args([
            "-v",
            "quiet",
            "-select_streams",
            "a:0",
            "-show_entries",
            &format!("stream={field}"),
            "-of",
            "csv=p=0",
            path,
        ])
        .output()
        .expect("run ffprobe");
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

fn mean_volume_db(path: &str) -> f64 {
    let output = Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-nostats",
            "-i",
            path,
            "-af",
            "volumedetect",
            "-f",
            "null",
            "-",
        ])
        .output()
        .expect("run volumedetect");
    let text = String::from_utf8_lossy(&output.stderr);
    for line in text.lines() {
        if let Some(rest) = line.split("mean_volume: ").nth(1) {
            let value = rest.split_whitespace().next().unwrap_or("");
            if value == "-inf" {
                return f64::NEG_INFINITY;
            }
            return value.parse().expect("parse mean_volume");
        }
    }
    panic!("volumedetect reported no mean_volume for {path}: {text}");
}

fn assert_no_temporaries(dir: &Path) {
    for entry in fs::read_dir(dir).expect("list test directory") {
        let name = entry
            .expect("read entry")
            .file_name()
            .to_string_lossy()
            .into_owned();
        assert!(
            !name.contains(".stem") && !name.contains(".filter") && !name.contains(".part"),
            "temporary artifact left behind: {name}"
        );
    }
}

#[test]
fn render_audio_plan_fans_out_stems_and_encodes_the_master_once() {
    if !ffmpeg_available() {
        return;
    }
    let dir = work_dir("fanout");
    let (vo, bgm) = make_assets(&dir);
    let output = dir.join("master.m4a");
    let response = response_value(&pipelinegen_muscles::process(request(
        output.to_str().unwrap(),
        compiled_plan(),
        json!([
            {"asset_id": "vo", "path": vo},
            {"asset_id": "bgm", "path": bgm}
        ]),
    )));
    assert_eq!(response["ok"], json!(true), "error: {}", response["error"]);

    // Contract metadata: the master is AAC-encoded exactly ONCE; the stem
    // fan-out is a measured mix phase; every stage carries its wall time.
    let metadata = &response["metadata"];
    assert_eq!(metadata["audio_encode_passes"], json!(1), "{metadata}");
    assert!(
        metadata["mix_ms"].as_i64().unwrap_or(-1) >= 0,
        "mix_ms must be a measured phase: {metadata}"
    );
    assert!(
        metadata["aac_encode_ms"].as_i64().unwrap_or(0) > 0,
        "{metadata}"
    );
    assert!(metadata["probe_ms"].as_i64().unwrap_or(0) > 0, "{metadata}");
    assert!(metadata["hash_ms"].as_i64().unwrap_or(0) > 0, "{metadata}");
    let digest = metadata["final_audio_sha256"].as_str().unwrap_or("");
    assert_eq!(digest.len(), 64, "{metadata}");
    assert!(
        digest
            .chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()),
        "sha256 must be lowercase hex: {digest}"
    );
    let duration = metadata["duration_sec"].as_f64().unwrap_or(0.0);
    assert!((duration - 4.0).abs() <= 0.040, "duration {duration}");

    // Canonical output contract.
    let path = output.to_str().unwrap();
    assert_eq!(probe_field(path, "codec_name"), "aac");
    assert_eq!(probe_field(path, "profile"), "LC");
    assert_eq!(probe_field(path, "sample_rate"), "48000");
    assert_eq!(probe_field(path, "channels"), "2");

    // The fan-out must actually mix audible material — a silent master would
    // pass duration/codec checks but betray a broken stem sum.
    let mean = mean_volume_db(path);
    assert!(mean > -60.0 && mean < 0.0, "master mean volume {mean} dB");

    assert_no_temporaries(&dir);
}

#[test]
fn render_audio_plan_master_is_deterministic_across_renders() {
    if !ffmpeg_available() {
        return;
    }
    let dir = work_dir("deterministic");
    let (vo, bgm) = make_assets(&dir);
    let assets = json!([
        {"asset_id": "vo", "path": vo},
        {"asset_id": "bgm", "path": bgm}
    ]);
    let mut digests = Vec::new();
    for name in ["one.m4a", "two.m4a"] {
        let output = dir.join(name);
        let response = response_value(&pipelinegen_muscles::process(request(
            output.to_str().unwrap(),
            compiled_plan(),
            assets.clone(),
        )));
        assert_eq!(response["ok"], json!(true), "error: {}", response["error"]);
        digests.push(
            response["metadata"]["final_audio_sha256"]
                .as_str()
                .unwrap_or_default()
                .to_string(),
        );
    }
    assert_eq!(
        digests[0], digests[1],
        "fan-out must replay deterministically"
    );
    assert_eq!(digests[0].len(), 64);
    assert_no_temporaries(&dir);
}

#[test]
fn render_audio_plan_silence_only_plan_renders_pinned_silence() {
    if !ffmpeg_available() {
        return;
    }
    let dir = work_dir("silence");
    let (vo, _) = make_assets(&dir);
    let output = dir.join("silent.m4a");
    let plan = json!({
        "audio_plan_version": "compiled-audio-plan.v2",
        "duration_us": 2_000_000i64,
        "tracks": [
            {
                "track_id": "voiceover",
                "role": "VOICEOVER",
                "events": [
                    {"event_id": "sil-1", "type": "SILENCE", "asset_id": null,
                     "timeline_start_us": 0, "duration_us": 2_000_000,
                     "source_in_us": 0, "source_duration_us": 0,
                     "use_original_audio": false, "gain_db": 0.0}
                ]
            }
        ],
        "canonical_audio_profile": {
            "codec": "aac", "profile": "lc", "sample_rate": 48000,
            "channels": 2, "channel_layout": "stereo", "bitrate": "128k"
        }
    });
    let response = response_value(&pipelinegen_muscles::process(request(
        output.to_str().unwrap(),
        plan,
        json!([{"asset_id": "vo", "path": vo}]),
    )));
    assert_eq!(response["ok"], json!(true), "error: {}", response["error"]);
    assert_eq!(response["metadata"]["audio_encode_passes"], json!(1));
    let duration = response["metadata"]["duration_sec"].as_f64().unwrap_or(0.0);
    assert!((duration - 2.0).abs() <= 0.040, "duration {duration}");
    // Digital silence through AAC sits at the encoder's noise floor
    // (about -91 dB, the same sentinel the loudness fixtures use), not at
    // -inf: a silence-only plan must land there and nowhere near audible.
    let mean = mean_volume_db(output.to_str().unwrap());
    assert!(
        mean <= -80.0,
        "a silence-only plan must render silence: {mean} dB"
    );
    assert_no_temporaries(&dir);
}

#[test]
fn render_audio_plan_cut_clip_origin_range_narrated_then_fixed_uses_physical_window() {
    if !ffmpeg_available() {
        return;
    }
    let dir = work_dir("cut-clip-narrated-fixed");
    let clip = dir.join("7BVZlFKYz3k_main_07_part01.m4a");
    let status = Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=220:duration=60.01",
            "-ar",
            "48000",
            "-ac",
            "2",
            "-c:a",
            "aac",
            clip.to_str().unwrap(),
        ])
        .status()
        .expect("generate the already-cut 60.010s clip fixture");
    assert!(status.success());

    // The parent-video coordinates 706000..766000ms are deliberately absent
    // from seeks. Both scenes address the physical cut file from 0ms; the
    // first event is ducked under narration and the second is protected as a
    // fixed/no_voiceover cutaway.
    let output = dir.join("master.m4a");
    let plan = json!({
        "audio_plan_version": "compiled-audio-plan.v2",
        "duration_us": 119_820_000i64,
        "master_duration_us": 119_820_000i64,
        "tracks": [
            {
                "track_id": "voiceover",
                "role": "VOICEOVER",
                "events": [{
                    "event_id": "contesto-10-vo",
                    "type": "VOICEOVER",
                    "asset_id": "narration",
                    "timeline_start_us": 0,
                    "duration_us": 60_010_000i64,
                    "source_in_us": 0,
                    "source_duration_us": 60_010_000i64,
                    "use_original_audio": false,
                    "gain_db": 0.0
                }]
            },
            {
                "track_id": "clip-audio",
                "role": "CLIP_AUDIO",
                "events": [
                    {
                        "event_id": "contesto-10-clip",
                        "type": "CLIP_AUDIO",
                        "asset_id": "cut-clip",
                        "timeline_start_us": 0,
                        "duration_us": 60_010_000i64,
                        "source_in_us": 0,
                        "source_duration_us": 60_010_000i64,
                        "use_original_audio": true,
                        "gain_db": -8.0
                    },
                    {
                        "event_id": "saviano-documenti-10-clip",
                        "type": "CLIP_AUDIO",
                        "asset_id": "cut-clip",
                        "timeline_start_us": 60_010_000i64,
                        "duration_us": 59_810_000i64,
                        "source_in_us": 0,
                        "source_duration_us": 59_810_000i64,
                        "use_original_audio": true,
                        "protected_original_audio": true,
                        "gain_db": 0.0
                    }
                ]
            }
        ],
        "canonical_audio_profile": {
            "codec": "aac", "profile": "lc", "sample_rate": 48000,
            "channels": 2, "channel_layout": "stereo", "bitrate": "128k"
        }
    });
    let response = response_value(&pipelinegen_muscles::process(request(
        output.to_str().unwrap(),
        plan,
        json!([
            {"asset_id": "cut-clip", "path": clip.to_string_lossy()},
            {"asset_id": "narration", "path": clip.to_string_lossy()}
        ]),
    )));
    assert_eq!(response["ok"], json!(true), "error: {}", response["error"]);
    let duration = probe_field(output.to_str().unwrap(), "duration");
    let duration = duration.parse::<f64>().expect("parse output duration");
    assert!(
        (duration - 119.82).abs() <= 0.08,
        "rendered audio duration {duration}s must match the narrated + fixed scene plan"
    );
    assert_no_temporaries(&dir);
}

/// A `voiceover_only` longform master is ONE layer of non-overlapping events:
/// intro clip + scenes back to back, silence only where the plan leaves gaps.
/// This is the shape the single-pass lane exists for.
fn linear_longform_plan(master_us: i64, scene_us: i64, scenes: usize) -> Value {
    let events: Vec<Value> = (0..scenes)
        .map(|index| {
            json!({
                "event_id": format!("scene-{index:02}"),
                "type": "VOICEOVER",
                "asset_id": "vo-long",
                "timeline_start_us": index as i64 * scene_us,
                "duration_us": scene_us,
                "source_in_us": 0,
                "source_duration_us": scene_us,
                "use_original_audio": false,
                "gain_db": 0.0
            })
        })
        .collect();
    json!({
        "audio_plan_version": "compiled-audio-plan.v2",
        "duration_us": master_us,
        "master_duration_us": master_us,
        "tracks": [
            {"track_id": "voiceover", "role": "VOICEOVER", "events": events}
        ],
        "canonical_audio_profile": {
            "codec": "aac", "profile": "lc", "sample_rate": 48000,
            "channels": 2, "channel_layout": "stereo", "bitrate": "128k"
        }
    })
}

/// Canonical 48 kHz stereo voiceover fixture of `secs` seconds. Real speech is
/// never digitally silent, so the encode cost this measures is representative:
/// AAC at 128k on this host runs at roughly 25-30x realtime.
fn make_long_voiceover(dir: &Path, secs: u32) -> String {
    let path = dir.join(format!("vo-{secs}s.m4a"));
    let status = Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            &format!("sine=frequency=330:duration={secs}"),
            "-ar",
            "48000",
            "-ac",
            "2",
            "-c:a",
            "aac",
            path.to_str().unwrap(),
        ])
        .status()
        .expect("generate long voiceover fixture");
    assert!(status.success());
    path.to_string_lossy().into_owned()
}

/// The anti-regression guard for ticket 08: a linear plan must never fall back
/// to the stem fan-out (named FIFOs + raw PCM round trip). The structural
/// assertions are time-independent on purpose; the wall budget lives in the
/// ignored longform benchmark below, where it is measured on an idle host.
#[test]
fn render_audio_plan_linear_plan_skips_the_stem_fanout() {
    if !ffmpeg_available() {
        return;
    }
    let dir = work_dir("linear-single-pass");
    let vo = make_long_voiceover(&dir, 60);
    let output = dir.join("master.m4a");
    let plan = linear_longform_plan(120_000_000, 60_000_000, 2);
    let response = response_value(&pipelinegen_muscles::process(request(
        output.to_str().unwrap(),
        plan,
        json!([{"asset_id": "vo-long", "path": vo}]),
    )));
    assert_eq!(response["ok"], json!(true), "error: {}", response["error"]);
    let metadata = &response["metadata"];
    assert_eq!(metadata["audio_encode_passes"], json!(1), "{metadata}");
    // One ffmpeg pass means there is no mix phase to report: the consumer
    // sums mix_ms + aac_encode_ms, so a non-zero mix_ms would double-count.
    assert_eq!(metadata["mix_ms"], json!(0), "{metadata}");
    assert!(
        metadata["aac_encode_ms"].as_i64().unwrap_or(0) > 0,
        "{metadata}"
    );
    let duration = metadata["duration_sec"].as_f64().unwrap_or(0.0);
    assert!((duration - 120.0).abs() <= 0.040, "duration {duration}");
    assert_no_temporaries(&dir);
    assert_eq!(probe_field(output.to_str().unwrap(), "codec_name"), "aac");
}

/// A long linear plan is encoded as parallel windows and joined with a stream
/// copy: same master contract, N independent AAC encoders. This is the lane
/// that removes the single-threaded encoder floor from `audio_compile`.
#[test]
fn render_audio_plan_longform_linear_plan_encodes_in_parallel_segments() {
    if !ffmpeg_available() {
        return;
    }
    // The bounded block mixer is opt-in through this variable; the parallel
    // segment lane only runs when it is enabled.
    std::env::set_var("PIPELINE_MUSCLES_AUDIO_BLOCK_MIXER", "1");
    let dir = work_dir("linear-segments");
    let vo = make_long_voiceover(&dir, 60);
    // 4 minutes: ceil(240 / 72) = 4 windows of 60 s.
    let plan = linear_longform_plan(240_000_000, 60_000_000, 4);
    let mut digests = Vec::new();
    for name in ["one.m4a", "two.m4a"] {
        let output = dir.join(name);
        let response = response_value(&pipelinegen_muscles::process(request(
            output.to_str().unwrap(),
            plan.clone(),
            json!([{"asset_id": "vo-long", "path": vo}]),
        )));
        assert_eq!(response["ok"], json!(true), "error: {}", response["error"]);
        let metadata = &response["metadata"];
        assert_eq!(metadata["audio_encode_segments"], json!(4), "{metadata}");
        // Every sample is still encoded exactly once; the join is a packet copy.
        assert_eq!(metadata["audio_encode_passes"], json!(1), "{metadata}");
        assert_eq!(metadata["mix_ms"], json!(0), "{metadata}");
        let duration = metadata["duration_sec"].as_f64().unwrap_or(0.0);
        assert!((duration - 240.0).abs() <= 0.040, "duration {duration}");
        assert_eq!(probe_field(output.to_str().unwrap(), "codec_name"), "aac");
        digests.push(
            metadata["final_audio_sha256"]
                .as_str()
                .unwrap_or_default()
                .to_string(),
        );
    }
    assert_eq!(
        digests[0], digests[1],
        "parallel windows must replay byte-for-byte"
    );
    assert_eq!(digests[0].len(), 64);
    assert_no_temporaries(&dir);
}

/// A short plan stays on the single-pass lane: the split would cost more in
/// process startup and join than it saves.
#[test]
fn render_audio_plan_short_linear_plan_stays_single_pass() {
    if !ffmpeg_available() {
        return;
    }
    let dir = work_dir("linear-short-single-pass");
    let vo = make_long_voiceover(&dir, 60);
    let output = dir.join("master.m4a");
    let response = response_value(&pipelinegen_muscles::process(request(
        output.to_str().unwrap(),
        linear_longform_plan(120_000_000, 60_000_000, 2),
        json!([{"asset_id": "vo-long", "path": vo}]),
    )));
    assert_eq!(response["ok"], json!(true), "error: {}", response["error"]);
    assert_eq!(response["metadata"]["audio_encode_segments"], Value::Null);
    assert_eq!(response["metadata"]["audio_encode_passes"], json!(1));
}

/// Benchmark from ticket 08, run on demand:
///
/// ```text
/// cargo test -p pipelinegen-muscles --test render_audio_plan \
///   render_audio_plan_longform_linear_benchmark -- --ignored --nocapture
/// ```
///
/// It renders a realistic 19m10s `voiceover_only` master (5 scenes of 230s,
/// no BGM, no automation) and prints the measured phases. The budget asserts
/// only what the lane controls (one pass, zero mix phase); the encoder floor
/// is reported so a host regression is visible without failing CI.
#[test]
#[ignore = "longform benchmark: run with --ignored --nocapture"]
fn render_audio_plan_longform_linear_benchmark() {
    if !ffmpeg_available() {
        return;
    }
    let dir = work_dir("longform-linear-benchmark");
    let vo = make_long_voiceover(&dir, 230);
    let output = dir.join("master.m4a");
    let plan = linear_longform_plan(1_150_000_000, 230_000_000, 5);
    let started = std::time::Instant::now();
    let response = response_value(&pipelinegen_muscles::process(request(
        output.to_str().unwrap(),
        plan,
        json!([{"asset_id": "vo-long", "path": vo}]),
    )));
    let wall_ms = started.elapsed().as_millis() as i64;
    assert_eq!(response["ok"], json!(true), "error: {}", response["error"]);
    let metadata = &response["metadata"];
    let encode_ms = metadata["aac_encode_ms"].as_i64().unwrap_or(-1);
    println!(
        "19m10s linear master: wall_ms={wall_ms} aac_encode_ms={encode_ms} segments={} mix_ms={} prepare_ms={} probe_ms={} hash_ms={} speed={:.1}x",
        metadata["audio_encode_segments"],
        metadata["mix_ms"],
        metadata["prepare_ms"],
        metadata["probe_ms"],
        metadata["hash_ms"],
        1150.0 / (wall_ms as f64 / 1000.0),
    );
    assert_eq!(metadata["audio_encode_passes"], json!(1), "{metadata}");
    // ceil(1150 / 72) = 16 windows, the lane's ceiling.
    assert_eq!(metadata["audio_encode_segments"], json!(16), "{metadata}");
    assert_eq!(metadata["mix_ms"], json!(0), "{metadata}");
    assert!(encode_ms > 0, "{metadata}");
    assert!(
        wall_ms < 8_000,
        "the parallel lane must keep a 19-minute master under 8 s, measured {wall_ms} ms"
    );
    let duration = metadata["duration_sec"].as_f64().unwrap_or(0.0);
    assert!((duration - 1150.0).abs() <= 0.040, "duration {duration}");
    assert_eq!(probe_field(output.to_str().unwrap(), "codec_name"), "aac");
    assert_no_temporaries(&dir);
}

#[test]
fn render_audio_plan_fails_closed_on_a_short_source_without_temporaries() {
    if !ffmpeg_available() {
        return;
    }
    let dir = work_dir("failclosed");
    let (_, bgm) = make_assets(&dir);
    let output = dir.join("master.m4a");
    let plan = json!({
        "audio_plan_version": "compiled-audio-plan.v2",
        "duration_us": 4_000_000i64,
        "tracks": [
            {
                "track_id": "bed",
                "role": "BGM",
                "events": [
                    {"event_id": "bgm-1", "type": "BGM", "asset_id": "bgm",
                     "timeline_start_us": 0, "duration_us": 4_000_000,
                     "source_in_us": 0, "source_duration_us": 8_000_000,
                     "use_original_audio": false, "gain_db": -18.0}
                ]
            }
        ],
        "canonical_audio_profile": {
            "codec": "aac", "profile": "lc", "sample_rate": 48000,
            "channels": 2, "channel_layout": "stereo", "bitrate": "128k"
        }
    });
    let response = response_value(&pipelinegen_muscles::process(request(
        output.to_str().unwrap(),
        plan,
        json!([{"asset_id": "bgm", "path": bgm}]),
    )));
    assert_eq!(response["ok"], json!(false));
    let error = response["error"].as_str().unwrap_or("");
    for expected in [
        "event_id=bgm-1",
        "asset_id=bgm",
        "source_in_us=0",
        "required_end_us=8000000",
        "probed_duration_us=",
        "tolerance_ms=40",
    ] {
        assert!(error.contains(expected), "missing {expected:?}: {error}");
    }
    assert!(
        !output.exists(),
        "a failed render must not publish an output"
    );
    assert_no_temporaries(&dir);
}
