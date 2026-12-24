use crate::artifact::part_path;
use crate::hash::sha256_file;

use crate::config;
use crate::encoder;
use crate::probe::{ffprobe_path, probe_file, validate_output};
use crate::process::FFmpegRunner;
use crate::protocol::{CutItem, CutJob, Operation, Request, Response, TransformReceipt};
use std::fs;
use std::io;
use std::path::Path;
use std::thread;

// Each cut is an independent FFmpeg process. The fan-out bound is a
// Go-owned policy field (`max_parallel_cuts` on the media config); the
// historical constant remains the default when the policy omits it. The
// ceiling lives in config.rs — an unbounded wave is a thundering herd on a
// shared worker, while a too-small serial wave leaves CPU idle.

pub(crate) fn execute(request: Request) -> Response {
    cut_batch(request)
}

fn cut_batch(request: Request) -> Response {
    let source_path = request.source_path.clone();
    let source = match resolve_batch_source(&request) {
        Ok(source) => source,
        Err(response) => return *response,
    };
    let jobs = request.jobs.as_deref().unwrap_or(&[]);
    let config = match resolve_batch_config(&request, source) {
        Ok(config) => config,
        Err(response) => return *response,
    };
    let mut slots = run_cut_pool(&config, jobs, request.copyright.as_ref());
    let items = collect_batch_items(jobs, &mut slots);
    batch_response(source_path, items)
}

/// Validates the batch source and proves it is readable. The only owner of
/// the "source missing/not readable" envelopes for the batch lane.
fn resolve_batch_source(request: &Request) -> Result<String, Box<Response>> {
    match request.source_path.as_deref() {
        Some(value) if !value.is_empty() && Path::new(value).is_file() => Ok(value.to_string()),
        Some(value) => Err(Box::new(Response::failure(
            Operation::CutBatch,
            Some(value.to_string()),
            format!("source file is not readable: {value}"),
        ))),
        None => Err(Box::new(Response::failure(
            Operation::CutBatch,
            None,
            "source_path is required".to_string(),
        ))),
    }
}

struct BatchConfig {
    ffmpeg: String,
    ffprobe: String,
    profile: config::VideoProfile,
    encoder: config::EncoderPolicy,
    max_parallel: usize,
    gpu_cut: bool,
    decode_accelerator: Option<crate::gpu::DecodeAccelerator>,
    no_audio: bool,
    source: String,
}

/// Validates profile/encoder/policy and resolves the decoder before any work:
/// a bad policy fails the whole batch, never one clip.
fn resolve_batch_config(request: &Request, source: String) -> Result<BatchConfig, Box<Response>> {
    let ffmpeg = request
        .ffmpeg_path
        .clone()
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "ffmpeg".to_string());
    let profile = request.media.profile().map_err(|error| {
        Box::new(Response::failure(
            Operation::CutBatch,
            Some(source.clone()),
            error,
        ))
    })?;
    let encoder = request.media.encoder().map_err(|error| {
        Box::new(Response::failure(
            Operation::CutBatch,
            Some(source.clone()),
            error,
        ))
    })?;
    let max_parallel = request.media.parallel_cuts().map_err(|error| {
        Box::new(Response::failure(
            Operation::CutBatch,
            Some(source.clone()),
            error.to_string(),
        ))
    })?;
    let decode_policy = request.media.decode_policy().map_err(|error| {
        Box::new(Response::failure(
            Operation::CutBatch,
            Some(source.clone()),
            error.to_string(),
        ))
    })?;
    let ffprobe = ffprobe_path(&ffmpeg);
    let (decode_accelerator, _) =
        crate::gpu::resolve_decode_for(encoder.codec.trim(), &ffmpeg, &decode_policy);
    let gpu_cut = gpu_cut_eligibility(decode_accelerator, &profile, &source, &ffprobe);
    Ok(BatchConfig {
        ffmpeg,
        ffprobe,
        profile,
        encoder,
        max_parallel,
        gpu_cut,
        decode_accelerator,
        no_audio: request.no_audio.unwrap_or(false),
        source,
    })
}

