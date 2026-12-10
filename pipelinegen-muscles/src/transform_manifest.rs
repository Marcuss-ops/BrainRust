//! Manifest-aware timeline transforms — the Rust side of the overlay
//! manifest handoff (OVERLAY-MANIFEST-CONTRACT.md §3, §4).
//!
//! Two operations adopt the two wire fields the final worker must learn:
//!
//! * `project_overlay_manifest` — the §3 projection: the master video gets
//!   every manifest entry's window REPLACED by the same window of the
//!   certified artifact (packed `artifact_in_us/artifact_out_us` positions
//!   when present, else the plan position). Overlapping windows are
//!   idempotent (the packed artifact composes them at the right z-order), so
//!   the projection is pure frame substitution — no compositing.
//! * `extract_timeline_window` — the `scene.clip.{timeline_item_id,in_us,
//!   out_us}` wire: phrase-only scene clips are windows of the SAME artifact,
//!   extracted by manifest entry id instead of materialized as standalone
//!   Drive clips. This keeps timeline extraction on the media-transform path;
//!   Chronon remains responsible for final video rendering.
//!
//! Both re-encode through the canonical encoder policy (a replacement needs
//! real frames, never packets), keep the master audio verbatim where the
//! master has any (overlay segments are silent; the final audio enters once
//! at `mux_audio_copy`), and fail closed on any manifest inconsistency.

use crate::artifact::part_path;
use crate::encoder::append_video_options;
use crate::hash::sha256_file;
use crate::manifest_projection::{
    merge_pieces, resolve_entry, resolve_sub_window, us_to_frame_ceil, us_to_frame_floor,
    ProjectionPiece,
};
use crate::probe::{ffprobe_path, probe_file};
use crate::process::FFmpegRunner;
use crate::protocol::{MediaMetadata, Operation, Request, Response};
use crate::transform::finish_run;
use std::fs;
use std::path::Path;

/// `project_overlay_manifest`: replace every manifest entry's window on the
/// master with that entry's artifact window. `source_path` is the master,
/// `input_paths[0]` is the certified overlay artifact.
pub(super) fn execute_projection(request: Request) -> Response {
    let operation = Operation::ProjectOverlayManifest;
    let (master, artifacts, output) = match projection_inputs(&request, operation) {
        Ok(values) => values,
        Err(response) => return *response,
    };
    let manifest = match request.overlay_manifest.as_ref() {
        Some(manifest) => manifest,
        None => {
            return Response::failure(
                operation,
                Some(master),
                "overlay_manifest is required".to_string(),
            );
        }
    };
    let profile = match request.media.profile() {
        Ok(profile) => profile,
        Err(error) => return Response::failure(operation, Some(master), error),
    };
    let ffmpeg = request.ffmpeg_path.as_deref().unwrap_or("ffmpeg");
    let ffprobe = ffprobe_path(ffmpeg);
    let master_meta = match probe_file(&ffprobe, &master) {
        Ok(meta) => meta,
        Err(error) => return Response::failure(operation, Some(master), error),
    };
    if !master_meta.has_video {
        return Response::failure(
            operation,
            Some(master),
            "manifest projection requires a video master".to_string(),
        );
    }
    let (fps_num, fps_den) = (master_meta.fps_num, master_meta.fps_den);
    let master_frames = frame_count(&master_meta, fps_num, fps_den);
    let wire_is_set = matches!(
        &request.overlay_manifest,
        Some(crate::protocol::OverlayManifestWire::Set(_))
    );
    let mut runs = match projection_runs(
        manifest,
        &artifacts,
        &master_meta,
        master_frames,
        &ffprobe,
        wire_is_set,
    ) {
        Ok(runs) => runs,
        Err(response) => return *response,
    };
    runs.sort_by_key(|(_, piece)| (piece.master_start, piece.master_end));
    if runs
        .windows(2)
        .any(|pair| pair[1].1.master_start < pair[0].1.master_end)
    {
        return Response::failure(
            operation,
            Some(master),
            "overlapping manifest windows across artifacts".to_string(),
        );
    }

    // Whole-master coverage: master passthrough outside the runs, artifact
    // frames inside. Every segment keeps the master frame count, so a copied
    // master audio stream stays in sync.
    let segments = coverage_segments(&runs, master_frames);
    let part = part_path(&output);
        let mut command = FFmpegRunner::from_ffmpeg_path(ffmpeg).ffmpeg();
    command.args(["-hide_banner", "-loglevel", "error", "-y"]);
    // The projection decodes every input; the Go-owned decode policy must
    // apply to each of them, not only to cut_batch. `-hwaccel` is an input
    // option, so it precedes the `-i` it applies to.
    command.args(crate::gpu::request_decode_preamble(&request, ffmpeg));
    command.args(["-i", &master]);
    for artifact in &artifacts {
        command.args(crate::gpu::request_decode_preamble(&request, ffmpeg));
        command.args(["-i", artifact]);
    }
    let filter = match projection_filter(&segments, &profile) {
        Ok(filter) => filter,
        Err(error) => return Response::failure(operation, Some(master), error),
    };
    command.args(["-filter_complex", &filter, "-map", "[vout]"]);
    if master_meta.has_audio {
        command.args(["-map", "0:a?", "-c:a", "copy"]);
    } else {
        command.arg("-an");
    }
    if let Err(error) = append_video_options(&mut command, &request) {
        return Response::failure(operation, Some(master), error);
    }
    command.arg(&part);
    finish_run(operation, &master, &part, &output, command.output(), None)
}

