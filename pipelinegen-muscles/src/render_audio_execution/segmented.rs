use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Parallel PCM blocks followed by ONE continuous limiter and AAC encode.
/// Blocks are sample-counted, emitted as lossless f32le, and fed to the final
/// encoder in order. The batch size bounds temporary disk/RAM and FFmpeg jobs.
const SEGMENT_TARGET_SECS: f64 = 72.0;
const MAX_SEGMENTS: usize = 16;
const MIN_SPLIT_SECS: f64 = 180.0;
const DEFAULT_BLOCK_WORKERS: usize = 4;
const MAX_BLOCK_WORKERS: usize = 4;

pub(super) fn block_mixer_enabled_from(value: Option<&str>) -> bool {
    value.is_some_and(|value| {
        matches!(
            value.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "yes"
        )
    })
}

pub(super) fn block_mixer_enabled() -> bool {
    block_mixer_enabled_from(
        std::env::var("PIPELINE_MUSCLES_AUDIO_BLOCK_MIXER")
            .ok()
            .as_deref(),
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Segment {
    pub start_sample: i64,
    pub end_sample: i64,
}

pub(super) fn plan_segments(master_secs: f64) -> Option<Vec<Segment>> {
    if !master_secs.is_finite() || master_secs < MIN_SPLIT_SECS {
        return None;
    }
    let rate = crate::config::CANONICAL_SAMPLE_RATE;
    let total_samples = (master_secs * rate as f64).round() as i64;
    if total_samples <= 0 {
        return None;
    }
    let count = ((master_secs / SEGMENT_TARGET_SECS).ceil() as usize).clamp(2, MAX_SEGMENTS);
    let mut segments = Vec::with_capacity(count);
    for index in 0..count {
        let start_sample = total_samples * index as i64 / count as i64;
        let end_sample = total_samples * (index + 1) as i64 / count as i64;
        if end_sample <= start_sample {
            return None;
        }
        segments.push(Segment {
            start_sample,
            end_sample,
        });
    }
    Some(segments)
}

pub(super) struct SegmentChain {
    pub(super) path: String,
    pub(super) seek_secs: String,
    pub(super) duration_samples: i64,
    pub(super) delay_samples: i64,
    pub(super) gain: String,
    pub(super) eval_mode: &'static str,
    pub(super) normalize: String,
}

pub(super) fn segment_chain(chain: &ChainSpec, segment: Segment) -> Option<SegmentChain> {
    let chain_start = chain.delay_samples;
    let chain_duration = timeline_us_to_samples((chain.source_end_us - chain.source_in_us).max(0));
    let chain_end = chain_start.saturating_add(chain_duration);
    let overlap_start = chain_start.max(segment.start_sample);
    let overlap_end = chain_end.min(segment.end_sample);
    if overlap_end <= overlap_start {
        return None;
    }
    let rate = crate::config::CANONICAL_SAMPLE_RATE;
    let source_offset_samples = overlap_start - chain_start;
    let seek_secs =
        chain.source_in_us as f64 / 1_000_000.0 + source_offset_samples as f64 / rate as f64;
    Some(SegmentChain {
        path: chain.path.clone(),
        seek_secs: format!("{seek_secs:.9}"),
        duration_samples: overlap_end - overlap_start,
        delay_samples: overlap_start - segment.start_sample,
        gain: chain.gain.clone(),
        eval_mode: chain.eval_mode,
        normalize: chain.normalize.clone(),
    })
}

pub(super) fn segment_filter_script(chains: &[SegmentChain], segment: Segment) -> String {
    let segment_samples = segment.end_sample - segment.start_sample;
    let rate = crate::config::CANONICAL_SAMPLE_RATE as f64;
    let offset_secs = segment.start_sample as f64 / rate;
    let mut parts = Vec::with_capacity(chains.len() + 2);
    for (index, chain) in chains.iter().enumerate() {
        parts.push(format!(
            "[{index}:a]asetpts=PTS-STARTPTS,{normalize}atrim=end_sample={duration},adelay={delay}S|{delay}S,asetpts=PTS+{offset_secs:.9}/TB,volume='{gain}':{eval_mode},asetpts=PTS-{offset_secs:.9}/TB[a{index}]",
            normalize = chain.normalize,
            duration = chain.duration_samples,
            delay = chain.delay_samples,
            gain = chain.gain,
            eval_mode = chain.eval_mode,
        ));
    }
    // A canonical silence input fixes the output sample clock even when this
    // block contains no source chain.
    parts.push(format!(
        "anullsrc=r={}:cl=stereo,atrim=end_sample={segment_samples}[asilence]",
        crate::config::CANONICAL_SAMPLE_RATE
    ));
    // Place [asilence] FIRST in amix so a delayed [a0] never truncates the block
    // on FFmpeg 7.0.2-static.
    let labels: String = std::iter::once("[asilence]".to_string())
        .chain((0..chains.len()).map(|index| format!("[a{index}]")))
        .collect();
    parts.push(format!(
        "{labels}amix=inputs={}:duration=longest:normalize=0[mixed];[mixed]apad,atrim=end_sample={segment_samples},aformat=sample_fmts=flt:channel_layouts=stereo[aout]",
        chains.len() + 1
    ));
    parts.join(";")
}

fn block_worker_count() -> usize {
    std::env::var("PIPELINE_MUSCLES_AUDIO_BLOCK_WORKERS")
        .ok()
        .and_then(|value| value.parse::<usize>().ok())
        .filter(|value| *value > 0)
        .unwrap_or(DEFAULT_BLOCK_WORKERS)
        .min(MAX_BLOCK_WORKERS)
}

fn render_pcm_block(
    ffmpeg: &str,
    chains: &[ChainSpec],
    segment: Segment,
    part: &str,
    index: usize,
) -> Result<(String, String), String> {
    let segment_chains: Vec<SegmentChain> = chains
        .iter()
        .filter_map(|chain| segment_chain(chain, segment))
        .collect();
    let script_path = format!("{part}.block{index}.filter.txt");
    let output_path = format!("{part}.block{index}.f32");
    fs::write(
        &script_path,
        segment_filter_script(&segment_chains, segment),
    )
    .map_err(|error| format!("write PCM block filter {index}: {error}"))?;
    let mut command = FFmpegRunner::from_ffmpeg_path(ffmpeg).ffmpeg();
    command.args(["-hide_banner", "-loglevel", "error", "-y"]);
    for chain in &segment_chains {
        command.args(["-ss", chain.seek_secs.as_str(), "-i", chain.path.as_str()]);
    }
    command.args([
        "-filter_complex_script",
        script_path.as_str(),
        "-map",
        "[aout]",
        "-c:a",
        "pcm_f32le",
        "-ar",
        &crate::config::CANONICAL_SAMPLE_RATE.to_string(),
        "-ac",
        "2",
        "-f",
        "f32le",
        output_path.as_str(),
    ]);
    let output = command.output().map_err(|error| error.to_string())?;
    if !output.status.success() {
        fs::remove_file(&script_path).ok();
        fs::remove_file(&output_path).ok();
        return Err(format!(
            "PCM block {index} failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let expected_bytes = (segment.end_sample - segment.start_sample) as u64 * 2 * 4;
    let actual_bytes = fs::metadata(&output_path)
        .map_err(|error| {
            fs::remove_file(&script_path).ok();
            fs::remove_file(&output_path).ok();
            format!("stat PCM block {index}: {error}")
        })?
        .len();
    if actual_bytes != expected_bytes {
        fs::remove_file(&script_path).ok();
        fs::remove_file(&output_path).ok();
        return Err(format!(
            "PCM block {index} has {actual_bytes} bytes, expected {expected_bytes} for exact sample count"
        ));
    }
    Ok((script_path, output_path))
}

/// Owns the final streaming encoder (ffmpeg reading `pipe:0`). On an early
/// return the `Drop` impl kills the process tree, waits and removes the
/// partial artifact exactly once.
struct FinalEncoder {
    child: Option<std::process::Child>,
    pid: u32,
    part: String,
}

impl FinalEncoder {
    fn new(
        ffmpeg: &str,
        rate: &str,
        total_samples: i64,
        bitrate: &str,
        master_secs: f64,
        part: &str,
    ) -> Result<Self, RenderError> {
        let mut encode = FFmpegRunner::from_ffmpeg_path(ffmpeg).ffmpeg();
        encode.args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "f32le",
            "-ar",
            rate,
            "-ac",
            "2",
            "-i",
            "pipe:0",
        ]);
        encode.args([
            "-af",
            &format!(
                "atrim=end_sample={total_samples},alimiter=limit=0.95,aformat=sample_fmts=s16"
            ),
            "-c:a",
            "aac",
            "-profile:a",
            "aac_low",
            "-ar",
            rate,
            "-ac",
            "2",
            "-b:a",
            bitrate,
            "-t",
            &master_secs.to_string(),
            part,
        ]);
        let mut command = encode.into_command();
        command
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped());
        let child = command.spawn().map_err(|error| {
            RenderError::new(None, format!("start final audio encoder: {error}"))
        })?;
        let pid = child.id();
        Ok(Self {
            child: Some(child),
            pid,
            part: part.to_string(),
        })
    }

    fn take_stdin(&mut self) -> Option<std::process::ChildStdin> {
        self.child.as_mut()?.stdin.take()
    }

    /// Closes stdin and waits for the encoder within the deadline. On timeout
    /// the partial artifact is removed here; on success it stays for publish.
    fn finish(mut self, deadline: std::time::Instant) -> std::io::Result<std::process::Output> {
        drop(self.take_stdin());
        let child = self.child.take().expect("encoder already finished");
        let result = wait_child_with_deadline(child, deadline, "final audio limiter/AAC encode");
        if result.is_err() {
            let _ = fs::remove_file(&self.part);
        }
        result
    }
}

impl Drop for FinalEncoder {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            crate::process::kill_process_tree(self.pid);
            let _ = child.wait();
            let _ = fs::remove_file(&self.part);
        }
    }
}