/// Continuous bounded worker pool: every worker claims the next pending job
/// the moment it is free, while the ORIGINAL index of every result is
/// preserved (request order is part of the stock publication contract).
fn run_cut_pool(
    config: &BatchConfig,
    jobs: &[CutJob],
    copyright: Option<&crate::config::CopyrightTransform>,
) -> Vec<Option<CutItem>> {
    let total = jobs.len();
    let cursor = std::sync::Mutex::new(0usize);
    let collected: std::sync::Mutex<Vec<Option<CutItem>>> =
        std::sync::Mutex::new((0..total).map(|_| None).collect());
    let workers = config.max_parallel.min(total);
    thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| loop {
                let index = {
                    // The counter is a plain integer, so recovering a
                    // poisoned lock is safe and keeps the batch progressing
                    // even after another worker panicked.
                    let mut next = cursor
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    if *next >= total {
                        break;
                    }
                    let index = *next;
                    *next += 1;
                    index
                };
                // Containment is per job: a panic must neither unwind through
                // the persistent media worker nor hide which clip failed.
                let item = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    cut_one(CutOneRequest {
                        ffmpeg: &config.ffmpeg,
                        source: &config.source,
                        job: &jobs[index],
                        encoder: &config.encoder,
                        profile: config.profile.clone(),
                        no_audio: config.no_audio,
                        ffprobe: &config.ffprobe,
                        gpu_cut: config.gpu_cut,
                        decode_accelerator: config.decode_accelerator,
                        copyright,
                    })
                }))
                .unwrap_or_else(|_| {
                    cut_failure(
                        &jobs[index].job_id,
                        "cut worker thread panicked".to_string(),
                    )
                });
                collected
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())[index] = Some(item);
            });
        }
    });
    collected
        .into_inner()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Turns the result slots into request-aligned items: a missing slot is a job
/// that was never executed, reported as failed instead of dropped.
fn collect_batch_items(jobs: &[CutJob], slots: &mut [Option<CutItem>]) -> Vec<CutItem> {
    slots
        .iter_mut()
        .enumerate()
        .map(|(index, slot)| {
            slot.take().unwrap_or_else(|| {
                cut_failure(
                    &jobs[index].job_id,
                    "cut job was never executed".to_string(),
                )
            })
        })
        .collect()
}

/// Decides the envelope: all failed keeps the per-job items in a failure
/// envelope; otherwise the batch succeeds.
fn batch_response(source_path: Option<String>, items: Vec<CutItem>) -> Response {
    let all_failed = !items.is_empty() && items.iter().all(|item| item.status == "failed");
    if all_failed {
        Response {
            ok: false,
            operation: Operation::CutBatch.as_str().to_string(),
            source_path,
            error: Some("all cut jobs failed".to_string()),
            metadata: None,
            preflight: None,
            transform_receipt: None,
            items,
        }
    } else {
        Response::success(Operation::CutBatch, source_path, items, None)
    }
}

/// Everything one cut worker needs. The struct replaces the former
/// nine-positional-argument signature without changing the work performed.
struct CutOneRequest<'a> {
    ffmpeg: &'a str,
    source: &'a str,
    job: &'a CutJob,
    encoder: &'a config::EncoderPolicy,
    profile: config::VideoProfile,
    no_audio: bool,
    ffprobe: &'a str,
    gpu_cut: bool,
    decode_accelerator: Option<crate::gpu::DecodeAccelerator>,
    copyright: Option<&'a crate::config::CopyrightTransform>,
}

fn cut_failure(job_id: &str, message: String) -> CutItem {
    CutItem {
        job_id: job_id.to_string(),
        output_path: None,
        status: "failed".to_string(),
        size_bytes: 0,
        duration_sec: 0.0,
        sha256: None,
        video_extradata_sha256: None,
        transform_receipt: None,
        error: Some(message),
    }
}

/// Validates the job fields before touching the filesystem.
/// Returns the cut duration in seconds.
fn validate_cut_job(job: &CutJob) -> Result<f64, Box<CutItem>> {
    if job.output_path.is_empty() {
        return Err(Box::new(cut_failure(
            &job.job_id,
            "output_path is required".to_string(),
        )));
    }
    if !job.start_sec.is_finite() || !job.end_sec.is_finite() || job.start_sec < 0.0 {
        return Err(Box::new(cut_failure(
            &job.job_id,
            "invalid cut timestamps".to_string(),
        )));
    }
    let duration = job.end_sec - job.start_sec;
    if duration <= 0.0 {
        return Err(Box::new(cut_failure(
            &job.job_id,
            "end_sec must be greater than start_sec".to_string(),
        )));
    }
    Ok(duration)
}

