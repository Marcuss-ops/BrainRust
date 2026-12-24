use crate::config;
use crate::config::EncoderPolicy;
use crate::error::MuscleError;
use crate::process::FFmpegRunner;
use crate::protocol::{MediaMetadata, Operation, Request, Response};
use serde::Deserialize;
use std::path::Path;

pub(crate) fn execute(request: Request) -> Response {
    probe(request)
}

#[derive(Debug, Deserialize)]
struct ProbeOutput {
    format: ProbeFormat,
    streams: Vec<ProbeStream>,
}

#[derive(Debug, Deserialize)]
struct ProbeFormat {
    duration: Option<String>,
    bit_rate: Option<String>,
    format_name: Option<String>,
    nb_streams: Option<u32>,
}

#[derive(Debug, Deserialize)]
struct ProbeStream {
    codec_type: Option<String>,
    codec_name: Option<String>,
    width: Option<u32>,
    height: Option<u32>,
    avg_frame_rate: Option<String>,
    pix_fmt: Option<String>,
    sample_rate: Option<String>,
    channels: Option<u32>,
    profile: Option<String>,
    level: Option<i32>,
    refs: Option<u32>,
    time_base: Option<String>,
    sample_aspect_ratio: Option<String>,
    color_range: Option<String>,
    color_space: Option<String>,
    color_transfer: Option<String>,
    color_primaries: Option<String>,
    field_order: Option<String>,
    gop_size: Option<u32>,
    has_b_frames: Option<u32>,
    bit_rate: Option<String>,
    extradata: Option<String>,
    channel_layout: Option<String>,
    start_time: Option<String>,
}

pub(crate) fn ffprobe_path(ffmpeg: &str) -> String {
    let path = Path::new(ffmpeg);
    if path.file_name().and_then(|name| name.to_str()) == Some("ffmpeg") {
        return path
            .with_file_name("ffprobe")
            .to_string_lossy()
            .into_owned();
    }
    "ffprobe".to_string()
}

/// Why an ffprobe invocation produced no JSON document. Callers keep their
/// own wording (a rendered master and a source asset fail differently), but
/// the argv shape and the start/exit classification exist once.
pub(crate) enum FfprobeFailure {
    /// The binary could not be spawned at all.
    Spawn(String),
    /// The binary ran and exited non-zero.
    Exit(String),
}

/// Run ffprobe on one path and return its JSON stdout.
///
/// This is the single owner of the ffprobe invocation contract: the flags,
/// the ordering and the fact that `-show_data` is opt-in (only the output
/// validator needs the codec extradata). Two copies of this argv drifted
/// apart once already — a change here lands for every probe at the same time.
pub(crate) fn run_ffprobe(
    ffprobe: &str,
    path: &str,
    show_data: bool,
) -> Result<Vec<u8>, FfprobeFailure> {
    let mut command = FFmpegRunner::from_ffprobe_path(ffprobe).ffprobe();
    command.args([
        "-v",
        "quiet",
        "-print_format",
        "json",
        "-show_format",
        "-show_streams",
    ]);
    if show_data {
        command.arg("-show_data");
    }
    command.arg(path);
    let output = command
        .output()
        .map_err(|error| FfprobeFailure::Spawn(error.to_string()))?;
    if !output.status.success() {
        return Err(FfprobeFailure::Exit(output.status.to_string()));
    }
    Ok(output.stdout)
}

pub(crate) struct ValidatedOutput {
    pub duration_sec: f64,
    pub video_extradata_sha256: String,
    pub has_audio: bool,
}

/// Single JSON decoding point for ffprobe output: the `FfprobeFailure`
/// mapping and the parse error live here for every caller.
fn probe_json(ffprobe: &str, path: &str, show_data: bool) -> Result<ProbeOutput, MuscleError> {
    let raw = match run_ffprobe(ffprobe, path, show_data) {
        Ok(raw) => raw,
        Err(FfprobeFailure::Spawn(error)) => {
            return Err(MuscleError::generic(format!(
                "ffprobe failed to start: {error}"
            )))
        }
        Err(FfprobeFailure::Exit(status)) => {
            return Err(MuscleError::generic(format!(
                "ffprobe exited with {status}"
            )))
        }
    };
    serde_json::from_slice(&raw)
        .map_err(|error| MuscleError::generic(format!("ffprobe parse failed: {error}")))
}

