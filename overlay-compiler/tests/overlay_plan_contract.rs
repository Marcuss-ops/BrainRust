//! Contract suite for the `editorial_plan.v2` envelope (TICKET-14 WP0/WP1).
//!
//! The fixtures under `tests/fixtures/overlay_plan/` are the checked-in
//! planning-input matrix: phrases only, map trim/overlap/resolution, entity
//! cards with and without verified media, editorial toggles with charts, a
//! localized run with a short-phrase scene plus an untimed fixed-media scene,
//! recap cards plus clip-start light leaks, the general chain coalescer's
//! phrase/image/mixed sequences with maps left standalone, a map collision
//! that is resolved before the surviving phrases fuse, and entity cards whose
//! portraits arrive only on the producer-resolved `media.verified_entity_assets`
//! surface (the planner, not Go, binds them). The plan files are produced by
//! the real planner with
//! `cargo run -p overlay-compiler --example compile_fixture -- <request>`.
//!
//! A missing section, an unknown version, a duplicate identity, an unmaterialized
//! semantic placeholder or an item outside its scene must fail closed: the
//! compiler returns a typed error and never an empty plan.

use overlay_compiler::{
    compile_overlay_plan_v2, EditorialPlanError, EditorialPlanV2Compiled, EditorialPlanV2Request,
    PlanItemV2,
};

struct Fixture {
    name: &'static str,
    request: &'static str,
    plan: &'static str,
}

const FIXTURES: &[Fixture] = &[
    Fixture {
        name: "minimal_phrase_only",
        request: include_str!("fixtures/overlay_plan/requests/minimal_phrase_only.request.json"),
        plan: include_str!("fixtures/overlay_plan/plans/minimal_phrase_only.plan.json"),
    },
    Fixture {
        name: "maps_trim_overlap",
        request: include_str!("fixtures/overlay_plan/requests/maps_trim_overlap.request.json"),
        plan: include_str!("fixtures/overlay_plan/plans/maps_trim_overlap.plan.json"),
    },
    Fixture {
        name: "entity_cards_verified_media",
        request: include_str!(
            "fixtures/overlay_plan/requests/entity_cards_verified_media.request.json"
        ),
        plan: include_str!("fixtures/overlay_plan/plans/entity_cards_verified_media.plan.json"),
    },
    Fixture {
        name: "editorial_toggles_charts_recap",
        request: include_str!(
            "fixtures/overlay_plan/requests/editorial_toggles_charts_recap.request.json"
        ),
        plan: include_str!("fixtures/overlay_plan/plans/editorial_toggles_charts_recap.plan.json"),
    },
    Fixture {
        name: "localized_short_phrase_empty",
        request: include_str!(
            "fixtures/overlay_plan/requests/localized_short_phrase_empty.request.json"
        ),
        plan: include_str!("fixtures/overlay_plan/plans/localized_short_phrase_empty.plan.json"),
    },
    Fixture {
        name: "recap_and_light_leaks",
        request: include_str!("fixtures/overlay_plan/requests/recap_and_light_leaks.request.json"),
        plan: include_str!("fixtures/overlay_plan/plans/recap_and_light_leaks.plan.json"),
    },
    Fixture {
        name: "general_chain_rendering",
        request: include_str!(
            "fixtures/overlay_plan/requests/general_chain_rendering.request.json"
        ),
        plan: include_str!("fixtures/overlay_plan/plans/general_chain_rendering.plan.json"),
    },
    Fixture {
        name: "chain_collision_resolution",
        request: include_str!(
            "fixtures/overlay_plan/requests/chain_collision_resolution.request.json"
        ),
        plan: include_str!("fixtures/overlay_plan/plans/chain_collision_resolution.plan.json"),
    },
    Fixture {
        name: "entity_cards_bundle_media",
        request: include_str!(
            "fixtures/overlay_plan/requests/entity_cards_bundle_media.request.json"
        ),
        plan: include_str!("fixtures/overlay_plan/plans/entity_cards_bundle_media.plan.json"),
    },
    Fixture {
        name: "chain_segments_conformance",
        request: include_str!(
            "fixtures/overlay_plan/requests/chain_segments_conformance.request.json"
        ),
        plan: include_str!("fixtures/overlay_plan/plans/chain_segments_conformance.plan.json"),
    },
];

const UNKNOWN_SCHEMA: &str = include_str!("fixtures/overlay_plan/malformed/unknown_schema.json");
const DUPLICATE_SCENE: &str = include_str!("fixtures/overlay_plan/malformed/duplicate_scene.json");
const UNMATERIALIZED_ASSET: &str =
    include_str!("fixtures/overlay_plan/malformed/unmaterialized_asset.json");

