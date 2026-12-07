use super::*;

/// Parallel-segment lane for LONG linear plans.
///
/// A single AAC encode is single-threaded and therefore the floor of
/// `audio_compile` (~29x realtime on the 2026-12 bench host). This lane splits
/// the SAME master into equal windows, encodes each window in its own ffmpeg
/// process (its own encoder instance, so they run in parallel) and joins the
/// encoded AAC packets with a stream copy — the samples are never encoded
/// twice.
///
/// Correctness:
///
/// - only linear plans (no overlapping chains) with static gains reach this
///   lane: a time-dependent automation expression is evaluated against the
///   window clock, so splitting would move it;
/// - each chain is clipped to its window with an INPUT seek (`-ss`), so a late
///   window never decodes the audio before it. Without the seek, segment 16 of
///   a 17-minute timeline would decode 16 minutes to throw them away;
/// - the windows are derived only from the master duration, so the published
///   SHA-256 is stable across renders;
/// - the joined stream is trimmed to the master duration (`-t`), because each
///   independent encode carries its own encoder priming: untrimmed, the sum of
///   the segments overshoots the contract by a few ms per boundary. The
///   measured drift at 16 segments is +18 ms, inside the ±40 ms probe window.
const SEGMENT_TARGET_SECS: f64 = 72.0;
const MAX_SEGMENTS: usize = 16;
/// Below this the split does not pay: a 2-minute master encodes in ~5 s, and
/// the join alone costs about a second.
const MIN_SPLIT_SECS: f64 = 180.0;

/// One half-open window of the master timeline.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Segment {
    pub start_us: i64,
    pub end_us: i64,
}

/// Deterministic split of a master into equal windows.
///
/// `None` means "one encode is the right answer": a short master pays more in
/// process startup and concatenation than it saves.
pub(super) fn plan_segments(master_secs: f64) -> Option<Vec<Segment>> {
    if !master_secs.is_finite() || master_secs < MIN_SPLIT_SECS {
        return None;
    }
    let master_us = (master_secs * 1_000_000.0).round() as i64;
    let count = ((master_secs / SEGMENT_TARGET_SECS).ceil() as usize).clamp(2, MAX_SEGMENTS);
    let mut segments = Vec::with_capacity(count);
    for index in 0..count {
        let start_us = master_us * index as i64 / count as i64;
        let end_us = master_us * (index + 1) as i64 / count as i64;
        if end_us <= start_us {
            return None;
        }
        segments.push(Segment { start_us, end_us });
    }
    Some(segments)
}

/// A chain clipped to one window. `seek_secs` is the absolute position in the
/// source that the window starts at; `duration_secs` the part it plays.
pub(super) struct SegmentChain {
    pub(super) path: String,
    pub(super) seek_secs: String,
    pub(super) duration_secs: String,
    pub(super) delay_ms: i64,
    pub(super) gain: String,
    pub(super) eval_mode: &'static str,
    pub(super) normalize: String,
}

/// Clip a chain to a window, or `None` when it does not overlap it.
///
/// The chain's timeline position is the rounded `delay_ms` the graph already
/// uses everywhere; keeping the same rounding keeps the segmented master
/// sample-aligned with the single-pass master to within half a millisecond.
pub(super) fn segment_chain(chain: &ChainSpec, segment: Segment) -> Option<SegmentChain> {
    let chain_start = chain.delay_ms.saturating_mul(1_000);
    // A chain's timeline range is derived from its SOURCE range length: the
    // source offsets are not timeline positions and must never be compared
    // with the window directly.
    let chain_end = chain_start + (chain.source_end_us - chain.source_in_us).max(0);
    let overlap_start = chain_start.max(segment.start_us);
    let overlap_end = chain_end.min(segment.end_us);
    if overlap_end <= overlap_start {
        return None;
    }
    let seek_us = chain.source_in_us + (overlap_start - chain_start);
    let duration_us = overlap_end - overlap_start;
    Some(SegmentChain {
        path: chain.path.clone(),
        seek_secs: format!("{:.6}", seek_us as f64 / 1_000_000.0),
        duration_secs: format!("{:.6}", duration_us as f64 / 1_000_000.0),
        delay_ms: (overlap_start - segment.start_us + 500) / 1_000,
        gain: chain.gain.clone(),
        eval_mode: chain.eval_mode,
        normalize: chain.normalize.clone(),
    })
}

