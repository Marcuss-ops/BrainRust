//! Resolved execution contracts supplied by the Go application.
//!
//! Go owns canonical media values and defaults. Rust owns only validation and
//! FFmpeg mechanics; it must never manufacture a profile when the payload is
//! incomplete.

use crate::error::MuscleError;
use serde::Deserialize;

// Canonical publish contract for every output this worker produces: AAC-LC,
// 48 kHz stereo. These live in a leaf module because three layers need them
// (the wire contract validates audio metadata against them, the compiled audio
// plan validates its profile, and the copy-eligibility rule certifies the
// master). Keeping them in an executor would make the contract depend on the
// implementation.
pub const CANONICAL_CODEC: &str = "aac";
/// Revision of the copyright filter recipe.
pub const COPYRIGHT_PROFILE_REVISION: &str = "copyright.v1";
pub const CANONICAL_SAMPLE_RATE: i64 = 48000;
pub const CANONICAL_CHANNELS: i64 = 2;

/// Canonical delivery filter chain shared by every encode lane (stock
/// `cut_batch`, `normalize`, `cut_and_normalize` and the stock canonical
/// renderer).
///
/// Order is part of the contract:
///   1. `fps` first — a 1080p60 source is reduced to the delivery rate BEFORE
///      the spatial filters, so the ~60% frames that are dropped never pay
///      `scale`/`pad`. The retained frames are identical, which is why the
///      certified avcC does not change.
///   2. `scale`/`pad` on the surviving frames only.
///   3. `setsar=1` LAST — it normalizes the SAR of the filtered result.
///
/// Keep this as ONE function: four executors used to carry four copies of the
/// string, so an ordering change had to be repeated (and could drift) per site.
pub fn delivery_filter(fps_num: u32, fps_den: u32, width: u32, height: u32) -> String {
    format!(
        "fps={fps_num}/{fps_den},scale={width}:{height}:force_original_aspect_ratio=decrease,pad={width}:{height}:(ow-iw)/2:(oh-ih)/2,setsar=1"
    )
}

/// Payload-declared copyright transform. The block is opt-in: its absence
/// keeps the historical byte-identical cut. When present, the cut is still
/// published, but the pixels and audio are altered so a copyrighted source
/// can be processed by the normal pipeline:
///   - static center crop at `1 + zoom_percent/100` (no per-frame zoompan,
///     which jitters at 1080p);
///   - optional horizontal mirror (`hflip`);
///   - optional old-television audio (band-limited + bit-crushed).
#[derive(Clone, Debug, Deserialize)]
pub struct CopyrightTransform {
    #[serde(default)]
    pub zoom_percent: f64,
    #[serde(default)]
    pub mirror: bool,
    #[serde(default)]
    pub old_tv_audio: bool,
}

impl CopyrightTransform {
    /// Canonical validation shared by every transform lane. Zero is the
    /// explicit no-op; anything outside 0..=25 is a caller bug, not a
    /// silently clamped request.
    pub fn validate(&self) -> Result<(), String> {
        if !self.zoom_percent.is_finite() || !(0.0..=25.0).contains(&self.zoom_percent) {
            return Err(format!(
                "copyright.zoom_percent must be between 0 and 25, got {}",
                self.zoom_percent
            ));
        }
        Ok(())
    }
}