fn fixture(name: &str) -> &'static Fixture {
    FIXTURES
        .iter()
        .find(|fixture| fixture.name == name)
        .expect("known fixture")
}

fn parse_request(fixture: &str) -> EditorialPlanV2Request {
    serde_json::from_str(fixture).expect("fixture is valid request JSON")
}

fn parse_plan(fixture: &str) -> EditorialPlanV2Compiled {
    serde_json::from_str(fixture).expect("fixture is valid plan JSON")
}

fn compile(name: &str) -> EditorialPlanV2Compiled {
    let entry = fixture(name);
    let request = parse_request(entry.request);
    compile_overlay_plan_v2(&request).unwrap_or_else(|error| panic!("{}: {error}", entry.name))
}

fn compile_json(name: &str) -> String {
    serde_json::to_string_pretty(&compile(name)).expect("encode plan")
}

#[test]
fn fixture_matrix_parses_validates_and_round_trips() {
    for entry in FIXTURES {
        let request = parse_request(entry.request);
        request
            .validate()
            .unwrap_or_else(|error| panic!("{}: {error}", entry.name));
        request
            .validate_compilable()
            .unwrap_or_else(|error| panic!("{}: {error}", entry.name));
        assert_eq!(
            request.schema_version, "editorial_plan.v2",
            "{}",
            entry.name
        );
        assert_eq!(
            request.operation, "compile_editorial_plan",
            "{}",
            entry.name
        );
        assert!(!request.scenes.is_empty(), "{}", entry.name);

        let encoded = serde_json::to_string(&request).expect("encode");
        let decoded: EditorialPlanV2Request =
            serde_json::from_str(&encoded).expect("decode canonical request");
        assert_eq!(
            decoded, request,
            "{} must round-trip without loss",
            entry.name
        );

        let again = serde_json::to_string(&decoded).expect("encode twice");
        assert_eq!(
            encoded, again,
            "{} must serialize deterministically",
            entry.name
        );
    }
}

#[test]
fn fixture_matrix_carries_every_compile_input() {
    for entry in FIXTURES {
        let request = parse_request(entry.request);
        assert!(request.seal.is_some(), "{}: seal", entry.name);
        assert!(request.media.is_some(), "{}: media", entry.name);
        assert!(request.budgets.is_some(), "{}: budgets", entry.name);
        assert!(
            request.entity_timeline.is_some(),
            "{}: entity timeline",
            entry.name
        );
        assert!(
            request.editorial.is_some(),
            "{}: certified editorial manifest",
            entry.name
        );
        let scene = request.scenes.first().expect("scene");
        assert!(
            request.scene_windows.contains_key(&scene.id),
            "{}: canonical scene window",
            entry.name
        );
    }
}

#[test]
fn every_fixture_compiles_to_its_frozen_golden() {
    for entry in FIXTURES {
        assert_eq!(
            compile_json(entry.name).trim(),
            entry.plan.trim(),
            "{} drifted from its checked-in plan; regenerate the fixture \
             with examples/compile_fixture only for an intended contract change",
            entry.name
        );
    }
}

/// ROADMAP 2026-11-19 §4: every discarded candidate carries a decision with a
/// stable stage and reason code, and no decision is anonymous. The test runs
/// the whole fixture matrix, so a new lane that drops silently fails here.
#[test]
fn every_decision_is_typed_and_names_its_candidate() {
    let stages = ["candidates", "admission", "overlap", "clip"];
    let reasons = [
        "ENTITY_KIND_UNSUPPORTED",
        "MAP_COVERS_ENTITY",
        "DUPLICATE_IDENTITY",
        "DUPLICATE_NAMED_PHRASE",
        "TEXT_CARD_LIMIT",
        "NO_TIMING_WINDOW",
        "MAPS_ONLY",
        "CATEGORY_DISABLED",
        "GROUP_LIMIT",
        "BUDGET_EXCEEDED",
        "PER_SCENE_LIMIT",
        "OVERLAP_LOST",
        "CLIPPED_OUT",
    ];
    for entry in FIXTURES {
        let plan = compile(entry.name).plan;
        for decision in &plan.decisions {
            assert!(
                !decision.candidate_id.trim().is_empty(),
                "{}: a decision must name its candidate",
                entry.name
            );
            assert!(
                stages.contains(&decision.stage.as_str()),
                "{}: unknown decision stage {:?}",
                entry.name,
                decision.stage
            );
            assert!(
                reasons.contains(&decision.reason_code.as_str()),
                "{}: unknown reason code {:?}",
                entry.name,
                decision.reason_code
            );
            assert_eq!(
                "dropped", decision.outcome,
                "{}: only the dropped outcome exists today",
                entry.name
            );
        }
    }
}

