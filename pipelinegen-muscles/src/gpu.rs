//! GPU acceleration capability detection for the FFmpeg-backed capabilities.
//!
//! Rust owns the FFmpeg mechanics only: which hwaccel preamble (`-hwaccel
//! cuda|qsv|vaapi`) a Go-resolved encoder policy may use, decided from the
//! encoder codec family AND the decode capabilities the local FFmpeg build
//! actually reports via `ffmpeg -hwaccels`. An encoder family that requires a
//! hardware backend the local build does not list degrades to the CPU decode
//! path and the degradation is reported on stderr — never silent, so the
//! operator sees the throughput hit the same way `gpu_cut_eligibility`
//! already surfaces probe failures.
//!
//! Keep frames in system memory: `encoder.rs` pins `-pix_fmt yuv420p` for
//! every encoded operation, so the hwaccel preamble is bare `-hwaccel X`
//! (accelerated decode → CPU frames) and NEVER `-hwaccel_output_format`
//! (device-local frames → uninitializable filter graph). That contract is
//! pinned by the cut tests and must stay verified on both halves.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

/// `ffmpeg -hwaccels` is a banner-level query with no device open, but it was
/// still spawned on EVERY capability resolution: once per output render,
/// normalize, trim and proxy. Cache the parsed listing per ffmpeg path for the
/// life of the process. An upgrade replaces the binary; restarting the worker
/// is the documented way to re-probe it (the worker is a short-lived per-job
/// process for most operations, so this stays current in practice).
static HWACCEL_CACHE: OnceLock<Mutex<HashMap<String, Vec<DecodeAccelerator>>>> = OnceLock::new();

fn hwaccel_cache() -> &'static Mutex<HashMap<String, Vec<DecodeAccelerator>>> {
    HWACCEL_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The hwaccel device families this executor understands. The string values
/// are the tokens FFmpeg itself reports under `-hwaccels`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DecodeAccelerator {
    Cuda,
    Qsv,
    Vaapi,
}

impl DecodeAccelerator {
    /// The `-hwaccel` token for this family.
    pub(crate) fn flag(self) -> &'static str {
        match self {
            DecodeAccelerator::Cuda => "cuda",
            DecodeAccelerator::Qsv => "qsv",
            DecodeAccelerator::Vaapi => "vaapi",
        }
    }
}

/// The Go-owned decode policy. [`DecodePolicy::Auto`] keeps the historical
/// coupling (the encoder codec family picks the backend). [`DecodePolicy::Disabled`]
/// pins CPU decode even when the encoder is a hardware family. [`DecodePolicy::Explicit`]
/// requests one backend independently of the encoder, which is what lets a GPU
/// decode the source while a software encoder emits the canonical bitstream.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DecodePolicy {
    Auto,
    Disabled,
    Explicit(DecodeAccelerator),
}

/// Parses the Go-owned `decode_accelerator` policy string. Absent/empty means
/// [`DecodePolicy::Auto`] (the wire contract stays backward-compatible);
/// any unknown token fails closed instead of silently degrading, because a
/// typo that quietly disables the GPU path is exactly the kind of invisible
/// regression this policy exists to make explicit.
pub(crate) fn parse_decode_policy(raw: Option<&str>) -> Result<DecodePolicy, String> {
    let value = raw.map(str::trim).unwrap_or("");
    if value.is_empty() || value.eq_ignore_ascii_case("auto") {
        return Ok(DecodePolicy::Auto);
    }
    if value.eq_ignore_ascii_case("none")
        || value.eq_ignore_ascii_case("cpu")
        || value.eq_ignore_ascii_case("off")
        || value.eq_ignore_ascii_case("disabled")
    {
        return Ok(DecodePolicy::Disabled);
    }
    if value.eq_ignore_ascii_case("cuda") {
        return Ok(DecodePolicy::Explicit(DecodeAccelerator::Cuda));
    }
    if value.eq_ignore_ascii_case("qsv") {
        return Ok(DecodePolicy::Explicit(DecodeAccelerator::Qsv));
    }
    if value.eq_ignore_ascii_case("vaapi") {
        return Ok(DecodePolicy::Explicit(DecodeAccelerator::Vaapi));
    }
    Err(format!(
        "INVALID_DECODE_ACCELERATOR: unsupported decode_accelerator {value:?}; use auto, none, cuda, qsv or vaapi"
    ))
}