fn first_stream<'a>(probe: &'a ProbeOutput, kind: &str) -> Option<&'a ProbeStream> {
    probe
        .streams
        .iter()
        .find(|stream| stream.codec_type.as_deref() == Some(kind))
}

/// Duration check with the expected value (BR-NEW-02 fail-closed boundary).
fn checked_duration(probe: &ProbeOutput, expected_duration: f64) -> Result<f64, MuscleError> {
    let duration = probe
        .format
        .duration
        .as_deref()
        .ok_or_else(|| MuscleError::generic("ffprobe returned no duration"))?
        .parse::<f64>()
        .map_err(|error| MuscleError::generic(format!("invalid duration: {error}")))?;
    if !duration_matches(duration, expected_duration) {
        return Err(MuscleError::generic(format!(
            "duration violation: got {duration:.3}s, expected {expected_duration:.3}s"
        )));
    }
    Ok(duration)
}

fn video_extradata_hash(video: &ProbeStream) -> Result<String, MuscleError> {
    video
        .extradata
        .as_deref()
        .and_then(hash_ffprobe_extradata)
        .ok_or_else(|| MuscleError::generic("ffprobe returned no valid H.264 extradata"))
}

fn check_canonical_video(
    video: &ProbeStream,
    profile: &config::VideoProfile,
    encoder: &EncoderPolicy,
) -> Result<(), MuscleError> {
    let matches = video.width == Some(profile.width)
        && video.height == Some(profile.height)
        && video_codec_matches(video.codec_name.as_deref(), &encoder.codec)
        && video.pix_fmt.as_deref() == Some("yuv420p")
        && frame_rate_matches(
            parse_frame_rate(video.avg_frame_rate.as_deref().unwrap_or("")),
            profile.fps_float(),
        );
    if !matches {
        return Err(MuscleError::generic("canonical video profile violation"));
    }
    Ok(())
}

/// The assembly contract is a bitstream identity, not a codec name. Every
/// fact below changes either the SPS/PPS or the timestamps that `concat -c
/// copy` reuses from the first segment, while the nominal geometry can stay
/// identical.
fn check_canonical_bitstream(video: &ProbeStream) -> Result<(), MuscleError> {
    let matches = video.profile.as_deref() == Some("High")
        && video.level == Some(40)
        && video.refs == Some(1)
        && video.has_b_frames.unwrap_or(1) == 0
        && video.time_base.as_deref() == Some("1/90000")
        && video.sample_aspect_ratio.as_deref() == Some("1:1")
        && video.color_range.as_deref() == Some("tv")
        && video.color_space.as_deref() == Some("bt709")
        && video.color_transfer.as_deref() == Some("bt709")
        && video.color_primaries.as_deref() == Some("bt709");
    if !matches {
        return Err(MuscleError::generic(format!(
            "canonical H.264 bitstream violation (High 4.0, refs 1, no B-frames, 1/90000, 1:1 SAR, bt709/tv required); actual profile={:?} level={:?} refs={:?} b_frames={:?} time_base={:?} sar={:?} range={:?} space={:?} transfer={:?} primaries={:?}",
            video.profile,
            video.level,
            video.refs,
            video.has_b_frames,
            video.time_base,
            video.sample_aspect_ratio,
            video.color_range,
            video.color_space,
            video.color_transfer,
            video.color_primaries,
        )));
    }
    Ok(())
}

/// Returns whether an audio stream is present as the contract requires.
fn check_canonical_audio(
    probe: &ProbeOutput,
    no_audio: bool,
    profile: &config::VideoProfile,
) -> Result<bool, MuscleError> {
    let audio = first_stream(probe, "audio");
    if no_audio {
        if audio.is_some() {
            return Err(MuscleError::generic(
                "audio stream present with no_audio=true",
            ));
        }
        return Ok(false);
    }
    let audio = audio.ok_or_else(|| MuscleError::generic("audio stream is missing"))?;
    let expected_sample_rate = profile.sample_rate.to_string();
    if audio.codec_name.as_deref() != Some(profile.audio_codec.as_str())
        || audio.sample_rate.as_deref() != Some(expected_sample_rate.as_str())
        || audio.channels != Some(profile.channels)
    {
        return Err(MuscleError::generic("canonical audio profile violation"));
    }
    Ok(true)
}