#[test]
fn compilation_is_deterministic() {
    for entry in FIXTURES {
        assert_eq!(
            compile_json(entry.name),
            compile_json(entry.name),
            "{} must compile byte-identically across calls",
            entry.name
        );
    }
}

#[test]
fn every_golden_validates_against_its_request() {
    for entry in FIXTURES {
        let request = parse_request(entry.request);
        let compiled = parse_plan(entry.plan);
        compiled
            .validate_for(&request)
            .unwrap_or_else(|error| panic!("{}: {error}", entry.name));
        assert_eq!(
            compiled.plan.intake.planned,
            compiled.plan.items.len() as i64,
            "{}",
            entry.name
        );
    }
}

#[test]
fn editorial_projection_filters_a_two_word_title_and_keeps_the_bullet() {
    let plan = compile("minimal_phrase_only").plan;
    assert_eq!(plan.items.len(), 2);
    let roles: Vec<&str> = plan
        .items
        .iter()
        .filter_map(|item| {
            item.params
                .as_ref()
                .and_then(|params| params.get("editorial_role"))
                .and_then(|role| role.as_str())
        })
        .collect();
    assert_eq!(roles, vec!["scene_bullet"]);
    assert!(
        plan.items.iter().all(|item| item.text != "Nike corre"),
        "a two-word title is not a renderable block overlay"
    );
}

#[test]
fn map_windows_are_trimmed_before_budget_and_resolved_after_layout() {
    let plan = compile("maps_trim_overlap").plan;
    assert_eq!(plan.items.len(), 3, "the map lane survives admission");
    for item in &plan.items {
        assert_eq!(item.kind, "map");
        assert!(item.map.is_some(), "a map item always carries its map");
    }
    let mut windows: Vec<(i64, i64)> = plan.items.iter().map(PlanItemV2::window_us).collect();
    windows.sort_by_key(|window| window.0);
    for pair in windows.windows(2) {
        assert!(
            pair[0].1 <= pair[1].0,
            "resolved map windows must not overlap: {pair:?}"
        );
    }
    let first = windows.first().expect("first map");
    assert!(
        first.1 - first.0 < 1_500_000,
        "the earlier map must be trimmed to the next map's frame boundary"
    );
}

#[test]
fn a_grounded_place_renders_once_as_a_map_not_a_location_card() {
    let plan = compile("maps_trim_overlap").plan;
    assert!(
        plan.items.iter().all(|item| item.kind == "map"),
        "no location card may duplicate a map pin"
    );
    assert!(plan.items.iter().any(|item| item
        .map
        .as_ref()
        .and_then(|map| map.get("label"))
        .and_then(|label| label.as_str())
        == Some("Milano")));
}

#[test]
fn verified_entity_media_becomes_an_image_and_missing_media_stays_text_only() {
    let plan = compile("entity_cards_verified_media").plan;
    let verified = plan
        .items
        .iter()
        .find(|item| item.entity_id == "org:nike")
        .expect("verified entity card");
    assert_eq!(verified.kind, "entity_image");
    assert_eq!(verified.asset_refs.len(), 1);
    assert_eq!(
        verified.asset_refs[0].sha256,
        "b".repeat(64),
        "the verified content address survives unchanged"
    );
    assert_eq!(verified.entity_caption, "Nike");
    let entry = fixture("entity_cards_verified_media");
    let request = parse_request(entry.request);
    assert!(
        request
            .canvas
            .entity_image_motions
            .contains(&verified.motion_id),
        "the card entrance comes from the certified entity pool: {}",
        verified.motion_id
    );
    assert!(
        request
            .canvas
            .entity_caption_motions
            .contains(&verified.caption_motion_id),
        "the caption lane draws from its own certified pool: {}",
        verified.caption_motion_id
    );
    assert_eq!(
        verified.entity_style_id, "random",
        "an authored entity style survives the below-caption default"
    );
    assert_eq!(verified.caption_layout, "below");
    assert_eq!(verified.caption_font_family, "playfair_display_italic");
    assert_eq!(verified.caption_color, "#000000");
    assert_eq!(verified.image_preset_id, "image_scale_in");
    assert_eq!(
        verified
            .motion_params
            .as_ref()
            .and_then(|params| params.get("enter_frames"))
            .and_then(|frames| frames.as_i64()),
        Some(8),
        "entity cards enter on the certified eight-frame cascade"
    );

    let text_only = plan
        .items
        .iter()
        .find(|item| item.entity_id == "org:ferrari")
        .expect("text-only entity card");
    assert_eq!(text_only.kind, "organization");
    assert!(
        text_only.asset_refs.is_empty(),
        "an unverified entity must never become a fake image"
    );
    assert_eq!(text_only.text, "Ferrari");
}