/// Appends the copyright video treatment to the canonical delivery chain.
/// `duration_sec` is the clip duration, so the zoom denominator is exactly
/// the number of output frames and the final frame reaches the requested
/// percentage. A non-positive duration skips the zoom (mirror still applies).
pub fn copyright_video_filter(
    base: &str,
    transform: &CopyrightTransform,
    _duration_sec: f64,
    _fps_num: u32,
    _fps_den: u32,
    width: u32,
    height: u32,
) -> String {
    let percent = transform.zoom_percent.clamp(0.0, 25.0);
    let has_zoom = percent > 0.0;
    let mut filter = base.to_string();
    if !transform.mirror && !has_zoom && !transform.old_tv_audio {
        return filter;
    }
    if transform.mirror {
        filter.push_str(",hflip");
    }
    if has_zoom {
        // Static center crop instead of zoompan: a per-frame animated zoom
        // re-quantizes x/y on every frame and visibly jitters at 1080p. A
        // fixed crop keeps the framing rock-steady while still changing the
        // fingerprint.
        //
        // PA §6 (2026-12-26): `delivery_filter` already scales to the output
        // geometry. Appending a second `scale=...:flags=lanczos` decoded and
        // resampled the same frame twice. Fuse the crop into that existing
        // scale instead: one geometric transform, same framing, less CPU.
        let factor = 1.0 + percent / 100.0;
        let fused = format!(",crop=iw/{factor:.6}:ih/{factor:.6},scale={width}:{height}:flags=lanczos");
        if let Some(start) = filter.find(",scale=") {
            let tail = &filter[start + 1..];
            let end = tail
                .find(',')
                .map(|offset| start + 1 + offset)
                .unwrap_or(filter.len());
            filter.replace_range(start..end, &fused);
        } else {
            filter.push_str(&fused);
        }
    }
    // Light grain with a fixed pattern (`p`, no temporal `t`): it changes the
    // bytes/fingerprint but does not flicker from frame to frame.
    filter.push_str(",noise=alls=5:allf=p");
    if has_zoom {
        // The scale above drops the input SAR metadata; restate the contract.
        filter.push_str(",setsar=1");
    }
    filter
}

/// The old-television audio recipe: telephone-band filtering plus a light
/// 8-bit crush. It is intentionally mild so speech stays intelligible.
pub fn copyright_audio_filter() -> &'static str {
    "highpass=f=300,lowpass=f=3400,acrusher=bits=8:mix=0.35"
}

#[cfg(test)]
mod delivery_filter_tests {
    use super::*;

    #[test]
    fn fps_runs_before_spatial_filters_and_setsar_is_last() {
        let filter = delivery_filter(24, 1, 1920, 1080);
        assert!(filter.starts_with("fps=24/1,"), "filter = {filter}");
        let fps = filter.find("fps=").expect("fps present");
        let scale = filter.find("scale=").expect("scale present");
        let pad = filter.find("pad=").expect("pad present");
        let setsar = filter.find("setsar=1").expect("setsar present");
        assert!(fps < scale, "fps must precede scale: {filter}");
        assert!(scale < pad, "scale must precede pad: {filter}");
        assert!(pad < setsar, "setsar must close the chain: {filter}");
        assert!(filter.ends_with("setsar=1"), "filter = {filter}");
    }

    #[test]
    fn template_renders_every_geometry_from_the_profile() {
        assert_eq!(
            delivery_filter(24, 1, 1920, 1080),
            "fps=24/1,scale=1920:1080:force_original_aspect_ratio=decrease,pad=1920:1080:(ow-iw)/2:(oh-ih)/2,setsar=1"
        );
    }

    #[test]
    fn copyright_filter_is_a_noop_when_all_effects_are_off() {
        let base = delivery_filter(24, 1, 1920, 1080);
        let transform = super::CopyrightTransform {
            zoom_percent: 0.0,
            mirror: false,
            old_tv_audio: false,
        };
        assert_eq!(
            super::copyright_video_filter(&base, &transform, 4.0, 24, 1, 1920, 1080),
            base
        );
    }

    #[test]
    fn copyright_filter_uses_a_static_center_crop_and_static_grain() {
        let transform = super::CopyrightTransform {
            zoom_percent: 25.0,
            mirror: true,
            old_tv_audio: true,
        };
        let filter = super::copyright_video_filter("fps=24/1", &transform, 4.0, 24, 1, 1920, 1080);
        assert!(filter.contains(",hflip"));
        assert!(filter.contains(",crop=iw/1.250000:ih/1.250000"));
        assert!(filter.contains(",scale=1920:1080:flags=lanczos"));
        assert!(
            !filter.contains("zoompan"),
            "static crop must not animate: {filter}"
        );
        assert!(filter.contains(",noise=alls=5:allf=p"));
        assert!(filter.ends_with(",setsar=1"));
    }

    #[test]
    fn copyright_filter_scales_only_once_when_base_is_delivery_chain() {
        let transform = super::CopyrightTransform {
            zoom_percent: 5.0,
            mirror: true,
            old_tv_audio: false,
        };
        let filter = super::copyright_video_filter(
            &super::delivery_filter(24, 1, 1920, 1080),
            &transform, 4.0, 24, 1, 1920, 1080,
        );
        let scales = filter.matches("scale=").count();
        assert_eq!(scales, 1, "double scale still present: {filter}");
        assert!(filter.contains(",crop=iw/1.050000:ih/1.050000,scale=1920:1080:flags=lanczos"));
        assert!(filter.contains(",pad=1920:1080:"), "pad must survive fusion: {filter}");
        assert!(filter.ends_with(",setsar=1"));
    }