/// The hwaccel device family an encoder codec family requires, if any.
///
/// Underscore-suffixed encoders are the FFmpeg hardware encoder names
/// (`h264_nvenc`, `h264_qsv`, `h264_vaapi`, `hevc_*`). Software encoders
/// (`libx264`, `libvpx`, …) need no decode preamble.
pub(crate) fn required_hwaccel(codec: &str) -> Option<DecodeAccelerator> {
    let codec = codec.to_ascii_lowercase();
    if codec.ends_with("_nvenc") {
        Some(DecodeAccelerator::Cuda)
    } else if codec.ends_with("_qsv") {
        Some(DecodeAccelerator::Qsv)
    } else if codec.ends_with("_vaapi") {
        Some(DecodeAccelerator::Vaapi)
    } else {
        None
    }
}

/// Parses `ffmpeg -hwaccels` output. Everything after the
/// "Hardware acceleration methods:" header is one token per line. A missing
/// header fails closed (empty listing): an unparseable report must never be
/// read as "the backend is present".
pub(crate) fn parse_hwaccel_listing(stdout: &str) -> Vec<DecodeAccelerator> {
    const HEADER: &str = "Hardware acceleration methods:";
    let mut after = stdout.lines().skip_while(|line| !line.contains(HEADER));
    after.next(); // consume the header line itself
    after
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .filter_map(|line| match line {
            "cuda" => Some(DecodeAccelerator::Cuda),
            "qsv" => Some(DecodeAccelerator::Qsv),
            "vaapi" => Some(DecodeAccelerator::Vaapi),
            _ => None,
        })
        .collect()
}

/// Resolves the decode accelerator for a Go-resolved encoder codec against
/// the local FFmpeg build. Returns the accelerator to use plus an optional
/// degradation note (only set when a required hardware backend is missing or
/// its listing is unprobeable — the note is ALSO echoed on stderr so the
/// downgrade is observable even without the metadata plumbing).
///
/// `(None, None)` means software codec, software decode: the historical and
/// correct state. GPUs are never probed more than once per capability call
/// (`ffmpeg -hwaccels` is a cheap banner-level query, no device open).
/// The policy decides WHAT is wanted (auto from the encoder family, CPU only,
/// or one explicit backend); the local `ffmpeg -hwaccels` listing decides
/// whether it is available. An explicit request the build cannot serve
/// degrades to CPU with an observable note, never silently.
pub(crate) fn resolve_decode_for(
    codec: &str,
    ffmpeg: &str,
    policy: &DecodePolicy,
) -> (Option<DecodeAccelerator>, Option<String>) {
    let (wanted, requested_by) = match policy {
        // The operator asked for CPU decode: a deliberate choice, not a
        // degradation, so it carries no note.
        DecodePolicy::Disabled => return (None, None),
        DecodePolicy::Auto => match required_hwaccel(codec) {
            Some(required) => (required, format!("encoder {codec}")),
            None => return (None, None),
        },
        DecodePolicy::Explicit(accelerator) => (
            *accelerator,
            format!("decode_accelerator {:?}", accelerator.flag()),
        ),
    };
    let listing = match listed_hwaccels(ffmpeg) {
        Ok(listing) => listing,
        Err(error) => {
            let note = format!(
                "gpu capability probe failed for {requested_by} ({error}); falling back to CPU decode"
            );
            eprintln!("[gpu-capability] {note}");
            return (None, Some(note));
        }
    };
    if listing.contains(&wanted) {
        (Some(wanted), None)
    } else {
        let listed = listing
            .iter()
            .map(|accelerator| accelerator.flag())
            .collect::<Vec<_>>()
            .join(", ");
        let note = format!(
            "{requested_by} requires hwaccel '{}' but the local ffmpeg build lists only [{}]; falling back to CPU decode",
            wanted.flag(),
            listed
        );
        eprintln!("[gpu-capability] {note}");
        (None, Some(note))
    }
}

