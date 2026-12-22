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

/// One canonical failed-item shape for skipped jobs and panicking workers.
/// Keeping the shape in one function lets the cut functions stay inside the
/// structural budget while still emitting a complete per-job result.
fn failed_cut_item(job_id: &str, message: &str) -> CutItem {
    CutItem {
        job_id: job_id.to_string(),
        output_path: None,
        status: "failed".to_string(),
        size_bytes: 0,
        duration_sec: 0.0,
        sha256: None,
        video_extradata_sha256: None,
        transform_receipt: None,
        error: Some(message.to_string()),
    }
}

fn cut_batch(request: Request) -> Response {
    let source_path = request.source_path.clone();
    let source = match request.source_path.as_deref() {
        Some(value) if !value.is_empty() && Path::new(value).is_file() => value,
        Some(value) => {
            return Response::failure(
                Operation::CutBatch,
                source_path,
                format!("source file is not readable: {value}"),
            );
        }
        None => {
            return Response::failure(
                Operation::CutBatch,
                source_path,
                "source_path is required".to_string(),
            )
        }
    };

    let jobs = request.jobs.unwrap_or_default();
    let mut items = Vec::with_capacity(jobs.len());
    let ffmpeg = request
        .ffmpeg_path
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "ffmpeg".to_string());
    let profile = match request.media.profile() {
        Ok(value) => value,
        Err(error) => return Response::failure(Operation::CutBatch, source_path, error),
    };
    let encoder = match request.media.encoder() {
        Ok(value) => value,
        Err(error) => return Response::failure(Operation::CutBatch, source_path, error),
    };
    let max_parallel = match request.media.parallel_cuts() {
        Ok(value) => value,
        Err(error) => {
            return Response::failure(Operation::CutBatch, source_path, error.to_string())
        }
    };
    let ffprobe = ffprobe_path(&ffmpeg);
    // Decode acceleration is policy-driven AND capability-aware: the Go-owned
    // decode policy decides WHAT is wanted (auto from the encoder family, CPU
    // only, or one explicit backend), the local ffmpeg -hwaccels listing may
    // veto it (observable CPU fallback), and the geometry probe below keeps
    // the GPU path to already-conformant sources. Validation happens before
    // any work so a typo fails the batch instead of silently changing lanes.
    let decode_policy = match request.media.decode_policy() {
        Ok(value) => value,
        Err(error) => {
            return Response::failure(Operation::CutBatch, source_path, error.to_string())
        }
    };
    let (decode_accelerator, _) =
        crate::gpu::resolve_decode_for(encoder.codec.trim(), &ffmpeg, &decode_policy);
    let gpu_cut = gpu_cut_eligibility(decode_accelerator, &profile, source, &ffprobe);

    // Continuous bounded worker pool. A wave join stalls every slot until the
    // slowest cut of the wave finishes, so a batch that mixes a 10 s clip with
    // a 180 s clip runs at the slow clip's rate. Here each worker claims the
    // next pending job the moment it is free, while the ORIGINAL index of every
    // result is preserved — request order is part of the stock publication
    // contract and keeps clip ordinals deterministic.
    let no_audio = request.no_audio.unwrap_or(false);
    let total = jobs.len();
    let cursor = std::sync::Mutex::new(0usize);
    let collected: std::sync::Mutex<Vec<Option<CutItem>>> =
        std::sync::Mutex::new((0..total).map(|_| None).collect());
    let workers = max_parallel.min(total);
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
                        ffmpeg: &ffmpeg,
                        source,
                        job: &jobs[index],
                        encoder: &encoder,
                        profile: profile.clone(),
                        no_audio,
                        ffprobe: &ffprobe,
                        gpu_cut,
                        decode_accelerator,
                        copyright: request.copyright.as_ref(),
                    })
                }))
                .unwrap_or_else(|_| {
                    failed_cut_item(&jobs[index].job_id, "cut worker thread panicked")
                });
                collected
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())[index] = Some(item);
            });
        }
    });

    let mut slots = collected
        .into_inner()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    for (index, slot) in slots.iter_mut().enumerate() {
        // A missing slot means the pool never ran that index. Reporting it as
        // failed (instead of dropping it) keeps the result list aligned with
        // the request, so the caller can never mistake a skipped clip for a
        // successful one.
        items.push(
            slot.take().unwrap_or_else(|| {
                failed_cut_item(&jobs[index].job_id, "cut job was never executed")
            }),
        );
    }

    let all_failed = !items.is_empty() && items.iter().all(|item| item.status == "failed");
    if all_failed {
        // The partial-failure envelope still carries the per-job items, so it
        // cannot use `Response::failure` (which starts empty); only the
        // operation name is derived instead of typed as a literal.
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

/// Reuse an already-materialized cut only when it still passes the canonical
/// validation. Treated outputs are never reused: the receipt belongs to the
/// FFmpeg run that actually applied the filter chain.
fn reusable_cut_output(
    ffprobe: &str,
    job: &CutJob,
    no_audio: bool,
    duration: f64,
    profile: &config::VideoProfile,
    encoder: &config::EncoderPolicy,
    copyright: Option<&config::CopyrightTransform>,
) -> Option<CutItem> {
    if copyright.is_some() {
        return None;
    }
    let metadata = fs::metadata(&job.output_path).ok()?;
    if metadata.len() == 0 {
        return None;
    }
    if let Ok(validated) = validate_output(
        ffprobe,
        &job.output_path,
        no_audio,
        duration,
        profile,
        encoder,
    ) {
        if let Ok(sha256) = sha256_file(&job.output_path) {
            return Some(CutItem {
                job_id: job.job_id.clone(),
                output_path: Some(job.output_path.clone()),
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
    let _ = fs::remove_file(&job.output_path);
    None
}

fn cut_one(request: CutOneRequest<'_>) -> CutItem {
    let CutOneRequest {
        ffmpeg,
        source,
        job,
        encoder,
        profile,
        no_audio,
        ffprobe,
        gpu_cut,
        decode_accelerator,
        copyright,
    } = request;
    let failed = |message: String| failed_cut_item(&job.job_id, &message);

    if job.output_path.is_empty() {
        return failed("output_path is required".to_string());
    }
    if !job.start_sec.is_finite() || !job.end_sec.is_finite() || job.start_sec < 0.0 {
        return failed("invalid cut timestamps".to_string());
    }
    let duration = job.end_sec - job.start_sec;
    if duration <= 0.0 {
        return failed("end_sec must be greater than start_sec".to_string());
    }

    // Deterministic output paths are resumable execution artifacts. Reuse a
    // non-empty existing output only after the same canonical validation used
    // for a newly cut file; corrupt or partial files are regenerated.
    if let Some(item) = reusable_cut_output(
        ffprobe, job, no_audio, duration, &profile, encoder, copyright,
    ) {
        return item;
    }

    let output = Path::new(&job.output_path);
    if let Some(parent) = output.parent() {
        if let Err(error) = fs::create_dir_all(parent) {
            return failed(format!("create output directory: {error}"));
        }
    }
    let part_path = part_path(&job.output_path);
    let mut command = FFmpegRunner::from_ffmpeg_path(ffmpeg).ffmpeg();
    command.args(["-hide_banner", "-loglevel", "error", "-y"]);
    command.args(decode_preamble(decode_accelerator));
    command
        .args(["-ss", &job.start_sec.to_string()])
        .args(["-i", source])
        .args(["-t", &duration.to_string()])
        .args(["-map", "0:v:0?"]);
    // A stock clip is a packet-copy input of the assembly: its SAR must be
    // 1:1 like every other fragment, even when the source pixels are already
    // on the delivery grid. Non-square source pixels otherwise survive the
    // cut and the assembly gate rejects the clip after it was published.
    let mut video_filter = if !gpu_cut {
        // fps first: a 1080p60 source must be reduced to the delivery rate
        // BEFORE scale/pad, otherwise every discarded frame pays the spatial
        // filters. The retained frames are identical, so the certified avcC
        // does not change; only the wasted work disappears. The chain (with
        // setsar=1 last) is owned by config::delivery_filter.
        crate::config::delivery_filter(
            profile.fps_num,
            profile.fps_den,
            profile.width,
            profile.height,
        )
    } else {
        "setsar=1".to_string()
    };
    if let Some(copyright) = copyright {
        video_filter = crate::config::copyright_video_filter(
            &video_filter,
            copyright,
            duration,
            profile.fps_num,
            profile.fps_den,
            profile.width,
            profile.height,
        );
    }
    command.args(["-vf", &video_filter]);
    if !no_audio {
        command.args(["-map", "0:a:0?"]);
        if let Some(copyright) = copyright {
            if copyright.old_tv_audio {
                command.args(["-af", crate::config::copyright_audio_filter()]);
            }
        }
    }
    if let Err(error) = encoder::append_video_args(&mut command, encoder, &profile, None) {
        return failed(error.to_string());
    }
    command.args(["-avoid_negative_ts", "make_zero"]);
    if no_audio {
        command.arg("-an");
    } else {
        command.args([
            "-c:a",
            profile.audio_codec.as_str(),
            "-b:a",
            &profile.audio_bitrate,
            "-ar",
            &profile.sample_rate.to_string(),
            "-ac",
            &profile.channels.to_string(),
        ]);
    }
    command.args(["-movflags", "+faststart", &part_path]);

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
        let _ = fs::remove_file(&part_path);
        return failed(format!("ffmpeg cut failed: {error}"));
    }

    if let Err(error) = fs::rename(&part_path, &job.output_path) {
        let _ = fs::remove_file(&part_path);
        return failed(format!("publish cut output: {error}"));
    }
    let size_bytes = match fs::metadata(&job.output_path) {
        Ok(metadata) if metadata.len() > 0 => metadata.len(),
        Ok(_) => return failed("ffmpeg produced an empty output".to_string()),
        Err(error) => return failed(format!("stat cut output: {error}")),
    };
    let validated = match validate_output(
        ffprobe,
        &job.output_path,
        no_audio,
        duration,
        &profile,
        encoder,
    ) {
        Ok(validated) => validated,
        Err(error) => {
            let _ = fs::remove_file(&job.output_path);
            return failed(format!("validate cut output: {error}"));
        }
    };
    let sha256 = match sha256_file(&job.output_path) {
        Ok(sha256) => sha256,
        Err(error) => {
            let _ = fs::remove_file(&job.output_path);
            return failed(format!("hash cut output: {error}"));
        }
    };

    let transform_receipt = copyright.map(|transform| {
        TransformReceipt::applied(transform, validated.has_audio, no_audio, sha256.clone())
    });
    CutItem {
        job_id: job.job_id.clone(),
        output_path: Some(job.output_path.clone()),
        status: "validated".to_string(),
        size_bytes,
        duration_sec: validated.duration_sec,
        sha256: Some(sha256),
        video_extradata_sha256: Some(validated.video_extradata_sha256),
        transform_receipt,
        error: None,
    }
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