pub(crate) fn validate_output(
    ffprobe: &str,
    path: &str,
    no_audio: bool,
    expected_duration: f64,
    profile: &config::VideoProfile,
    encoder: &EncoderPolicy,
) -> Result<ValidatedOutput, MuscleError> {
    let probe = probe_json(ffprobe, path, true)?;
    let duration = checked_duration(&probe, expected_duration)?;
    let video =
        first_stream(&probe, "video").ok_or_else(|| MuscleError::generic("no video stream"))?;
    let video_extradata_sha256 = video_extradata_hash(video)?;
    check_canonical_video(video, profile, encoder)?;
    check_canonical_bitstream(video)?;
    let has_audio = check_canonical_audio(&probe, no_audio, profile)?;
    Ok(ValidatedOutput {
        duration_sec: duration,
        video_extradata_sha256,
        has_audio,
    })
}

pub(crate) fn video_codec_matches(actual: Option<&str>, expected: &str) -> bool {
    let expected = expected.to_ascii_lowercase();
    match actual {
        Some(codec) if expected.contains("_nvenc") => codec == "h264",
        Some(codec) if expected == "libx264" || expected == "h264" => codec == "h264",
        Some(codec) => codec == expected,
        None => false,
    }
}

/// Fail-closed duration boundary (BR-NEW-02).
///
/// Ordered comparisons alone are not a validation: every comparison against
/// `f64::NAN` is false, so `duration <= 0.0 || (duration - expected).abs() > 0.25`
/// accepts a NaN duration. Finiteness is checked first, and a non-finite or
/// non-positive expected value is never treated as a match.
fn duration_matches(duration: f64, expected: f64) -> bool {
    duration.is_finite()
        && expected.is_finite()
        && duration > 0.0
        && expected > 0.0
        && (duration - expected).abs() <= 0.25
}

/// Same fail-closed rule for the frame rate: NaN and infinities are a
/// profile violation, not an accepted value.
fn frame_rate_matches(actual: Option<f64>, expected: f64) -> bool {
    actual.is_some_and(|fps| fps.is_finite() && (fps - expected).abs() <= 0.5)
}

fn parse_frame_rate(value: &str) -> Option<f64> {
    if let Some((numerator, denominator)) = value.split_once('/') {
        let numerator = numerator.parse::<f64>().ok()?;
        let denominator = denominator.parse::<f64>().ok()?;
        if denominator == 0.0 {
            return None;
        }
        return Some(numerator / denominator);
    }
    value.parse::<f64>().ok()
}

// parse_frame_rate_rational parses the exact num/den rational ffprobe reports
// in avg_frame_rate (e.g. "30/1", "30000/1001"). It is kept lossless so the
// overlay media contract can compare frame rates exactly instead of through a
// float round-trip. (0, 0) means "not reported / indeterminate".
fn parse_u32_pair(value: &str) -> Option<(u32, u32)> {
    let (num, den) = value.split_once('/')?;
    Some((num.parse().ok()?, den.parse().ok()?))
}

fn format_level(level: i32) -> String {
    if level >= 10 {
        format!("{}.{}", level / 10, level % 10)
    } else {
        level.to_string()
    }
}

// hash_ffprobe_extradata hashes the DECODED avcC bytes, not ffprobe's ASCII
// hex dump. ffprobe prints the dump as offset-prefixed lines with a printable
// column; hashing the text would produce a different identity from the Go
// producer and the assembler would reject every correct input.
fn hash_ffprobe_extradata(dump: &str) -> Option<String> {
    let mut raw = Vec::new();
    for line in dump.lines() {
        let Some((_, payload)) = line.split_once(':') else {
            continue;
        };
        let hex_part = payload.trim_start().split("  ").next().unwrap_or("");
        for word in hex_part.split_whitespace() {
            if word.len() % 2 != 0 {
                return None;
            }
            let mut index = 0;
            while index < word.len() {
                let byte = u8::from_str_radix(&word[index..index + 2], 16).ok()?;
                raw.push(byte);
                index += 2;
            }
        }
    }
    if raw.is_empty() {
        return None;
    }
    crate::hash::sha256_bytes(&raw).ok()
}

fn parse_frame_rate_rational(value: &str) -> (u32, u32) {
    if let Some((numerator, denominator)) = value.split_once('/') {
        let numerator = numerator.parse::<u32>().unwrap_or(0);
        let denominator = denominator.parse::<u32>().unwrap_or(0);
        return (numerator, denominator);
    }
    (0, 0)
}