/// Reuses a deterministic output only after the same canonical validation as
/// a new cut; corrupt or partial files are removed and regenerated.
fn reuse_validated_output(request: &CutOneRequest<'_>, duration: f64) -> Option<CutItem> {
    let metadata = fs::metadata(&request.job.output_path).ok()?;
    if metadata.len() == 0 || request.copyright.is_some() {
        return None;
    }
    if let Ok(validated) = validate_output(
        request.ffprobe,
        &request.job.output_path,
        request.no_audio,
        duration,
        &request.profile,
        request.encoder,
    ) {
        if let Ok(sha256) = sha256_file(&request.job.output_path) {
            return Some(CutItem {
                job_id: request.job.job_id.clone(),
                output_path: Some(request.job.output_path.clone()),
                status: "validated".to_string(),
                size_bytes: metadata.len(),
                duration_sec: validated.duration_sec,
                sha256: Some(sha256),
                video_extradata_sha256: Some(validated.video_extradata_sha256),
                transform_receipt: None,
                error: None,
            });
        }
    }
    let _ = fs::remove_file(&request.job.output_path);
    None
}

/// Maps the audio stream and applies the copyright filter when requested.
fn append_cut_audio(command: &mut crate::process::ProcessCommand, request: &CutOneRequest<'_>) {
    if request.no_audio {
        return;
    }
    command.args(["-map", "0:a:0?"]);
    if let Some(copyright) = request.copyright {
        if copyright.old_tv_audio {
            command.args(["-af", crate::config::copyright_audio_filter()]);
        }
    }
}

/// Builds the ffmpeg command for one cut: timestamps, delivery filter,
/// copyright filter, encoder args, audio codec and faststart.
fn build_cut_command(
    request: &CutOneRequest<'_>,
    duration: f64,
) -> Result<crate::process::ProcessCommand, Box<CutItem>> {
    let output = Path::new(&request.job.output_path);
    if let Some(parent) = output.parent() {
        fs::create_dir_all(parent).map_err(|error| {
            Box::new(cut_failure(
                &request.job.job_id,
                format!("create output directory: {error}"),
            ))
        })?;
    }
    let part = part_path(&request.job.output_path);
    let mut command = FFmpegRunner::from_ffmpeg_path(request.ffmpeg).ffmpeg();
    command.args(["-hide_banner", "-loglevel", "error", "-y"]);
    command.args(decode_preamble(request.decode_accelerator));
    command
        .args(["-ss", &request.job.start_sec.to_string()])
        .args(["-i", request.source])
        .args(["-t", &duration.to_string()])
        .args(["-map", "0:v:0?"]);
    // A stock clip is a packet-copy input of the assembly: its SAR must be
    // 1:1 like every other fragment, even when the source pixels are already
    // on the delivery grid.
    let mut video_filter = if !request.gpu_cut {
        // fps first: reducing a 1080p60 source to the delivery rate before
        // scale/pad discards frames before the spatial filters.
        crate::config::delivery_filter(
            request.profile.fps_num,
            request.profile.fps_den,
            request.profile.width,
            request.profile.height,
        )
    } else {
        "setsar=1".to_string()
    };
    if let Some(copyright) = request.copyright {
        video_filter = crate::config::copyright_video_filter(
            &video_filter,
            copyright,
            duration,
            request.profile.fps_num,
            request.profile.fps_den,
            request.profile.width,
            request.profile.height,
        );
    }
    command.args(["-vf", &video_filter]);
    append_cut_audio(&mut command, request);
    encoder::append_video_args(&mut command, request.encoder, &request.profile, None)
        .map_err(|error| Box::new(cut_failure(&request.job.job_id, error.to_string())))?;
    command.args(["-avoid_negative_ts", "make_zero"]);
    if request.no_audio {
        command.arg("-an");
    } else {
        command.args([
            "-c:a",
            request.profile.audio_codec.as_str(),
            "-b:a",
            &request.profile.audio_bitrate,
            "-ar",
            &request.profile.sample_rate.to_string(),
            "-ac",
            &request.profile.channels.to_string(),
        ]);
    }
    command.args(["-movflags", "+faststart", &part]);
    Ok(command)
}