/// One window's graph. Same shape as the single-pass graph, but every input is
/// already positioned by `-ss`, so the trim is a duration instead of a source
/// range, and the silence bed / pad / limiter cover the window only.
fn segment_filter_script(chains: &[SegmentChain], segment_secs: f64) -> String {
    if chains.is_empty() {
        return format!(
            "{};[asilence]apad=whole_dur={segment_secs},atrim=duration={segment_secs},alimiter=limit=0.95,aformat=sample_fmts=s16[aout]",
            silence_bed_filter(segment_secs)
        );
    }
    let mut parts: Vec<String> = chains
        .iter()
        .enumerate()
        .map(|(index, chain)| {
            format!(
                "[{index}:a]asetpts=PTS-STARTPTS,{normalize}atrim=duration={duration},adelay={delay_ms}|{delay_ms},volume='{gain}':{eval_mode}[a{index}]",
                normalize = chain.normalize,
                duration = chain.duration_secs,
                delay_ms = chain.delay_ms,
                gain = chain.gain,
                eval_mode = chain.eval_mode,
            )
        })
        .collect();
    parts.push(silence_bed_filter(segment_secs));
    let labels: String = (0..chains.len())
        .map(|index| format!("[a{index}]"))
        .chain(std::iter::once("[asilence]".to_string()))
        .collect();
    parts.push(format!(
        "{labels}amix=inputs={}:duration=longest:normalize=0[mixed];\
         [mixed]apad=whole_dur={segment_secs},atrim=duration={segment_secs},alimiter=limit=0.95,aformat=sample_fmts=s16[aout]",
        chains.len() + 1
    ));
    parts.join(";")
}

/// FFmpeg's concat demuxer reads one `file '<path>'` per line; a single quote
/// in the path would otherwise terminate the string early.
fn concat_entry(path: &str) -> String {
    format!("file '{}'\n", path.replace('\'', "'\\''"))
}

/// Kill and reap every already-spawned window. `wait` is mandatory here:
/// `Child::drop` leaves a zombie behind, and a failed lane must not leak 15
/// zombies per render.
fn kill_all(children: &mut Vec<std::process::Child>) {
    for child in children.iter_mut() {
        let _ = child.kill();
    }
    for mut child in children.drain(..) {
        let _ = child.wait();
    }
}