fn probe(request: Request) -> Response {
    let source = match request.source_path.as_deref() {
        Some(path) if !path.is_empty() && Path::new(path).is_file() => path,
        Some(path) => {
            return Response::failure(
                Operation::Probe,
                Some(path.to_string()),
                format!("source file is not readable: {path}"),
            )
        }
        None => {
            return Response::failure(
                Operation::Probe,
                None,
                "source_path is required".to_string(),
            )
        }
    };
    let ffmpeg = request.ffmpeg_path.as_deref().unwrap_or("ffmpeg");
    match probe_file(&ffprobe_path(ffmpeg), source) {
        Ok(metadata) => Response::success(
            Operation::Probe,
            Some(source.to_string()),
            Vec::new(),
            Some(metadata),
        ),
        Err(error) => Response::failure(Operation::Probe, Some(source.to_string()), error),
    }
}

pub(crate) fn probe_file(ffprobe: &str, path: &str) -> Result<MediaMetadata, MuscleError> {
    let probe = probe_json(ffprobe, path, true)?;
    let duration_sec = probe
        .format
        .duration
        .as_deref()
        .unwrap_or("0")
        .parse::<f64>()
        .unwrap_or(0.0);
    let video = probe
        .streams
        .iter()
        .find(|stream| stream.codec_type.as_deref() == Some("video"));
    let audio = probe
        .streams
        .iter()
        .find(|stream| stream.codec_type.as_deref() == Some("audio"));
    let stream_count = probe
        .format
        .nb_streams
        .unwrap_or(probe.streams.len() as u32);
    let video_stream_count = probe
        .streams
        .iter()
        .filter(|stream| stream.codec_type.as_deref() == Some("video"))
        .count() as u32;
    let audio_stream_count = probe
        .streams
        .iter()
        .filter(|stream| stream.codec_type.as_deref() == Some("audio"))
        .count() as u32;
    let (fps_num, fps_den) = video
        .and_then(|stream| stream.avg_frame_rate.as_deref())
        .map(parse_frame_rate_rational)
        .unwrap_or((0, 0));
    Ok(MediaMetadata {
        audio_edits: Vec::new(),
        duration_sec,
        bitrate: probe
            .format
            .bit_rate
            .as_deref()
            .and_then(|value| value.parse().ok()),
        width: video.and_then(|stream| stream.width).unwrap_or(0),
        height: video.and_then(|stream| stream.height).unwrap_or(0),
        fps: video
            .and_then(|stream| parse_frame_rate(stream.avg_frame_rate.as_deref().unwrap_or("")))
            .unwrap_or(0.0),
        video_codec: video.and_then(|stream| stream.codec_name.clone()),
        video_profile: video.and_then(|stream| stream.profile.clone()),
        video_level: video.and_then(|stream| stream.level.map(format_level)),
        pixel_format: video.and_then(|stream| stream.pix_fmt.clone()),
        video_time_base_num: video.and_then(|stream| {
            stream
                .time_base
                .as_deref()
                .and_then(parse_u32_pair)
                .map(|pair| pair.0)
        }),
        video_time_base_den: video.and_then(|stream| {
            stream
                .time_base
                .as_deref()
                .and_then(parse_u32_pair)
                .map(|pair| pair.1)
        }),
        sar_num: video.and_then(|stream| {
            stream
                .sample_aspect_ratio
                .as_deref()
                .and_then(parse_u32_pair)
                .map(|pair| pair.0)
        }),
        sar_den: video.and_then(|stream| {
            stream
                .sample_aspect_ratio
                .as_deref()
                .and_then(parse_u32_pair)
                .map(|pair| pair.1)
        }),
        color_range: video.and_then(|stream| stream.color_range.clone()),
        color_space: video.and_then(|stream| stream.color_space.clone()),
        color_transfer: video.and_then(|stream| stream.color_transfer.clone()),
        color_primaries: video.and_then(|stream| stream.color_primaries.clone()),
        field_order: video.and_then(|stream| stream.field_order.clone()),
        keyframe_interval: video.and_then(|stream| stream.gop_size),
        b_frames: video.and_then(|stream| stream.has_b_frames),
        // ffprobe's stream section has no closed-GOP fact. `closed_captions`
        // (the old mapping) is an accessibility flag, not a GOP property, and
        // silently certifying every stream as closed-GOP defeated the gate.
        // An absent fact is fail-closed: callers that require closed GOP must
        // verify keyframe placement at frame/packet level.
        closed_gop: None,
        video_extradata_sha256: video
            .and_then(|stream| stream.extradata.as_deref())
            .and_then(hash_ffprobe_extradata),
        format_name: probe.format.format_name.clone(),
        stream_count,
        video_stream_count,
        audio_stream_count,
        fps_num,
        fps_den,
        audio_codec: audio.and_then(|stream| stream.codec_name.clone()),
        audio_profile: audio.and_then(|stream| stream.profile.clone()),
        audio_time_base_num: audio.and_then(|stream| {
            stream
                .time_base
                .as_deref()
                .and_then(parse_u32_pair)
                .map(|pair| pair.0)
        }),
        audio_time_base_den: audio.and_then(|stream| {
            stream
                .time_base
                .as_deref()
                .and_then(parse_u32_pair)
                .map(|pair| pair.1)
        }),
        sample_rate: audio.and_then(|stream| stream.sample_rate.as_deref()?.parse().ok()),
        channels: audio.and_then(|stream| stream.channels),
        channel_layout: audio.and_then(|stream| stream.channel_layout.clone()),
        audio_bitrate: audio.and_then(|stream| stream.bit_rate.as_deref()?.parse().ok()),
        // Hash the DECODED AudioSpecificConfig bytes, exactly like the video
        // extradata. Hashing ffprobe's ASCII hex dump produced a different
        // identity from the Go producer and rejected every correct master.
        audio_extradata_sha256: audio
            .and_then(|stream| stream.extradata.as_deref())
            .and_then(hash_ffprobe_extradata),
        start_pts: audio
            .and_then(|stream| stream.start_time.as_deref()?.parse::<f64>().ok())
            .map(|value| value.round() as i64),
        has_video: video.is_some(),
        has_audio: audio.is_some(),
        prepare_ms: None,
        loudness_ms: None,
        mix_ms: None,
        aac_encode_ms: None,
        probe_ms: None,
        hash_ms: None,
        ffmpeg_ms: None,
        final_audio_sha256: None,
        audio_copy_eligible: None,
        audio_encode_passes: None,
        audio_encode_segments: None,
        audio_recipe_version: None,
        decode_ms: None,
        encode_ms: None,
    })
}