/// Validate every artifact against the manifest and merge its entries into
/// disjoint projection runs. Each failure is already a complete Response.
fn projection_runs(
    manifest: &crate::protocol::OverlayManifestWire,
    artifacts: &[String],
    master_meta: &MediaMetadata,
    master_frames: i64,
    ffprobe: &str,
    wire_is_set: bool,
) -> Result<Vec<(usize, ProjectionPiece)>, Box<Response>> {
    let operation = Operation::ProjectOverlayManifest;
    let (fps_num, fps_den) = (master_meta.fps_num, master_meta.fps_den);
    let mut runs = Vec::new();
    for (index, (manifest, artifact)) in manifest.manifests().into_iter().zip(artifacts).enumerate()
    {
        if let Some(asset) = manifest.asset.as_ref().filter(|_| wire_is_set) {
            match fs::metadata(artifact) {
                Ok(metadata) if metadata.len() == asset.size_bytes as u64 => {}
                Ok(_) => {
                    return Err(Box::new(Response::failure(
                        operation,
                        Some(artifact.clone()),
                        "overlay artifact size mismatch".to_string(),
                    )))
                }
                Err(error) => {
                    return Err(Box::new(Response::failure(
                        operation,
                        Some(artifact.clone()),
                        error.to_string(),
                    )))
                }
            }
            match sha256_file(artifact) {
                Ok(actual) if actual.eq_ignore_ascii_case(&asset.sha256) => {}
                Ok(_) => {
                    return Err(Box::new(Response::failure(
                        operation,
                        Some(artifact.clone()),
                        "overlay artifact SHA-256 mismatch".to_string(),
                    )))
                }
                Err(error) => {
                    return Err(Box::new(Response::failure(
                        operation,
                        Some(artifact.clone()),
                        error.to_string(),
                    )))
                }
            }
        } else if manifest.asset.is_none() && wire_is_set {
            return Err(Box::new(Response::failure(
                operation,
                Some(artifact.clone()),
                "multi-artifact manifest requires certified asset".to_string(),
            )));
        }
        let meta = match probe_file(ffprobe, artifact) {
            Ok(meta) => meta,
            Err(error) => {
                return Err(Box::new(Response::failure(
                    operation,
                    Some(artifact.clone()),
                    error,
                )))
            }
        };
        if !meta.has_video {
            return Err(Box::new(Response::failure(
                operation,
                Some(artifact.clone()),
                "manifest artifact has no video".to_string(),
            )));
        }
        if let Err(error) = same_frame_grid(master_meta, &meta) {
            return Err(Box::new(Response::failure(
                operation,
                Some(artifact.clone()),
                error,
            )));
        }
        if wire_is_set {
            let Some(asset) = manifest.asset.as_ref() else {
                return Err(Box::new(Response::failure(
                    operation,
                    Some(artifact.clone()),
                    "multi-artifact manifest requires certified asset".to_string(),
                )));
            };
            if frame_count(&meta, fps_num, fps_den) != asset.frame_count {
                return Err(Box::new(Response::failure(
                    operation,
                    Some(artifact.clone()),
                    "overlay artifact frame count mismatch".to_string(),
                )));
            }
        }
        let mut pieces = Vec::new();
        for entry in &manifest.entries {
            if entry.placement.is_some() {
                return Err(Box::new(Response::failure(
                    operation,
                    Some(artifact.clone()),
                    "spatial placement is unsupported".to_string(),
                )));
            }
            match resolve_entry(
                entry,
                fps_num,
                fps_den,
                frame_count(&meta, fps_num, fps_den),
                master_frames,
            ) {
                Ok(piece) => pieces.push(piece),
                Err(error) => return Err(Box::new(Response::failure(operation, None, error))),
            }
        }
        match merge_pieces(pieces) {
            Ok(pieces) => runs.extend(pieces.into_iter().map(|piece| (index + 1, piece))),
            Err(error) => return Err(Box::new(Response::failure(operation, None, error))),
        }
    }
    Ok(runs)
}