#[test]
fn entity_card_motions_come_from_the_certified_pool_not_the_run_offset() {
    let entry = fixture("entity_cards_verified_media");
    let request = parse_request(entry.request);
    let first = compile_overlay_plan_v2(&request).expect("first compile");
    let mut shifted = request.clone();
    shifted.canvas.image_motion_offset += 1;
    let second = compile_overlay_plan_v2(&shifted).expect("shifted compile");

    let motion = |compiled: &EditorialPlanV2Compiled| {
        compiled
            .plan
            .items
            .iter()
            .find(|item| item.kind == "entity_image")
            .expect("entity image")
            .motion_id
            .clone()
    };
    assert!(
        request
            .canvas
            .entity_image_motions
            .contains(&motion(&first)),
        "the entrance must come from the request pool: {}",
        motion(&first)
    );
    assert_eq!(
        motion(&first),
        motion(&second),
        "the legacy image_motion_offset is no longer the selection authority"
    );

    // The creative seed is the only authority that resamples the lane.
    let mut seen = std::collections::BTreeSet::new();
    for suffix in 0..16 {
        let mut reseeded = request.clone();
        reseeded.plan.motion_seed = format!("{}-{suffix}", request.plan.motion_seed);
        let compiled = compile_overlay_plan_v2(&reseeded).expect("reseeded compile");
        seen.insert(motion(&compiled));
    }
    assert!(
        seen.len() > 1,
        "a new creative seed must be able to change the entrance: {seen:?}"
    );
}

#[test]
fn an_admitted_entity_image_without_a_motion_pool_fails_closed() {
    let mut request = parse_request(fixture("entity_cards_verified_media").request);
    request.canvas.entity_image_motions.clear();
    let error = compile_overlay_plan_v2(&request).expect_err("missing entity motion pool");
    assert!(
        error.to_string().contains("entity_image_motions"),
        "{error}"
    );
}

#[test]
fn an_admitted_caption_without_a_motion_pool_fails_closed() {
    let mut request = parse_request(fixture("entity_cards_verified_media").request);
    request.canvas.entity_caption_motions.clear();
    let error = compile_overlay_plan_v2(&request).expect_err("missing caption motion pool");
    assert!(
        error.to_string().contains("entity_caption_motions"),
        "{error}"
    );
}

#[test]
fn an_uncertified_entity_style_selector_is_rejected() {
    let mut request = parse_request(fixture("entity_cards_verified_media").request);
    request.canvas.entity_style_id = "not_a_certified_selector".to_string();
    let error = request.validate().expect_err("uncertified selector");
    assert!(error.to_string().contains("entity_style_id"), "{error}");
}

#[test]
fn charts_and_chapter_recaps_reach_the_final_plan() {
    let plan = compile("editorial_toggles_charts_recap").plan;
    assert_eq!(plan.chart_cards, 1, "one authorized chart reaches the seal");
    assert!(
        plan.items.iter().any(|item| item
            .params
            .as_ref()
            .and_then(|params| params.get("chart"))
            .and_then(|chart| chart.as_bool())
            == Some(true)),
        "the chart card is marked in params"
    );
    assert!(
        plan.items.iter().any(|item| item
            .params
            .as_ref()
            .and_then(|params| params.get("editorial_role"))
            .and_then(|role| role.as_str())
            == Some("scene_bullet")),
        "the anchored scene bullet survives when it duplicates the chapter bullet"
    );
    assert!(
        plan.items.iter().all(|item| item.text != "Nike corre"),
        "the canvas disabled the titles category"
    );
}

#[test]
fn recap_cards_and_clip_leaks_reach_the_final_plan() {
    let plan = compile("recap_and_light_leaks").plan;
    assert_eq!(1, plan.recap_placements);
    assert_eq!(3, plan.recap_cards);
    assert_eq!(
        3,
        plan.items
            .iter()
            .filter(|item| item
                .params
                .as_ref()
                .and_then(|params| params.get("recap"))
                .and_then(|recap| recap.as_bool())
                == Some(true))
            .count(),
        "three narrated scenes fill the placement window"
    );
    let leaks = plan
        .items
        .iter()
        .filter(|item| item.kind == "light_leak")
        .collect::<Vec<_>>();
    assert_eq!(5, leaks.len(), "one leak per real clip start");
    assert!(
        leaks
            .iter()
            .all(|item| item.motion_id.starts_with("lightleak_")),
        "every leak carries a certified light-leak motion"
    );
}