#[cfg(test)]
mod extradata_tests {
    use super::{duration_matches, frame_rate_matches, hash_ffprobe_extradata};

    #[test]
    fn duration_rejects_non_finite_and_non_positive_values() {
        assert!(duration_matches(4.0, 4.0));
        assert!(duration_matches(4.24, 4.0));
        assert!(!duration_matches(f64::NAN, 4.0));
        assert!(!duration_matches(4.0, f64::NAN));
        assert!(!duration_matches(f64::INFINITY, 4.0));
        assert!(!duration_matches(4.0, f64::NEG_INFINITY));
        assert!(!duration_matches(0.0, 0.0));
        assert!(!duration_matches(-4.0, 4.0));
        assert!(!duration_matches(4.3, 4.0));
    }

    #[test]
    fn frame_rate_rejects_non_finite_and_missing_values() {
        assert!(frame_rate_matches(Some(30.0), 30.0));
        assert!(frame_rate_matches(Some(29.97), 30.0));
        assert!(!frame_rate_matches(Some(f64::NAN), 30.0));
        assert!(!frame_rate_matches(Some(f64::INFINITY), 30.0));
        assert!(!frame_rate_matches(None, 30.0));
        assert!(!frame_rate_matches(Some(25.0), 30.0));
    }

    // ffprobe prints avcC as an offset-prefixed hex dump with a printable
    // column. The identity must be SHA-256 of the decoded bytes, exactly as
    // the Go producer and the RenderingGen profiler compute it.
    #[test]
    fn hashes_decoded_avcc_bytes() {
        let dump = "\n00000000: 0164 0028  .d.(\n";
        assert_eq!(
            hash_ffprobe_extradata(dump).as_deref(),
            Some("fb65b97698978545528e2d21234bc971d759ed4602b0af9b14aa89492dd2c096")
        );
    }

    #[test]
    fn rejects_missing_dump() {
        assert!(hash_ffprobe_extradata("").is_none());
    }
}