    #[test]
    fn copyright_transform_validation_is_fail_closed() {
        let bad = super::CopyrightTransform {
            zoom_percent: 26.0,
            mirror: false,
            old_tv_audio: false,
        };
        assert!(bad.validate().is_err());
        let negative = super::CopyrightTransform {
            zoom_percent: -1.0,
            mirror: false,
            old_tv_audio: false,
        };
        assert!(negative.validate().is_err());
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct MediaConfig {
    pub codec: Option<String>,
    pub preset: Option<String>,
    pub crf: Option<i32>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub fps_num: Option<u32>,
    pub fps_den: Option<u32>,
    pub keyframe_interval: Option<u32>,
    pub audio_codec: Option<String>,
    pub audio_bitrate: Option<String>,
    pub sample_rate: Option<u32>,
    pub channels: Option<u32>,
    pub duration_sec: Option<f64>,
    /// Parallel cut wave fanout (Go-owned capacity policy). Absent keeps the
    /// historical bound; 0 or above the ceiling fails closed (see
    /// [`MediaConfig::parallel_cuts`]).
    pub max_parallel_cuts: Option<u32>,
    /// Decode-acceleration policy (Go-owned). Absent/`auto` keeps the
    /// historical coupling where the encoder codec family selects the hwaccel
    /// backend; `none` pins CPU decode; `cuda`/`qsv`/`vaapi` request one
    /// backend independently of the encoder (see [`MediaConfig::decode_policy`]).
    pub decode_accelerator: Option<String>,
    /// Encoder thread budget (Go-owned) emitted as `-threads`. Absent/0 leaves
    /// the value to FFmpeg's own heuristic, which is the historical behaviour
    /// and keeps bit-reproducibility across hosts with different CPU counts.
    pub encoder_threads: Option<u32>,
}

/// Historical cut fanout bound. Default when the Go policy omits
/// `max_parallel_cuts`, so the wire contract stays backward-compatible.
pub(crate) const DEFAULT_MAX_PARALLEL_CUTS: usize = 3;

/// Hard ceiling on the cut wave fanout: above this, one batch would spawn
/// more concurrent FFmpeg processes than any shared worker survives, so the
/// mistake fails closed instead of hammering the box.
pub(crate) const MAX_PARALLEL_CUTS_CEILING: usize = 64;

/// Hard ceiling on the encoder thread budget. Above this the value is not a
/// budget but a mistake (FFmpeg also caps internally), so it fails closed.
pub(crate) const ENCODER_THREADS_CEILING: u32 = 64;

#[derive(Clone, Debug)]
pub struct VideoProfile {
    pub width: u32,
    pub height: u32,
    pub fps_num: u32,
    pub fps_den: u32,
    pub keyframe_interval: u32,
    pub audio_codec: String,
    pub audio_bitrate: String,
    pub sample_rate: u32,
    pub channels: u32,
}

impl VideoProfile {
    /// FPS as f64 — projection for logs/UI only.
    pub fn fps_float(&self) -> f64 {
        self.fps_num as f64 / self.fps_den as f64
    }
    /// Rounded integer FPS — for ffmpeg filter compatibility. Prefer fps_float().
    pub fn fps_round(&self) -> u32 {
        (self.fps_num as f64 / self.fps_den as f64).round() as u32
    }
    /// Exact rational equality — no float epsilon.
    pub fn fps_equal(&self, other: &VideoProfile) -> bool {
        self.fps_num * other.fps_den == other.fps_num * self.fps_den
    }
}

#[derive(Clone, Debug)]
pub struct EncoderPolicy {
    pub codec: String,
    pub preset: String,
    pub crf: i32,
    /// Encoder thread budget. `None` leaves the choice to FFmpeg's heuristic
    /// and keeps the historical argv byte-for-byte identical.
    pub threads: Option<u32>,
}

impl MediaConfig {
    pub fn profile(&self) -> Result<VideoProfile, MuscleError> {
        let width = required_positive(self.width, "width")?;
        let height = required_positive(self.height, "height")?;
        let fps_num = required_positive(self.fps_num, "fps_num")?;
        let fps_den = required_positive(self.fps_den, "fps_den")?;
        let keyframe_interval = required_positive(self.keyframe_interval, "keyframe_interval")?;
        let sample_rate = required_positive(self.sample_rate, "sample_rate")?;
        let channels = required_positive(self.channels, "channels")?;
        let audio_codec = required_string(self.audio_codec.as_deref(), "audio_codec")?;
        let audio_bitrate = required_string(self.audio_bitrate.as_deref(), "audio_bitrate")?;
        Ok(VideoProfile {
            width,
            height,
            fps_num,
            fps_den,
            keyframe_interval,
            audio_codec,
            audio_bitrate,
            sample_rate,
            channels,
        })
    }

    pub fn encoder(&self) -> Result<EncoderPolicy, MuscleError> {
        let codec = required_encoder_string(self.codec.as_deref(), "codec")?;
        let preset = required_encoder_string(self.preset.as_deref(), "preset")?;
        let crf = self.crf.filter(|value| *value > 0).ok_or_else(|| {
            "ENCODER_POLICY_REQUIRED: quality is required for encoded media".to_string()
        })?;
        Ok(EncoderPolicy {
            codec,
            preset,
            crf,
            threads: self.encoder_threads()?,
        })
    }

    /// Decode-acceleration policy. `None`/empty is [`crate::gpu::DecodePolicy::Auto`];
    /// any unknown token fails closed instead of silently disabling the GPU
    /// path (see [`crate::gpu::parse_decode_policy`]).
    pub(crate) fn decode_policy(&self) -> Result<crate::gpu::DecodePolicy, MuscleError> {
        crate::gpu::parse_decode_policy(self.decode_accelerator.as_deref())
            .map_err(MuscleError::generic)
    }

    /// Encoder thread budget. `None`/0 means "let FFmpeg decide"; a value above
    /// [`ENCODER_THREADS_CEILING`] fails closed.
    pub(crate) fn encoder_threads(&self) -> Result<Option<u32>, MuscleError> {
        match self.encoder_threads {
            None | Some(0) => Ok(None),
            Some(value) if value > ENCODER_THREADS_CEILING => Err(MuscleError::generic(format!(
                "ENCODER_POLICY_REQUIRED: encoder_threads exceeds the {ENCODER_THREADS_CEILING} ceiling"
            ))),
            Some(value) => Ok(Some(value)),
        }
    }

    /// Parallel cut wave fanout. `None` keeps the historical
    /// [`DEFAULT_MAX_PARALLEL_CUTS`] bound; zero or a value above the
    /// [`MAX_PARALLEL_CUTS_CEILING`] fails closed (zero would panic
    /// `chunks`, and an absurd fanout is a thundering herd on shared
    /// workers).
    pub(crate) fn parallel_cuts(&self) -> Result<usize, MuscleError> {
        match self.max_parallel_cuts {
            None => Ok(DEFAULT_MAX_PARALLEL_CUTS),
            Some(value) if (value as usize) > MAX_PARALLEL_CUTS_CEILING => {
                Err(MuscleError::generic(format!(
                    "PROFILE_REQUIRED: max_parallel_cuts exceeds the {} wave ceiling",
                    MAX_PARALLEL_CUTS_CEILING
                )))
            }
            Some(0) => Err(MuscleError::generic(
                "PROFILE_REQUIRED: max_parallel_cuts must be positive when supplied",
            )),
            Some(value) => Ok(value as usize),
        }
    }
}

fn required_positive(value: Option<u32>, field: &str) -> Result<u32, MuscleError> {
    value.filter(|value| *value > 0).ok_or_else(|| {
        MuscleError::generic(format!(
            "PROFILE_REQUIRED: {field} is required for encoded media"
        ))
    })
}

fn required_string(value: Option<&str>, field: &str) -> Result<String, MuscleError> {
    value
        .filter(|value| !value.trim().is_empty())
        .map(str::to_string)
        .ok_or_else(|| {
            MuscleError::generic(format!(
                "PROFILE_REQUIRED: {field} is required for encoded media"
            ))
        })
}

fn required_encoder_string(value: Option<&str>, field: &str) -> Result<String, MuscleError> {
    value
        .filter(|value| !value.trim().is_empty())
        .map(str::to_string)
        .ok_or_else(|| {
            MuscleError::generic(format!(
                "ENCODER_POLICY_REQUIRED: {field} is required for encoded media"
            ))
        })
}

#[cfg(test)]
mod tests {
    use super::MediaConfig;

    fn complete() -> MediaConfig {
        MediaConfig {
            codec: Some("h264_nvenc".to_string()),
            preset: Some("p1".to_string()),
            crf: Some(23),
            width: Some(1920),
            height: Some(1080),
            fps_num: Some(24),
            fps_den: Some(1),
            keyframe_interval: Some(48),
            audio_codec: Some("aac".to_string()),
            audio_bitrate: Some("128k".to_string()),
            sample_rate: Some(48000),
            channels: Some(2),
            duration_sec: None,
            max_parallel_cuts: None,
            decode_accelerator: None,
            encoder_threads: None,
        }
    }

    #[test]
    fn complete_payload_materializes_without_rust_defaults() {
        let media = complete();
        let profile = media.profile().unwrap();
        assert_eq!(profile.width, 1920);
        assert_eq!(profile.height, 1080);
        assert_eq!(profile.fps_round(), 24);
        assert_eq!(profile.fps_num, 24);
        assert_eq!(profile.fps_den, 1);
        assert_eq!(profile.keyframe_interval, 48);
        assert_eq!(profile.audio_codec, "aac");
        assert_eq!(profile.audio_bitrate, "128k");
        assert_eq!(profile.sample_rate, 48000);
        assert_eq!(profile.channels, 2);
        assert_eq!(media.encoder().unwrap().codec, "h264_nvenc");
    }

    #[test]
    fn incomplete_profile_fails_closed_instead_of_defaulting() {
        let mut media = complete();
        media.fps_num = None;
        media.fps_den = None;
        let error = media.profile().unwrap_err();
        assert!(error.contains("PROFILE_REQUIRED: fps_num"));
    }

    #[test]
    fn missing_parallel_cuts_policy_keeps_the_historical_bound() {
        assert_eq!(complete().parallel_cuts().unwrap(), 3);
    }

    #[test]
    fn parallel_cuts_policy_is_honored_when_supplied() {
        let mut media = complete();
        media.max_parallel_cuts = Some(8);
        assert_eq!(media.parallel_cuts().unwrap(), 8);
    }

    #[test]
    fn decode_policy_defaults_to_auto_and_rejects_unknown_tokens() {
        assert!(matches!(
            complete().decode_policy().unwrap(),
            crate::gpu::DecodePolicy::Auto
        ));

        let mut media = complete();
        media.decode_accelerator = Some("cuda".to_string());
        assert!(matches!(
            media.decode_policy().unwrap(),
            crate::gpu::DecodePolicy::Explicit(crate::gpu::DecodeAccelerator::Cuda)
        ));

        media.decode_accelerator = Some("nvdec".to_string());
        assert!(media
            .decode_policy()
            .unwrap_err()
            .contains("INVALID_DECODE_ACCELERATOR"));
    }

    #[test]
    fn encoder_threads_are_opt_in_and_bounded() {
        assert_eq!(complete().encoder_threads().unwrap(), None);

        let mut media = complete();
        media.encoder_threads = Some(0);
        assert_eq!(media.encoder_threads().unwrap(), None);

        media.encoder_threads = Some(4);
        assert_eq!(media.encoder_threads().unwrap(), Some(4));

        media.encoder_threads = Some(super::ENCODER_THREADS_CEILING + 1);
        assert!(media
            .encoder_threads()
            .unwrap_err()
            .contains("ENCODER_POLICY_REQUIRED: encoder_threads"));
    }

    #[test]
    fn parallel_cuts_policy_fails_closed_on_zero_and_over_ceiling() {
        let mut media = complete();
        media.max_parallel_cuts = Some(0);
        let error = media.parallel_cuts().unwrap_err();
        assert!(error.contains("must be positive"), "zero: {error}");

        media.max_parallel_cuts = Some((super::MAX_PARALLEL_CUTS_CEILING as u32) + 1);
        let error = media.parallel_cuts().unwrap_err();
        assert!(error.contains("wave ceiling"), "over-ceiling: {error}");

        // The ceiling itself stays legal.
        media.max_parallel_cuts = Some(super::MAX_PARALLEL_CUTS_CEILING as u32);
        assert_eq!(
            media.parallel_cuts().unwrap(),
            super::MAX_PARALLEL_CUTS_CEILING
        );
    }
}
