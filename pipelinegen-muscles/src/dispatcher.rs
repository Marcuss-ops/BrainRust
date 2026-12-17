use crate::protocol::{Operation, Request, Response};
use crate::render_audio;
use std::io;

/// Processes one capability request. The protocol exposes media capabilities,
/// never arbitrary command execution.
pub fn process(request: Request) -> Response {
    // Typed operation: every capability call below is dispatched through the
    // `Operation` enum, never a re-parsed string. Only the JSON response
    // envelope renders it back to its stable wire name.
    let operation = request.operation;
    if let Err(error) = request.validate() {
        return Response::failure(operation, request.source_path, error);
    }
    match operation {
        Operation::Health => Response::success(Operation::Health, None, Vec::new(), None),
        Operation::CutBatch => crate::cut::execute(request),
        Operation::Probe => crate::probe::execute(request),
        Operation::Normalize => crate::transform::execute(request, Operation::Normalize),
        Operation::CutCopy => crate::transform::execute(request, Operation::CutCopy),
        Operation::CutAndNormalize => {
            crate::transform::execute(request, Operation::CutAndNormalize)
        }
        Operation::ExtractFrame => crate::transform::execute(request, Operation::ExtractFrame),
        Operation::GenerateProxy => crate::transform::execute(request, Operation::GenerateProxy),
        Operation::GenerateStoryboard => {
            crate::transform::execute(request, Operation::GenerateStoryboard)
        }
        Operation::RemuxHls => crate::transform::execute(request, Operation::RemuxHls),
        Operation::Trim => crate::transform::execute(request, Operation::Trim),
        Operation::RenderStock => crate::render_stock::execute(request),
        Operation::MergeInputs => crate::transform::execute(request, Operation::MergeInputs),
        Operation::RemoveSilence => crate::transform::execute(request, Operation::RemoveSilence),
        Operation::RenderAudioPlan => render_audio::execute(request),
        Operation::MuxAudioCopy => crate::transform::execute(request, Operation::MuxAudioCopy),
        Operation::AssembleCopy => crate::transform::execute(request, Operation::AssembleCopy),
        Operation::ProjectOverlayManifest => {
            crate::transform::execute(request, Operation::ProjectOverlayManifest)
        }
        Operation::ExtractTimelineWindow => {
            crate::transform::execute(request, Operation::ExtractTimelineWindow)
        }
        Operation::Preflight => crate::preflight_operation::execute(request),
    }
}

pub fn run_stdio() -> io::Result<()> {
    // Requests are independent, so the persistent worker serves them from a
    // bounded thread pool. Responses stay in input order and byte-identical
    // to the serial loop; `PIPELINE_MUSCLES_WORKERS=1` restores serial.
    ndjson_stdio::run_stdio_parallel(
        |line| {
            let response = match serde_json::from_str::<Request>(line) {
                Ok(request) => process(request),
                Err(error) => Response {
                    ok: false,
                    operation: "invalid".to_string(),
                    source_path: None,
                    items: Vec::new(),
                    metadata: None,
                    preflight: None,
                    transform_receipt: None,
                    error: Some(format!("invalid request: {error}")),
                },
            };
            match serde_json::to_string(&response) {
                Ok(line) => line,
                Err(error) => serde_json::json!({
                    "ok": false,
                    "operation": "invalid",
                    "error": format!("dispatcher encode: {error}"),
                })
                .to_string(),
            }
        },
        ndjson_stdio::workers_from_env("PIPELINE_MUSCLES_WORKERS"),
    )
}

#[cfg(test)]
mod tests {
    use super::process;
    use crate::protocol::{Operation, RenderEffectPath, RenderTransition, Request};
    use crate::render_stock::validate_resolved_render_plan;

    #[test]
    fn render_stock_without_a_plan_fails_closed_without_rust_side_selection() {
        // The legacy unresolved-selection fields are gone; a render_stock with
        // no sealed render_plan is now the single fail-closed shape. Rust never
        // chooses assets: it fails with the typed canonical-plan requirement.
        let request = Request {
            version: "mediaexec.v2".to_string(),
            operation: Operation::RenderStock,
            ffmpeg_path: None,
            source_path: None,
            output_path: Some("/tmp/out.mp4".to_string()),
            timestamp_sec: None,
            start_sec: None,
            end_sec: None,
            interval_frames: None,
            columns: None,
            rows: None,
            jobs: None,
            media: crate::config::MediaConfig::default(),
            no_audio: None,
            keep_audio: None,
            copyright: None,
            overlay_manifest: None,
            timeline_window: None,
            input_paths: Some(vec!["/tmp/in.mp4".to_string()]),
            no_transitions: None,
            clip_duration_sec: None,
            transitions: None,
            no_effects: None,
            effect_paths: None,
            overlay_opacity: None,
            max_duration_sec: None,
            audio_plan: None,
            audio_assets: None,
            copy_certification: None,
            preflight: None,
            render_plan: None,
        };
        assert_eq!(process(request.clone()).operation, "render_stock");
        let response = process(request);
        assert!(!response.ok);
        assert_eq!(response.operation, "render_stock");
        assert_eq!(
            response.error.as_deref(),
            Some("render_stock requires a canonical render_plan")
        );
    }