/// `extract_timeline_window`: cut one manifest entry's artifact window (or a
/// plan sub-window of it, `scene.clip.{timeline_item_id,in_us,out_us}`) as a
/// silent video segment. `source_path` is the artifact.
pub(super) fn execute_window(request: Request) -> Response {
    let operation = Operation::ExtractTimelineWindow;
    let (artifact, output) = match window_inputs(&request, operation) {
        Ok(values) => values,
        Err(response) => return *response,
    };
    let manifest = match request.overlay_manifest.as_ref() {
        Some(manifest) => manifest,
        None => {
            return Response::failure(
                operation,
                Some(artifact),
                "overlay_manifest is required".to_string(),
            );
        }
    };
    let window = match request.timeline_window.as_ref() {
        Some(window) => window,
        None => {
            return Response::failure(
                operation,
                Some(artifact),
                "timeline_window is required".to_string(),
            );
        }
    };
    let owner = manifest.manifests().into_iter().find(|manifest| {
        manifest
            .entries
            .iter()
            .any(|entry| entry.item_id == window.timeline_item_id)
    });
    let entry = match owner.and_then(|manifest| {
        manifest
            .entries
            .iter()
            .find(|entry| entry.item_id == window.timeline_item_id)
    }) {
        Some(entry) => entry,
        None => {
            return Response::failure(
                operation,
                Some(artifact),
                format!(
                    "timeline_window references unknown manifest entry {}",
                    window.timeline_item_id
                ),
            );
        }
    };
    let wire_is_set = matches!(
        &request.overlay_manifest,
        Some(crate::protocol::OverlayManifestWire::Set(_))
    );
    if wire_is_set {
        if let Some(asset) = owner.and_then(|manifest| manifest.asset.as_ref()) {
            if let Err(error) =
                validate_timeline_asset(&artifact, asset.size_bytes as u64, &asset.sha256)
            {
                return Response::failure(operation, Some(artifact), error);
            }
        }
    }
    let (in_us, out_us) = match (window.in_us, window.out_us) {
        (Some(in_us), Some(out_us)) => match resolve_sub_window(entry, in_us, out_us) {
            Ok(span) => span,
            Err(error) => return Response::failure(operation, Some(artifact), error),
        },
        _ => (
            entry.artifact_in_us.unwrap_or(entry.in_us),
            entry.artifact_out_us.unwrap_or(entry.out_us),
        ),
    };
    let ffmpeg = request.ffmpeg_path.as_deref().unwrap_or("ffmpeg");
    let plan = match plan_window_render(&request, &artifact, ffmpeg, in_us, out_us) {
        Ok(plan) => plan,
        Err(error) => return Response::failure(operation, Some(artifact.clone()), error),
    };

        let part = part_path(&output);
    let mut command = FFmpegRunner::from_ffmpeg_path(ffmpeg).ffmpeg();
    command.args(["-hide_banner", "-loglevel", "error", "-y"]);
    command.args(crate::gpu::request_decode_preamble(&request, ffmpeg));
    command.args(["-i", &artifact]);
    let filter = window_filter(plan.start, plan.end, &plan.profile);
    command.args(["-filter_complex", &filter, "-map", "[vout]", "-an"]);
    if let Err(error) = append_video_options(&mut command, &request) {
        return Response::failure(operation, Some(artifact), error);
    }
    command.arg(&part);
    finish_run(operation, &artifact, &part, &output, command.output(), None)
}