/// Runs the cut command, publishes the part file atomically and returns the
/// published size. Every failure removes the partial artifact.
fn run_cut_and_publish(
    request: &CutOneRequest<'_>,
    part: &str,
    command: crate::process::ProcessCommand,
) -> Result<u64, Box<CutItem>> {
    if let Err(error) = command.output().and_then(|output| {
        if output.status.success() {
            Ok(())
        } else {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
            Err(io::Error::other(if stderr.is_empty() {
                format!("ffmpeg exited with {}", output.status)
            } else {
                stderr
            }))
        }
    }) {
        let _ = fs::remove_file(part);
        return Err(Box::new(cut_failure(
            &request.job.job_id,
            format!("ffmpeg cut failed: {error}"),
        )));
    }

    if let Err(error) = fs::rename(part, &request.job.output_path) {
        let _ = fs::remove_file(part);
        return Err(Box::new(cut_failure(
            &request.job.job_id,
            format!("publish cut output: {error}"),
        )));
    }
    match fs::metadata(&request.job.output_path) {
        Ok(metadata) if metadata.len() > 0 => Ok(metadata.len()),
        Ok(_) => Err(Box::new(cut_failure(
            &request.job.job_id,
            "ffmpeg produced an empty output".to_string(),
        ))),
        Err(error) => Err(Box::new(cut_failure(
            &request.job.job_id,
            format!("stat cut output: {error}"),
        ))),
    }
}

/// Validates the published output, hashes it and builds the final item,
/// including the copyright receipt when the transform was requested.
fn finalize_cut(request: &CutOneRequest<'_>, duration: f64, size_bytes: u64) -> CutItem {
    let path = &request.job.output_path;
    let validated = match validate_output(
        request.ffprobe,
        path,
        request.no_audio,
        duration,
        &request.profile,
        request.encoder,
    ) {
        Ok(validated) => validated,
        Err(error) => {
            let _ = fs::remove_file(path);
            return cut_failure(&request.job.job_id, format!("validate cut output: {error}"));
        }
    };
    let sha256 = match sha256_file(path) {
        Ok(sha256) => sha256,
        Err(error) => {
            let _ = fs::remove_file(path);
            return cut_failure(&request.job.job_id, format!("hash cut output: {error}"));
        }
    };
    let transform_receipt = request.copyright.map(|transform| {
        TransformReceipt::applied(
            transform,
            validated.has_audio,
            request.no_audio,
            sha256.clone(),
        )
    });
    CutItem {
        job_id: request.job.job_id.clone(),
        output_path: Some(path.clone()),
        status: "validated".to_string(),
        size_bytes,
        duration_sec: validated.duration_sec,
        sha256: Some(sha256),
        video_extradata_sha256: Some(validated.video_extradata_sha256),
        transform_receipt,
        error: None,
    }
}

fn cut_one(request: CutOneRequest<'_>) -> CutItem {
    let duration = match validate_cut_job(request.job) {
        Ok(duration) => duration,
        Err(item) => return *item,
    };
    if let Some(item) = reuse_validated_output(&request, duration) {
        return item;
    }
    let part = part_path(&request.job.output_path);
    let command = match build_cut_command(&request, duration) {
        Ok(command) => command,
        Err(item) => return *item,
    };
    let size_bytes = match run_cut_and_publish(&request, &part, command) {
        Ok(size_bytes) => size_bytes,
        Err(item) => return *item,
    };
    finalize_cut(&request, duration, size_bytes)
}

/// Builds the hardware-decode preamble for a cut.
///
/// Frames are deliberately NOT kept device-local. `encoder::append_video_args`
/// is the only builder allowed to emit video encoder flags and it always pins
/// `-pix_fmt yuv420p`, because software compositing expects system-memory
/// frames. Asking FFmpeg to hold frames in CUDA memory (`-hwaccel_output_format
/// cuda`) while the encoder pins a system pixel format forces a software scaler
/// over CUDA frames, which cannot be initialized: every cut then died with
/// "Impossible to convert between the formats supported by the filter
/// 'Parsed_null_0' and the filter 'auto_scaler_0'" — but only for sources whose
/// geometry already matched the profile, because `gpu_cut_eligibility` gates the
/// path. Bare `-hwaccel cuda` keeps decode accelerated and hands system-memory
/// frames to the filter/encode chain, which is what the shared cut contract expects.
/// Builds the hardware-decode preamble for a cut. The resolution logic and
/// the system-memory contract live in `gpu.rs`; this thin alias keeps the
/// cut call sites short.
fn decode_preamble(accelerator: Option<crate::gpu::DecodeAccelerator>) -> Vec<&'static str> {
    crate::gpu::decode_preamble_args(accelerator)
}