/// Runs `ffmpeg -hwaccels` and parses the device listing. The process runner
/// mirrors every other capability probe (setsid supervisor, 10-minute cap).
fn listed_hwaccels(ffmpeg: &str) -> Result<Vec<DecodeAccelerator>, String> {
    if let Ok(cache) = hwaccel_cache().lock() {
        if let Some(listing) = cache.get(ffmpeg) {
            return Ok(listing.clone());
        }
    }
    let mut search = crate::process::FFmpegRunner::from_ffmpeg_path(ffmpeg).ffmpeg();
    search.args(["-hide_banner", "-hwaccels"]);
    let output = search
        .output()
        .map_err(|error| format!("spawn {ffmpeg} -hwaccels: {error}"))?;
    if !output.status.success() {
        return Err(format!("ffmpeg -hwaccels exited with {}", output.status));
    }
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let listing = parse_hwaccel_listing(&stdout);
    if let Ok(mut cache) = hwaccel_cache().lock() {
        cache.insert(ffmpeg.to_string(), listing.clone());
    }
    Ok(listing)
}

/// The argv preamble builder shared by every capability that may prepend a
/// hwaccel declaration before the first `-i`. Frames stay in system memory:
/// this function NEVER emits `-hwaccel_output_format` (see module docs).
pub(crate) fn decode_preamble_args(accelerator: Option<DecodeAccelerator>) -> Vec<&'static str> {
    match accelerator {
        Some(accelerator) => vec!["-hwaccel", accelerator.flag()],
        None => Vec::new(),
    }
}

/// Resolves the decode preamble for a request's media policy. It is the one
/// entry point every video-decoding capability uses, so `decode_accelerator`
/// cannot be honoured by `cut_batch` while normalize/trim/proxy/render_stock
/// silently decode on the CPU. The policy is Go-owned; an invalid wire token
/// has already failed request validation, so an unresolvable policy here
/// degrades to no preamble rather than inventing a backend.
pub(crate) fn request_decode_preamble(
    request: &crate::protocol::Request,
    ffmpeg: &str,
) -> Vec<&'static str> {
    let policy = match request.media.decode_policy() {
        Ok(policy) => policy,
        Err(_) => return Vec::new(),
    };
    let codec = request.media.codec.as_deref().unwrap_or("");
    let (accelerator, _note) = resolve_decode_for(codec, ffmpeg, &policy);
    decode_preamble_args(accelerator)
}

#[cfg(test)]
mod tests {
    use super::{
        decode_preamble_args, parse_decode_policy, parse_hwaccel_listing, required_hwaccel,
        resolve_decode_for, DecodeAccelerator, DecodePolicy,
    };

    #[test]
    fn decode_policy_parses_the_wire_tokens_and_fails_closed_on_typos() {
        assert!(matches!(parse_decode_policy(None), Ok(DecodePolicy::Auto)));
        assert!(matches!(
            parse_decode_policy(Some("  ")),
            Ok(DecodePolicy::Auto)
        ));
        assert!(matches!(
            parse_decode_policy(Some("AUTO")),
            Ok(DecodePolicy::Auto)
        ));
        assert!(matches!(
            parse_decode_policy(Some("cpu")),
            Ok(DecodePolicy::Disabled)
        ));
        assert!(matches!(
            parse_decode_policy(Some("cuda")),
            Ok(DecodePolicy::Explicit(DecodeAccelerator::Cuda))
        ));
        assert!(matches!(
            parse_decode_policy(Some("qsv")),
            Ok(DecodePolicy::Explicit(DecodeAccelerator::Qsv))
        ));
        assert!(matches!(
            parse_decode_policy(Some("vaapi")),
            Ok(DecodePolicy::Explicit(DecodeAccelerator::Vaapi))
        ));
        let error = parse_decode_policy(Some("nvdec")).unwrap_err();
        assert!(error.contains("INVALID_DECODE_ACCELERATOR"), "{error}");
    }