/// Resolve and create the window extraction paths.
fn window_inputs(
    request: &Request,
    operation: Operation,
) -> Result<(String, String), Box<Response>> {
    let artifact = match request.source_path.as_deref() {
        Some(path) if !path.is_empty() && Path::new(path).is_file() => path.to_string(),
        Some(path) => {
            return Err(Box::new(Response::failure(
                operation,
                Some(path.to_string()),
                format!("source file is not readable: {path}"),
            )));
        }
        None => {
            return Err(Box::new(Response::failure(
                operation,
                None,
                "source_path is required",
            )))
        }
    };
    let output = match request.output_path.as_deref() {
        Some(path) if !path.is_empty() => path.to_string(),
        _ => {
            return Err(Box::new(Response::failure(
                operation,
                Some(artifact),
                "output_path is required",
            )));
        }
    };
    if let Some(parent) = Path::new(&output).parent() {
        if let Err(error) = fs::create_dir_all(parent) {
            return Err(Box::new(Response::failure(
                operation,
                Some(artifact),
                format!("create output directory: {error}"),
            )));
        }
    }
    Ok((artifact, output))
}

/// A multi-artifact manifest carries the certified artifact identity; verify
/// both its size and its content hash before probing.
fn validate_timeline_asset(artifact: &str, size_bytes: u64, sha256: &str) -> Result<(), String> {
    match fs::metadata(artifact) {
        Ok(metadata) if metadata.len() == size_bytes => {}
        Ok(_) => return Err("timeline artifact size mismatch".to_string()),
        Err(error) => return Err(error.to_string()),
    }
    match sha256_file(artifact) {
        Ok(actual) if actual.eq_ignore_ascii_case(sha256) => Ok(()),
        Ok(_) => Err("timeline artifact SHA-256 mismatch".to_string()),
        Err(error) => Err(error.to_string()),
    }
}

struct WindowRenderPlan {
    profile: crate::config::VideoProfile,
    start: i64,
    end: i64,
}

/// Probe the artifact and bound the requested microsecond window to its frame
/// grid. The output is silent by contract; the caller renders the cut.
fn plan_window_render(
    request: &Request,
    artifact: &str,
    ffmpeg: &str,
    in_us: i64,
    out_us: i64,
) -> Result<WindowRenderPlan, String> {
    let profile = request.media.profile().map_err(|error| error.to_string())?;
    let ffprobe = ffprobe_path(ffmpeg);
    let artifact_meta = probe_file(&ffprobe, artifact).map_err(|error| error.to_string())?;
    if !artifact_meta.has_video {
        return Err("timeline window extraction requires a video artifact".to_string());
    }
    let (fps_num, fps_den) = (artifact_meta.fps_num, artifact_meta.fps_den);
    let artifact_frames = frame_count(&artifact_meta, fps_num, fps_den);
    let start = us_to_frame_floor(in_us, fps_num, fps_den);
    let end = us_to_frame_ceil(out_us, fps_num, fps_den);
    if start >= artifact_frames {
        return Err(format!(
            "timeline window starts beyond the artifact (frame {start} of {artifact_frames})"
        ));
    }
    let end = end.min(artifact_frames);
    if end <= start {
        return Err("timeline window has an empty artifact range".to_string());
    }
    Ok(WindowRenderPlan {
        profile,
        start,
        end,
    })
}

/// Shared prologue for the projection: master + exactly one artifact input,
/// output required, output directory created.
fn projection_inputs(
    request: &Request,
    operation: Operation,
) -> Result<(String, Vec<String>, String), Box<Response>> {
    let master = match request.source_path.as_deref() {
        Some(path) if !path.is_empty() && Path::new(path).is_file() => path.to_string(),
        Some(path) => {
            return Err(Box::new(Response::failure(
                operation,
                Some(path.to_string()),
                format!("source file is not readable: {path}"),
            )));
        }
        None => {
            return Err(Box::new(Response::failure(
                operation,
                None,
                "source_path is required",
            )))
        }
    };
    let inputs = request.input_paths.clone().unwrap_or_default();
    if inputs.is_empty() {
        return Err(Box::new(Response::failure(
            operation,
            Some(master),
            "artifact inputs are required",
        )));
    }
    for artifact in &inputs {
        if !Path::new(artifact).is_file() {
            return Err(Box::new(Response::failure(
                operation,
                Some(master),
                format!("source file is not readable: {artifact}"),
            )));
        }
    }
    let output = match request.output_path.as_deref() {
        Some(path) if !path.is_empty() => path.to_string(),
        _ => {
            return Err(Box::new(Response::failure(
                operation,
                Some(master),
                "output_path is required",
            )));
        }
    };
    if let Some(parent) = Path::new(&output).parent() {
        if let Err(error) = fs::create_dir_all(parent) {
            return Err(Box::new(Response::failure(
                operation,
                Some(master),
                format!("create output directory: {error}"),
            )));
        }
    }
    Ok((master, inputs, output))
}