#[test]
fn general_chain_rendering_covers_phrase_image_and_mixed_sequences() {
    let plan = compile("general_chain_rendering").plan;
    let items = |kind: &str| {
        plan.items
            .iter()
            .filter(|item| item.kind == kind)
            .collect::<Vec<_>>()
    };
    for kind in ["phrase_chain", "mixed_chain"] {
        assert_eq!(items(kind).len(), 1, "one {kind} in the golden");
    }
    // Images are never fused: the two image items stay independent so each one
    // renders as its own clip, in sequence, instead of a deck of cards.
    assert_eq!(items("image_chain").len(), 0, "images are not chained");
    assert_eq!(items("image").len(), 2, "both images stay standalone");
    assert_eq!(items("map").len(), 1, "one grouped map in the golden");
    let map = items("map")[0];
    assert_eq!(
        map.params.as_ref().expect("map params")["map_group_pins"]
            .as_array()
            .map(Vec::len),
        Some(2),
        "both places stay on the grouped map"
    );

    for kind in ["phrase_chain", "mixed_chain"] {
        let item = items(kind)[0];
        let params = item.params.as_ref().expect("chain params");
        assert_eq!(params["chain_count"].as_u64(), Some(2), "{kind}");
        assert_eq!(params["chain_gap_us"].as_i64(), Some(400_000), "{kind}");
        assert_eq!(
            params["chain_camera"].as_str(),
            Some("fly_under_fade"),
            "{kind}"
        );
        assert_eq!(
            params["chain_segments"].as_array().map(Vec::len),
            Some(2),
            "{kind}"
        );
        assert_eq!(
            params["chain_motions"].as_array().map(Vec::len),
            Some(2),
            "{kind}"
        );
    }

    let phrase = items("phrase_chain")[0];
    let phrase_segments = phrase.params.as_ref().expect("params")["chain_segments"]
        .as_array()
        .expect("phrase segments");
    let first_end = phrase_segments[0]["start_us"].as_i64().unwrap()
        + phrase_segments[0]["duration_us"].as_i64().unwrap();
    let second_start = phrase_segments[1]["start_us"].as_i64().unwrap();
    assert_eq!(first_end, 1_700_000);
    assert_eq!(second_start - first_end, 400_000, "400 ms handoff");
    assert_eq!(
        phrase_segments[1]["text"].as_str(),
        Some("Il museo apre domani")
    );

    let mut images = items("image");
    images.sort_by_key(|item| item.start_us);
    assert_eq!(images[0].asset_refs[0].asset_id, "asset-chain-image-a");
    assert_eq!(images[1].asset_refs[0].asset_id, "asset-chain-image-b");
    assert_eq!(
        images[0].asset_refs[0].sha256,
        "1111111111111111111111111111111111111111111111111111111111111111"
    );
    assert_eq!(
        images[1].asset_refs[0].sha256,
        "2222222222222222222222222222222222222222222222222222222222222222"
    );
    // Each image owns its slot: no overlap, at least the readable hold, and an
    // authored centred viewport instead of the renderer's 320px side card.
    for image in &images {
        assert!(image.duration_us >= 2_500_000, "{} is readable", image.id);
        let params = image.params.as_ref().expect("params");
        assert_eq!(params["position"].as_str(), Some("center"));
        assert_eq!(params["width"].as_f64(), Some(1340.0));
        assert!(params.get("chain_count").is_none());
    }
    assert!(images[1].start_us >= images[0].start_us + images[0].duration_us);

    let mixed_segments = items("mixed_chain")[0].params.as_ref().expect("params")["chain_segments"]
        .as_array()
        .expect("mixed segments");
    assert_eq!(mixed_segments[0]["kind"].as_str(), Some("organization"));
    assert_eq!(mixed_segments[1]["kind"].as_str(), Some("text_phrase"));
    assert!(
        items("map").iter().all(|item| item
            .params
            .as_ref()
            .is_some_and(|params| params.get("chain_count").is_none())),
        "the map family is never fused into a chain"
    );
}

#[test]
fn chain_collision_resolution_yields_to_the_map_presentation_window() {
    let entry = fixture("chain_collision_resolution");
    let request = parse_request(entry.request);
    let annotations = request.scenes[0].annotations.as_ref().expect("annotations");
    let requested_starts: Vec<i64> = annotations
        .phrases
        .iter()
        .map(|phrase| phrase.start_us)
        .collect();
    assert_eq!(requested_starts, vec![2_200_000, 3_000_000]);

    let plan = compile("chain_collision_resolution").plan;
    let map = plan
        .items
        .iter()
        .find(|item| item.kind == "map")
        .expect("map");
    let (map_start, map_end) = map.window_us();
    assert_eq!(
        (map_start, map_end),
        (2_000_000, 9_000_000),
        "the map owns its camera beat up to the plan end"
    );

    // The map's presentation window now covers the frames the chain asked for.
    // The resolver refuses to composite the chain on top of the basemap, and
    // there is no room after the map inside the plan, so the colliding phrases
    // are dropped and recorded instead of silently overlapping the map.
    assert!(
        plan.items.iter().all(|item| item.kind != "phrase_chain"),
        "the colliding chain must not overlap the map"
    );
    assert_eq!(
        plan.intake.dropped_by_reason.get("overlap"),
        Some(&2),
        "both colliding phrases are accounted for"
    );
}