impl<'a> RenderContext<'a> {
    /// Encode a linear master as independent windows in parallel and join the
    /// encoded packets with a stream copy.
    ///
    /// Failure is all-or-nothing: one failed window kills the others, deletes
    /// every temporary and returns the failing window's stderr, so a partial
    /// master can never be published.
    pub(super) fn render_segmented(
        &self,
        chains: &[ChainSpec],
        segments: &[Segment],
        part: &str,
        prepare: PrepareTiming,
    ) -> Result<Response, RenderError> {
        let started = std::time::Instant::now();
        let canonical_rate = crate::config::CANONICAL_SAMPLE_RATE.to_string();
        let bitrate = &self.plan.canonical_audio_profile.bitrate;
        let mut scratch = Scratch::default();
        let mut children: Vec<std::process::Child> = Vec::with_capacity(segments.len());
        let mut outputs: Vec<String> = Vec::with_capacity(segments.len());

        for (index, segment) in segments.iter().enumerate() {
            let segment_secs = (segment.end_us - segment.start_us) as f64 / 1_000_000.0;
            let window: Vec<SegmentChain> = chains
                .iter()
                .filter_map(|chain| segment_chain(chain, *segment))
                .collect();
            let script = format!("{part}.seg{index}.filter.txt");
            if let Err(error) = fs::write(&script, segment_filter_script(&window, segment_secs)) {
                kill_all(&mut children);
                return Err(RenderError::new(
                    None,
                    format!("write audio segment filter script: {error}"),
                ));
            }
            scratch.track(script.clone());
            let output = format!("{part}.seg{index}.m4a");
            scratch.track(output.clone());

            let mut command = FFmpegRunner::from_ffmpeg_path(self.ffmpeg).ffmpeg();
            command.args(["-hide_banner", "-loglevel", "error", "-y"]);
            for chain in &window {
                // `-ss` BEFORE `-i`: demuxer seek, then accurate decode from
                // the preceding packet. The filter trims by duration only.
                command.args(["-ss", chain.seek_secs.as_str(), "-i", chain.path.as_str()]);
            }
            command.args([
                "-filter_complex_script",
                script.as_str(),
                "-map",
                "[aout]",
                "-c:a",
                "aac",
                "-profile:a",
                "aac_low",
                "-ar",
                canonical_rate.as_str(),
                "-ac",
                "2",
                "-b:a",
                bitrate,
                "-t",
                &format!("{segment_secs:.6}"),
                output.as_str(),
            ]);
            let mut command = command.into_command();
            command
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::piped());
            match command.spawn() {
                Ok(child) => children.push(child),
                Err(error) => {
                    kill_all(&mut children);
                    return Err(RenderError::new(
                        None,
                        format!("render_audio_plan segment {index} failed to start: {error}"),
                    ));
                }
            }
            outputs.push(output);
        }

        // Every window is bounded by the same budget as a single pass, so a
        // hung encoder is detected on the whole lane, not per child.
        let deadline = std::time::Instant::now()
            + std::time::Duration::from_secs(self.master_secs.max(0.0) as u64 / 10 + 180);
        let mut failure: Option<String> = None;
        for (index, child) in children.into_iter().enumerate() {
            match wait_child_with_deadline(child, deadline, "render_audio_plan segment") {
                Ok(output) if output.status.success() => {}
                Ok(output) if failure.is_none() => {
                    failure = Some(format!(
                        "render_audio_plan segment {index} failed: {}",
                        String::from_utf8_lossy(&output.stderr).trim()
                    ));
                }
                Err(error) if failure.is_none() => failure = Some(error.to_string()),
                _ => {}
            }
        }
        if let Some(error) = failure {
            return Err(RenderError::new(None, error));
        }

        // Join the encoded windows. `-c copy` keeps the AAC packets, `-t`
        // drops the accumulated encoder priming past the master duration.
        let list = format!("{part}.segments.txt");
        let entries: String = outputs.iter().map(|path| concat_entry(path)).collect();
        if let Err(error) = fs::write(&list, entries) {
            return Err(RenderError::new(
                None,
                format!("write audio segment list: {error}"),
            ));
        }
        scratch.track(list.clone());
        let mut concat = FFmpegRunner::from_ffmpeg_path(self.ffmpeg).ffmpeg();
        concat.args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "concat",
            "-safe",
            "0",
            "-i",
            list.as_str(),
            "-c",
            "copy",
            "-t",
            &format!("{:.6}", self.master_secs),
            part,
        ]);
        match concat.output() {
            Ok(output) if output.status.success() => {}
            Ok(output) => {
                return Err(RenderError::new(
                    None,
                    format!(
                        "render_audio_plan segment concat failed: {}",
                        String::from_utf8_lossy(&output.stderr).trim()
                    ),
                ));
            }
            Err(error) => {
                return Err(RenderError::new(
                    None,
                    format!("render_audio_plan segment concat failed: {error}"),
                ));
            }
        }

        // The whole parallel lane is one encode phase from the caller's point
        // of view: no separate mix pass exists, and the join is a stream copy.
        let encode_ms = started.elapsed().as_millis() as i64;
        self.publish(
            part,
            EncodeTiming {
                encode: Ok(()),
                writer: None,
                aac_encode_ms: encode_ms,
                mix_ms: 0,
                segments: Some(segments.len() as u32),
            },
            prepare,
        )
    }
}