fn same_frame_grid(master: &MediaMetadata, artifact: &MediaMetadata) -> Result<(), String> {
    if master.fps_num == 0
        || master.fps_den == 0
        || master.fps_num * artifact.fps_den != artifact.fps_num * master.fps_den
    {
        return Err(format!(
            "manifest projection requires the artifact and master on the same frame grid \
             (master {}/{}, artifact {}/{})",
            master.fps_num, master.fps_den, artifact.fps_num, artifact.fps_den
        ));
    }
    Ok(())
}

fn frame_count(meta: &MediaMetadata, fps_num: u32, fps_den: u32) -> i64 {
    (meta.duration_sec * fps_num as f64 / fps_den as f64).round() as i64
}

/// One output segment: frames from the master (0) or the artifact (1).
struct Segment {
    input: usize,
    start_frame: i64,
    end_frame: i64,
}

/// Walk the merged runs over `[0, master_frames)`, alternating master
/// passthrough and artifact replacement. Runs are disjoint and sorted
/// (merge_pieces), so the coverage is complete and non-overlapping.
fn coverage_segments(runs: &[(usize, ProjectionPiece)], master_frames: i64) -> Vec<Segment> {
    let mut segments = Vec::new();
    let mut cursor = 0;
    for (input, run) in runs {
        if run.master_start > cursor {
            segments.push(Segment {
                input: 0,
                start_frame: cursor,
                end_frame: run.master_start,
            });
        }
        segments.push(Segment {
            input: *input,
            start_frame: run.artifact_start,
            end_frame: run.artifact_end(),
        });
        cursor = run.master_end;
    }
    if cursor < master_frames {
        segments.push(Segment {
            input: 0,
            start_frame: cursor,
            end_frame: master_frames,
        });
    }
    segments
}

/// Frame-accurate splice filtergraph: every segment is trimmed on its own
/// input's frame grid and normalized to the canonical profile, then
/// concatenated. Deliberately NO `fps` re-time here: master and artifact are
/// already on the same frame grid (same_frame_grid fail-closed above), and
/// the `fps` filter duplicates a frame at each segment end to fill its output
/// window — which would shift the §3 window mapping and inflate the frame
/// count through concat. `trim`+`setpts` preserves exact frames and timing.
fn projection_filter(
    segments: &[Segment],
    profile: &crate::config::VideoProfile,
) -> Result<String, String> {
    if segments.is_empty() {
        return Err("manifest projection produced no output segments".to_string());
    }
    let mut chains = Vec::with_capacity(segments.len());
    let mut labels = Vec::with_capacity(segments.len());
    for (index, segment) in segments.iter().enumerate() {
        chains.push(format!(
            "[{}:v]trim=start_frame={}:end_frame={},setpts=PTS-STARTPTS{}[v{}]",
            segment.input,
            segment.start_frame,
            segment.end_frame,
            normalize_chain(profile),
            index
        ));
        labels.push(format!("[v{index}]"));
    }
    chains.push(format!(
        "{}concat=n={}:v=1:a=0[vout]",
        labels.join(""),
        segments.len()
    ));
    Ok(chains.join(";"))
}

fn window_filter(
    start_frame: i64,
    end_frame: i64,
    profile: &crate::config::VideoProfile,
) -> String {
    format!(
        "[0:v]trim=start_frame={start_frame}:end_frame={end_frame},setpts=PTS-STARTPTS{}[vout]",
        normalize_chain(profile)
    )
}

/// Spatial/pixel normalization for concat compatibility. No fps re-time —
/// the frame grid is the master's and must stay exact (see projection_filter).
fn normalize_chain(profile: &crate::config::VideoProfile) -> String {
    format!(
        ",scale={}:{},setsar=1,format=yuv420p",
        profile.width, profile.height
    )
}