/// Runs the PCM blocks of `[base, end)` concurrently and returns the results
/// ordered by their original index.
type PcmBatchEntry = (usize, Result<(String, String), String>);

fn render_pcm_batch(
    ffmpeg: &str,
    chains: &[ChainSpec],
    segments: &[Segment],
    part: &str,
    base: usize,
    end: usize,
) -> Vec<PcmBatchEntry> {
    let next = AtomicUsize::new(base);
    let results = std::sync::Mutex::new(Vec::<PcmBatchEntry>::new());
    std::thread::scope(|scope| {
        for _ in base..end {
            let next = &next;
            let results = &results;
            scope.spawn(move || loop {
                let index = next.fetch_add(1, Ordering::Relaxed);
                if index >= end {
                    break;
                }
                let result = render_pcm_block(ffmpeg, chains, segments[index], part, index);
                results.lock().unwrap().push((index, result));
            });
        }
    });
    let mut batch = results.into_inner().unwrap();
    batch.sort_by_key(|(index, _)| *index);
    batch
}

impl<'a> RenderContext<'a> {
    /// Mixes independent, sample-aligned windows concurrently. Each window is
    /// lossless PCM; only the final streaming pass owns limiter state and AAC.
    pub(super) fn render_segmented(
        &self,
        chains: &[ChainSpec],
        segments: &[Segment],
        part: &str,
        prepare: PrepareTiming,
    ) -> Result<Response, RenderError> {
        let started = std::time::Instant::now();
        let rate = crate::config::CANONICAL_SAMPLE_RATE.to_string();
        let total_samples = segments
            .last()
            .map(|segment| segment.end_sample)
            .unwrap_or(0);
        let mut encoder = FinalEncoder::new(
            self.ffmpeg,
            &rate,
            total_samples,
            &self.plan.canonical_audio_profile.bitrate,
            self.master_secs,
            part,
        )?;
        let mut encoder_stdin = encoder.take_stdin().ok_or_else(|| {
            RenderError::new(None, "final audio encoder stdin unavailable".to_string())
        })?;
        let workers = block_worker_count();
        let mut scratch = Scratch::default();
        for base in (0..segments.len()).step_by(workers) {
            let end = (base + workers).min(segments.len());
            let batch = render_pcm_batch(self.ffmpeg, chains, segments, part, base, end);
            if let Some((index, Err(error))) = batch.iter().find(|(_, result)| result.is_err()) {
                for (_, result) in &batch {
                    if let Ok((script, pcm)) = result {
                        fs::remove_file(script).ok();
                        fs::remove_file(pcm).ok();
                    }
                }
                return Err(RenderError::new(
                    None,
                    format!("audio block {index}: {error}"),
                ));
            }
            for (_, result) in batch {
                let (script, pcm) = result.expect("block errors were handled above");
                scratch.track(script.clone());
                scratch.track(pcm.clone());
                let mut input = fs::File::open(&pcm)
                    .map_err(|error| RenderError::new(None, format!("open PCM block: {error}")))?;
                if let Err(error) = std::io::copy(&mut input, &mut encoder_stdin) {
                    return Err(RenderError::new(
                        None,
                        format!("stream PCM block into final encoder: {error}"),
                    ));
                }
                fs::remove_file(&pcm).ok();
                fs::remove_file(&script).ok();
            }
        }
        drop(encoder_stdin);
        // The PCM producers overlap the one final streaming encoder. Keep
        // their elapsed wall out of the separate mix metric: the consumer's
        // aac_encode_ms owns this lane's end-to-end phase, and downstream
        // phase aggregation sums mix_ms + aac_encode_ms.
        let mix_ms = 0;
        let deadline = std::time::Instant::now() + audio_render_timeout(self.master_secs);
        let output = encoder.finish(deadline).map_err(|error| {
            RenderError::new(
                None,
                format!("final audio limiter/AAC encode failed: {error}"),
            )
        })?;
        let aac_encode_ms = started.elapsed().as_millis() as i64;
        if output.status.success() {
            self.publish(
                part,
                EncodeTiming {
                    encode: Ok(()),
                    writer: None,
                    aac_encode_ms,
                    mix_ms,
                    recipe_version: "sample-block-mix.v1",
                    segments: Some(segments.len() as u32),
                },
                prepare,
            )
        } else {
            let _ = fs::remove_file(part);
            Err(RenderError::new(
                None,
                format!(
                    "final audio limiter/AAC encode failed: {}",
                    String::from_utf8_lossy(&output.stderr).trim()
                ),
            ))
        }
    }
}