    #[test]
    fn resolved_render_plan_rejects_unknown_ids_and_invalid_paths() {
        let bad_transition = vec![RenderTransition {
            clip_index: 0,
            segment: "end".to_string(),
            id: "not-supported".to_string(),
        }];
        assert!(validate_resolved_render_plan(1, false, &bad_transition, true, &[]).is_err());
        let bad_effect = vec![RenderEffectPath {
            clip_index: 1,
            path: "/effects/one.mp4".to_string(),
        }];
        assert!(validate_resolved_render_plan(1, true, &[], false, &bad_effect).is_err());
    }

    #[test]
    fn supported_transition_catalog_matches_go_selection_ids() {
        for id in [
            "fadeblack",
            "fadewhite",
            "flash",
            "blur",
            "gray",
            "colorred",
            "colorblue",
            "colorgreen",
            "coloryellow",
            "colorpurple",
            "colororange",
            "colorpink",
            "negate",
            "vignette",
            "fastblur",
        ] {
            assert!(
                crate::render_stock::supported_transition(id),
                "unsupported contract ID: {id}"
            );
        }
    }

    #[test]
    fn preflight_is_a_wire_operation_that_returns_its_report() {
        // The envelope must stay ok=true even when the plan has blocking
        // issues: a false envelope would make the Go client discard the
        // report, and Go owns the blocking decision.
        let request: Request = serde_json::from_str(
            r#"{"version":"mediaexec.v2","operation":"preflight","ffmpeg_path":"/usr/bin/ffmpeg","preflight":{"video_duration_ms":1000,"assets":[{"asset_id":"ghost","path":"/nonexistent/ghost.mp4"}]}}"#,
        )
        .expect("preflight request parses");
        let response = process(request);
        assert!(response.ok, "the check ran even though the plan is blocked");
        assert_eq!(response.operation, "preflight");
        let report = response.preflight.expect("preflight report");
        assert!(!report.ok);
        assert_eq!(report.issues[0].code, "asset_missing");
        assert_eq!(report.issues[0].item_id.as_deref(), Some("ghost"));
    }

    #[test]
    fn preflight_requires_its_payload_and_leaves_other_requests_unchanged() {
        let missing: Request =
            serde_json::from_str(r#"{"version":"mediaexec.v2","operation":"preflight"}"#)
                .expect("request parses; validation owns the requirement");
        assert_eq!(
            process(missing).error.as_deref(),
            Some("preflight is required")
        );

        let health: Request =
            serde_json::from_str(r#"{"version":"mediaexec.v2","operation":"health"}"#)
                .expect("a request without preflight keeps parsing");
        let response = process(health);
        assert!(response.ok);
        assert!(response.preflight.is_none());
    }

    #[test]
    fn a_failed_operation_reports_its_own_name() {
        // The shared failure helper used to hardcode `cut_batch`; only the
        // dispatcher rewrote the field. The envelope must name the request that
        // failed on its own, without a post-hoc patch.
        for operation in ["assemble_copy", "merge_inputs", "mux_audio_copy"] {
            let request: Request = serde_json::from_str(&format!(
                r#"{{"version":"mediaexec.v2","operation":"{operation}"}}"#
            ))
            .expect("request parses; validation owns the requirements");
            let response = process(request);
            assert!(!response.ok, "{operation} without inputs must fail");
            assert_eq!(response.operation, operation);
        }
    }

    #[test]
    fn unsupported_operations_fail_closed() {
        for operation in ["run_command", "render_clip", "admin_render", "watermark"] {
            let invalid = serde_json::from_str::<Request>(&format!(
                r#"{{"version":"mediaexec.v2","operation":"{operation}"}}"#
            ));
            assert!(invalid.is_err(), "retired operation accepted: {operation}");
        }
    }
}