#[test]
fn a_localized_run_keeps_target_language_surfaces_and_skips_untimed_scenes() {
    let plan = compile("localized_short_phrase_empty").plan;
    let texts: Vec<&str> = plan
        .items
        .iter()
        .map(|item| item.text.as_str())
        .filter(|text| !text.is_empty())
        .collect();
    assert_eq!(texts, vec!["Nike runs", "north"]);
    assert!(
        plan.items.iter().all(|item| item.scene_id != "s3"),
        "the untimed fixed-media scene contributes no item"
    );
    assert!(
        plan.items
            .iter()
            .all(|item| item.text != "Nike corre al museo."),
        "no source-language surface may leak into a localized plan"
    );
}

#[test]
fn unknown_schema_versions_fail_closed() {
    let fixture = parse_request(UNKNOWN_SCHEMA);
    assert!(matches!(
        fixture.validate().expect_err("unknown version"),
        EditorialPlanError::UnsupportedSchemaVersion { .. }
    ));
    assert!(matches!(
        compile_overlay_plan_v2(&fixture).expect_err("unknown version"),
        EditorialPlanError::UnsupportedSchemaVersion { .. }
    ));
}

#[test]
fn malformed_fixtures_fail_closed() {
    let duplicate = parse_request(DUPLICATE_SCENE);
    assert!(duplicate
        .validate()
        .expect_err("duplicate scene")
        .to_string()
        .contains("duplicate scene id"));

    let placeholder = parse_request(UNMATERIALIZED_ASSET);
    assert!(placeholder
        .validate()
        .expect_err("placeholder asset")
        .to_string()
        .contains("unmaterialized semantic placeholder"));
}

#[test]
fn a_legacy_sparse_batch_is_not_a_v2_request() {
    let legacy = r#"{
        "operation": "compile_editorial_plan",
        "fps_num": 24,
        "fps_den": 1,
        "scene_windows": {"s1": [0, 3000000]},
        "items": [],
        "entity_scenes": [],
        "entrance_items": []
    }"#;
    assert!(
        serde_json::from_str::<EditorialPlanV2Request>(legacy).is_err(),
        "the sparse batch must never deserialize into the full-plan envelope"
    );
}

#[test]
fn an_item_outside_its_scene_is_rejected() {
    let entry = fixture("minimal_phrase_only");
    let request = parse_request(entry.request);
    let mut compiled = parse_plan(entry.plan);
    let item = &mut compiled.plan.items[0];
    item.start_us = 3_500_000;
    item.duration_us = 500_000;
    let error = compiled
        .validate_for(&request)
        .expect_err("item escapes the scene");
    assert!(error.to_string().contains("escapes its allowed extent"));
}

#[test]
fn duplicate_item_identity_is_rejected() {
    let mut compiled = parse_plan(fixture("minimal_phrase_only").plan);
    let duplicate: PlanItemV2 = compiled.plan.items[0].clone();
    let kind = duplicate.kind.clone();
    compiled.plan.items.push(duplicate);
    compiled.plan.intake.planned = compiled.plan.items.len() as i64;
    compiled.plan.intake.candidates = compiled.plan.items.len() as i64;
    *compiled
        .plan
        .intake
        .planned_by_kind
        .entry(kind)
        .or_default() += 1;
    let error = compiled.validate().expect_err("duplicate id");
    assert!(error.to_string().contains("duplicate item id"));
}

#[test]
fn a_plan_that_omits_items_fails_the_intake_contract() {
    let mut compiled = parse_plan(fixture("minimal_phrase_only").plan);
    compiled.plan.items.clear();
    let error = compiled.validate().expect_err("missing items");
    assert!(error.to_string().contains("final items"));
}

#[test]
fn a_missing_compile_section_fails_closed() {
    let mut request = parse_request(fixture("minimal_phrase_only").request);
    request.budgets = None;
    let error = compile_overlay_plan_v2(&request).expect_err("missing budgets");
    assert!(matches!(
        error,
        EditorialPlanError::MissingSection("budgets")
    ));
}