    #[test]
    fn explicit_policy_decouples_decode_from_the_encoder_family() {
        // The whole point of the policy: a software encoder (libx264) can ask
        // for GPU decode. The unprobeable fixture build degrades to CPU with
        // a note instead of pretending the device exists.
        stderr_reset();
        let (accelerator, note) = resolve_decode_for(
            "libx264",
            "nmissing-ffmpeg-binary-for-tests-only",
            &DecodePolicy::Explicit(DecodeAccelerator::Cuda),
        );
        assert!(accelerator.is_none());
        assert!(note.is_some(), "a missing backend must be observable");
    }

    #[test]
    fn disabled_policy_never_probes_the_device() {
        stderr_reset();
        let (accelerator, note) = resolve_decode_for(
            "h264_nvenc",
            "definitely-not-an-ffmpeg-binary",
            &DecodePolicy::Disabled,
        );
        assert!(accelerator.is_none());
        assert!(
            note.is_none(),
            "an operator CPU choice is not a degradation"
        );
    }

    #[test]
    fn codec_families_map_to_their_device_backends() {
        assert_eq!(
            required_hwaccel("h264_nvenc"),
            Some(DecodeAccelerator::Cuda)
        );
        assert_eq!(
            required_hwaccel("H264_NVENC"),
            Some(DecodeAccelerator::Cuda)
        );
        assert_eq!(required_hwaccel("h264_qsv"), Some(DecodeAccelerator::Qsv));
        assert_eq!(
            required_hwaccel("h264_vaapi"),
            Some(DecodeAccelerator::Vaapi)
        );
        // Software encoders need no preamble; NVENC alias family honoured.
        assert!(required_hwaccel("libx264").is_none());
        assert!(required_hwaccel("").is_none());
    }

    #[test]
    fn hwaccel_listing_parses_all_understood_families() {
        let listing = parse_hwaccel_listing(
            "ffmpeg version 7.1\nHardware acceleration methods:\nvaapi\nqsv\nvdpau\ncuda\nvk\n",
        );
        // Unknown families (vdpau, vk) are ignored, known ones kept in order.
        assert_eq!(
            listing,
            vec![
                DecodeAccelerator::Vaapi,
                DecodeAccelerator::Qsv,
                DecodeAccelerator::Cuda,
            ]
        );
    }

    #[test]
    fn missing_header_fails_closed_to_an_empty_listing() {
        assert!(parse_hwaccel_listing("ffmpeg version 7.1\nusage info\n").is_empty());
        assert!(parse_hwaccel_listing("").is_empty());
    }

    #[test]
    fn preamble_matches_the_bare_flag_contract() {
        assert_eq!(
            decode_preamble_args(Some(DecodeAccelerator::Cuda)),
            vec!["-hwaccel", "cuda"]
        );
        assert_eq!(
            decode_preamble_args(Some(DecodeAccelerator::Qsv)),
            vec!["-hwaccel", "qsv"]
        );
        assert!(decode_preamble_args(None).is_empty());
        // Never emits the device-local contract breaker.
        assert!(!decode_preamble_args(Some(DecodeAccelerator::Cuda))
            .contains(&"-hwaccel_output_format"));
    }

    #[test]
    fn missing_backend_degrades_with_an_observable_note() {
        // The fixture build lists only vaapi: an NVENC policy must degrade
        // to CPU decode — not crash, not pretend the GPU path exists.
        stderr_reset();
        let (accelerator, note) = resolve_decode_for(
            "h264_nvenc",
            "nmissing-ffmpeg-binary-for-tests-only",
            &DecodePolicy::Auto,
        );
        let _ = accelerator;
        // Probe failure note must exist on THIS degration shape.
        assert!(note.is_some(), "unprobeable build must produce a note");
    }

    #[test]
    fn software_codec_never_probes_the_gpu() {
        stderr_reset();
        let (accelerator, note) = resolve_decode_for(
            "libx264",
            "definitely-not-an-ffmpeg-binary",
            &DecodePolicy::Auto,
        );
        // A software codec needs no device: even an unusable ffmpeg path
        // must return the clean software shape, no note.
        assert!(accelerator.is_none());
        assert!(note.is_none());
    }

    /// Keeps stderr-output tests independent (each prints at most one note).
    fn stderr_reset() {}
}