fn gpu_cut_eligibility(
    decode_accelerator: Option<crate::gpu::DecodeAccelerator>,
    profile: &config::VideoProfile,
    source: &str,
    ffprobe: &str,
) -> bool {
    // No accelerator resolved (software codec, missing hardware backend, or
    // unprobeable capability listing): CPU filter chain.
    if decode_accelerator.is_none() {
        return false;
    }
    let metadata = match probe_file(ffprobe, source) {
        Ok(metadata) => metadata,
        // The GPU→CPU downgrade must be observable, never silent: a persistently
        // failing probe would otherwise quietly halve throughput on this path
        // with no trace. The dispatcher's stderr is retained by the Go worker's
        // bounded buffer and surfaces on transport errors and in diagnostics.
        Err(error) => {
            eprintln!(
                "[cut] gpu_cut_eligibility probe failed ({error}); falling back to CPU filter chain"
            );
            return false;
        }
    };
    metadata.has_video
        && metadata.width == profile.width
        && metadata.height == profile.height
        && (metadata.fps - profile.fps_float()).abs() <= 0.5
}

#[cfg(test)]
mod tests {
    use super::{decode_preamble, gpu_cut_eligibility};
    use crate::config::{EncoderPolicy, VideoProfile};
    use crate::encoder::append_video_args;
    use crate::gpu::DecodeAccelerator;
    use crate::process::FFmpegRunner;
    use std::path::Path;

    fn policy() -> EncoderPolicy {
        EncoderPolicy {
            codec: "h264_nvenc".to_string(),
            preset: "p1".to_string(),
            crf: 23,
            threads: None,
        }
    }

    fn profile() -> VideoProfile {
        VideoProfile {
            width: 1920,
            height: 1080,
            fps_num: 24,
            fps_den: 1,
            keyframe_interval: 48,
            audio_codec: "aac".to_string(),
            audio_bitrate: "128k".to_string(),
            sample_rate: 48000,
            channels: 2,
        }
    }

    fn pair(args: &[String], flag: &str, value: &str) -> bool {
        args.windows(2)
            .any(|window| window[0] == flag && window[1] == value)
    }

    fn decoded(accelerator: Option<DecodeAccelerator>) -> Vec<String> {
        decode_preamble(accelerator)
            .iter()
            .map(|arg| arg.to_string())
            .collect()
    }

    #[test]
    fn gpu_decode_keeps_frames_in_system_memory() {
        let args = decoded(Some(DecodeAccelerator::Cuda));
        assert!(pair(&args, "-hwaccel", "cuda"));
        assert!(!args.iter().any(|arg| arg == "-hwaccel_output_format"));
    }

    #[test]
    fn software_decode_adds_no_hardware_flags() {
        assert!(decoded(None).is_empty());
    }

    #[test]
    fn eligibility_requires_a_resolved_accelerator_even_for_nvenc_codecs() {
        // An NVENC policy whose backend was vetoed by the capability listing
        // (accelerator = None) must stay on the CPU filter chain.
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
        assert!(!gpu_cut_eligibility(
            None,
            &profile(),
            source.to_str().unwrap(),
            "ffprobe"
        ));
    }

    /// The decode preamble and the shared encoder contract are two halves of one
    /// decision: the encoder pins a system-memory pixel format, so decode must
    /// never hold frames device-local. Pinning both produced an uninitializable
    /// filter graph and failed entire cut batches. Keep them checked together so
    /// a change to either side fails here instead of in a live acquisition.
    #[test]
    fn decode_preamble_is_compatible_with_the_encoder_pixel_format_contract() {
        let mut command = FFmpegRunner::from_ffmpeg_path("ffmpeg").ffmpeg();
        append_video_args(&mut command, &policy(), &profile(), None).unwrap();
        let encoder_args = command.args_snapshot().to_vec();

        assert!(pair(&encoder_args, "-pix_fmt", "yuv420p"));
        assert!(pair(&encoder_args, "-c:v", "h264_nvenc"));
        assert!(!decoded(Some(DecodeAccelerator::Cuda))
            .iter()
            .any(|arg| arg == "-hwaccel_output_format"));
    }
}