#[test]
fn a_missing_editorial_manifest_fails_closed() {
    let mut request = parse_request(fixture("minimal_phrase_only").request);
    request.editorial = None;
    let error = compile_overlay_plan_v2(&request).expect_err("missing editorial");
    assert!(matches!(
        error,
        EditorialPlanError::MissingSection("editorial")
    ));
}

#[test]
fn bundle_media_binds_the_card_without_a_post_plan_promotion() {
    let plan = compile("entity_cards_bundle_media").plan;
    assert_eq!(
        plan.items.len(),
        2,
        "the two adjacent cards fused, the isolated one stayed standalone"
    );
    let chain = plan
        .items
        .iter()
        .find(|item| item.kind == "image_chain")
        .expect("the fused chain");
    assert_eq!(chain.kind, "image_chain", "every segment became an image");
    assert_eq!(chain.template_id, "IMAGE_CHAIN");
    assert_eq!(
        chain.asset_refs.len(),
        2,
        "both portraits reached the chain"
    );
    // A promoted card used to invent an `image_fade_in` entrance after the
    // plan was sealed. The entity image now takes the same presentation path
    // as every other image, so no special promotion preset exists.
    assert!(chain.preset_id.is_empty(), "no post-plan preset: {chain:?}");
    let segments = chain.params.as_ref().expect("params")["chain_segments"]
        .as_array()
        .expect("segments")
        .clone();
    assert_eq!(segments.len(), 2, "promotion never drops a segment");
    for (segment, (entity, caption, asset)) in segments.iter().zip([
        ("person-ada", "Ada Lovelace", "asset-ada"),
        ("person-grace", "Grace Hopper", "asset-grace"),
    ]) {
        assert_eq!(Some("entity_image"), segment["kind"].as_str());
        assert_eq!(Some("image_popup"), segment["template_id"].as_str());
        assert_eq!(Some("image_scale_in"), segment["image_preset_id"].as_str());
        assert_eq!(Some(entity), segment["entity_id"].as_str());
        assert_eq!(Some(caption), segment["entity_caption"].as_str());
        assert_eq!(Some(asset), segment["asset_id"].as_str());
        // The segment is a normal admitted entity image: it keeps the motion,
        // style and params the planner assigned before sealing.
        assert!(
            segment["motion_id"]
                .as_str()
                .is_some_and(|motion| !motion.is_empty()),
            "the entity image keeps its planned motion: {segment:?}"
        );
        assert_eq!(
            Some("PERSON"),
            segment["params"]["entity_type"].as_str(),
            "the canonical entity type reaches the segment"
        );
    }
    // A lone card is promoted in place and keeps the planner-owned identity Go
    // projects onto OverlayItem.EntityRef (never serialized on the plan wire).
    let solo = plan
        .items
        .iter()
        .find(|item| item.id.contains("alan-turing"))
        .expect("the isolated promoted card");
    assert_eq!(solo.kind, "entity_image");
    assert_eq!(solo.template_id, "image_popup");
    assert_eq!(solo.entity_id, "person-alan");
    assert_eq!(solo.entity_caption, "Alan Turing");
    assert_eq!(solo.asset_refs.len(), 1);
    let entity_ref = solo.entity_ref.as_ref().expect("canonical identity");
    assert_eq!(entity_ref.entity_id, "person-alan");
    assert_eq!(entity_ref.entity_type, "PERSON");
    assert_eq!(entity_ref.name, "Alan Turing");
    assert_eq!(entity_ref.canonical_entity_id, "person:alan-turing");
    assert!(
        solo.text.is_empty(),
        "the promoted caption replaces the text"
    );
}

#[test]
fn verified_media_absent_leaves_the_cards_text_only() {
    let mut request = parse_request(fixture("entity_cards_bundle_media").request);
    request
        .media
        .as_mut()
        .expect("media")
        .verified_entity_assets
        .clear();
    let compiled = compile_overlay_plan_v2(&request).expect("compile");
    assert!(
        compiled
            .plan
            .items
            .iter()
            .all(|item| item.kind != "entity_image" && item.kind != "image_chain"),
        "without a verified portrait the cards stay text-only"
    );
}

#[test]
fn a_scene_window_that_disagrees_with_the_scene_is_rejected() {
    let mut request = parse_request(fixture("minimal_phrase_only").request);
    request
        .scene_windows
        .insert("s1".to_string(), [0, 1_000_000]);
    let error = request.validate_compilable().expect_err("window mismatch");
    assert!(error
        .to_string()
        .contains("does not match the scene duration"));
}

#[test]
fn an_annotation_outside_its_scene_is_rejected() {
    let mut request = parse_request(fixture("entity_cards_verified_media").request);
    let span = request.scenes[0]
        .annotations
        .as_mut()
        .expect("annotations")
        .phrases
        .first_mut()
        .expect("phrase");
    span.start_us = 2_900_000;
    span.duration_us = 900_000;
    let error = request.validate().expect_err("annotation escapes scene");
    assert!(error
        .to_string()
        .contains("escapes the owning scene window"));
}

#[test]
fn a_plan_with_a_foreign_identity_is_rejected() {
    let entry = fixture("minimal_phrase_only");
    let request = parse_request(entry.request);
    let mut compiled = parse_plan(entry.plan);
    compiled.plan.plan_id = "someone-elses-plan".to_string();
    let error = compiled
        .validate_for(&request)
        .expect_err("foreign plan id");
    assert!(error.to_string().contains("does not match the request"));
}

#[test]
fn a_plan_with_a_foreign_output_profile_is_rejected() {
    let entry = fixture("minimal_phrase_only");
    let request = parse_request(entry.request);
    let mut compiled = parse_plan(entry.plan);
    compiled.plan.output_profile_id = "someone-elses-profile".to_string();
    let error = compiled
        .validate_for(&request)
        .expect_err("foreign output profile");
    assert!(error.to_string().contains("output_profile_id"));
}

#[derive(serde::Deserialize)]
struct ProtocolManifest {
    protocol_fixtures: Vec<ProtocolFixture>,
}

#[derive(serde::Deserialize)]
struct ProtocolFixture {
    id: String,
    source: String,
    kind: String,
    expect: String,
    #[serde(default)]
    values: Vec<String>,
    error_contains: Option<String>,
}

#[test]
fn the_cross_repo_protocol_fixtures_cover_chart_layouts_and_visual_recipes() {
    // The protocol contract is vendored in this repository so standalone CI
    // checkouts can run this test without the adjacent workspace copy.
    let manifest_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../contracts/overlay-v2/manifest.json");
    let manifest: ProtocolManifest =
        serde_json::from_str(&std::fs::read_to_string(&manifest_path).expect("protocol manifest"))
            .expect("protocol manifest schema");
    assert!(!manifest.protocol_fixtures.is_empty());

    let mut ids = std::collections::BTreeSet::new();
    for fixture in &manifest.protocol_fixtures {
        assert!(ids.insert(&fixture.id), "duplicate protocol fixture id");
        assert_eq!(fixture.kind, "brainrust_request", "{}", fixture.id);

        let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join(&fixture.source);
        let raw = std::fs::read_to_string(&source)
            .unwrap_or_else(|error| panic!("{}: {error}", fixture.id));
        let value: serde_json::Value = serde_json::from_str(&raw).expect("protocol fixture JSON");
        let request = parse_request(&raw);

        match fixture.expect.as_str() {
            "compiled" => {
                request
                    .validate_compilable()
                    .expect("protocol fixture validates");
                compile_overlay_plan_v2(&request).expect("protocol fixture compiles");

                let mut observed = Vec::new();
                for scene in value["scenes"].as_array().expect("scenes") {
                    let annotations = &scene["annotations"];
                    if let Some(layout) = annotations["chart_layout"].as_str() {
                        observed.push(layout.to_string());
                    }
                    if let Some(recipe) = annotations["visual_recipe"].as_str() {
                        assert!(
                            annotations["visual_payload"].is_object(),
                            "{}: visual_payload must be an object",
                            fixture.id
                        );
                        assert_eq!(
                            annotations["visual_payload"]["recipe"], recipe,
                            "{}: visual_payload recipe must match",
                            fixture.id
                        );
                        observed.push(recipe.to_string());
                    }
                    for spec in annotations["visual_recipes"]
                        .as_array()
                        .into_iter()
                        .flatten()
                    {
                        let recipe = spec["recipe"]
                            .as_str()
                            .unwrap_or_else(|| panic!("{}: missing recipe", fixture.id));
                        assert!(
                            spec["payload"].is_object(),
                            "{}: visual_recipes payload must be an object",
                            fixture.id
                        );
                        assert_eq!(
                            spec["payload"]["recipe"], recipe,
                            "{}: visual_recipes payload recipe must match",
                            fixture.id
                        );
                        observed.push(recipe.to_string());
                    }
                }
                assert_eq!(observed, fixture.values, "{}: protocol values", fixture.id);
            }
            "rejected" => {
                let error = request
                    .validate_compilable()
                    .expect_err("unsupported protocol fixture must fail closed");
                assert!(
                    error
                        .to_string()
                        .contains(fixture.error_contains.as_deref().unwrap_or("")),
                    "{}: unexpected error: {error}",
                    fixture.id
                );
            }
            other => panic!("{}: unknown expectation {other}", fixture.id),
        }
    }
}
