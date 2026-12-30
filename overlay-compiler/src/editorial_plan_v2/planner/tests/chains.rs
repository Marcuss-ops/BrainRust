#[test]
fn chain_reserves_its_window_from_standalone_overlays() {
    let chain = chain_item("chain", 1_647_000, 8_300_000, &[(1_647_000, 2_500_000)]);
    let overlapped = overlay_item("photo", "image", "IMAGE_OVERLAY", 5_000_000, 5_000_000);
    let after = overlay_item("later", "image", "IMAGE_OVERLAY", 10_000_000, 2_000_000);
    let resolved = resolve_chain_overlaps(vec![chain, overlapped, after]);
    let ids: Vec<&str> = resolved.iter().map(|item| item.id.as_str()).collect();
    assert_eq!(vec!["chain", "photo", "later"], ids);
    let photo = resolved.iter().find(|item| item.id == "photo").unwrap();
    assert_eq!((5_000_000, 10_000_000), photo.window_us());
}

#[test]
fn chain_keeps_its_background_layer() {
    let chain = chain_item(
        "chain",
        0,
        5_000_000,
        &[(0, 2_500_000), (2_900_000, 2_100_000)],
    );
    let background = overlay_item("bg", "image", "background", 0, 5_000_000);
    let resolved = resolve_chain_overlaps(vec![chain, background]);
    let ids: Vec<&str> = resolved.iter().map(|item| item.id.as_str()).collect();
    assert_eq!(vec!["chain", "bg"], ids);
}

#[test]
fn chain_overlap_keeps_resolved_map_items() {
    let chain = chain_item("chain", 0, 5_000_000, &[(0, 2_500_000)]);
    let mut map = overlay_item("map", "map", "MAP", 1_000_000, 3_000_000);
    map.map = Some(serde_json::json!({"entity_id": "catskill"}));
    map.duration_us = 0;
    map.start_ms = 1_000;
    map.end_ms = 4_000;

    let resolved =
        resolve_chain_overlaps_with_scene_ends(vec![chain, map], &chain_ends(10_000_000));
    let map = resolved
        .iter()
        .find(|item| item.id == "map")
        .expect("resolved map");
    assert_eq!((2_500_000, 5_500_000), map.window_us());
}

#[test]
fn optional_chain_yields_to_overlapping_entity_portrait() {
    let chain = chain_item("chain", 0, 10_000_000, &[(0, 10_000_000)]);
    let portrait = overlay_item(
        "portrait",
        "entity_image",
        "ENTITY_IMAGE",
        6_000_000,
        1_000_000,
    );

    let mut decisions = Vec::new();
    let resolved = resolve_chain_overlaps_with_scene_ends_and_decisions(
        vec![chain, portrait],
        &chain_ends(10_000_000),
        &mut decisions,
    );
    assert_eq!(
        vec!["portrait"],
        resolved
            .iter()
            .map(|item| item.id.as_str())
            .collect::<Vec<_>>()
    );
    assert_eq!(1, decisions.len());
    assert_eq!("ENTITY_IMAGE_PRIORITY", decisions[0].reason_code);
}

#[test]
fn two_entity_portraits_losing_to_the_same_chain_get_two_distinct_gaps() {
    // Regression R61 08:15: both portraits lost to the same mixed chain and
    // both picked the first free gap after it, ending at the same ms.
    let mut chain = chain_item("timeline", 0, 8_000_000, &[(0, 8_000_000)]);
    chain.params = Some(serde_json::json!({"chain_sequence_id": "required-dates"}));
    let costanzo = overlay_item(
        "portrait-costanzo",
        "entity_image",
        "ENTITY_IMAGE",
        2_000_000,
        2_500_000,
    );
    let maria = overlay_item(
        "portrait-maria",
        "entity_image",
        "ENTITY_IMAGE",
        3_000_000,
        2_500_000,
    );

    let resolved = resolve_chain_overlaps_with_scene_ends(
        vec![chain, costanzo, maria],
        &chain_ends(20_000_000),
    );
    let first = resolved
        .iter()
        .find(|item| item.id == "portrait-costanzo")
        .expect("first portrait");
    let second = resolved
        .iter()
        .find(|item| item.id == "portrait-maria")
        .expect("second portrait");
    assert!(
        first.window_us().1 <= second.window_us().0 || second.window_us().1 <= first.window_us().0,
        "portraits must not overlap: {first:?} {second:?}"
    );
    assert_ne!(first.window_us(), second.window_us());
    assert!(first.window_us().0 >= 8_000_000);
    assert!(second.window_us().0 >= 8_000_000);
    assert_plan_valid(resolved);
}

#[test]
fn explicit_chain_keeps_its_sequence_and_reanchors_overlapping_entity_portrait() {
    let mut chain = chain_item("timeline", 0, 5_000_000, &[(0, 5_000_000)]);
    chain.params = Some(serde_json::json!({"chain_sequence_id": "required-dates"}));
    let portrait = overlay_item(
        "portrait",
        "entity_image",
        "ENTITY_IMAGE",
        2_000_000,
        2_500_000,
    );

    let resolved =
        resolve_chain_overlaps_with_scene_ends(vec![chain, portrait], &chain_ends(10_000_000));
    let timeline = resolved
        .iter()
        .find(|item| item.id == "timeline")
        .expect("date chain");
    let portrait = resolved
        .iter()
        .find(|item| item.id == "portrait")
        .expect("portrait");
    assert_eq!((0, 5_000_000), timeline.window_us());
    assert_eq!((5_000_000, 7_500_000), portrait.window_us());
}

fn assert_plan_valid(items: Vec<PlanItemV2>) {
    let planned = items.len() as i64;
    let plan: crate::editorial_plan_v2::FinalPlanV2 = serde_json::from_value(serde_json::json!({
        "schema_version": "editorial_plan.v2",
        "plan_id": "plan-1",
        "video_id": "video-1",
        "language": "it",
        "width": 1920,
        "height": 1080,
        "fps_num": 30,
        "fps_den": 1,
        "intake": {"planned": planned, "candidates": planned},
        "items": items,
    }))
    .expect("plan decodes");
    plan.validate().expect("valid plan");
}

#[test]
fn cumulative_chain_keeps_a_map_in_an_authored_pause() {
    let chain = chain_item(
        "chain",
        10_000_000,
        30_000_000,
        &[
            (10_000_000, 4_000_000),
            (18_000_000, 4_000_000),
            (32_000_000, 8_000_000),
        ],
    );
    let mut map = overlay_item("map", "map", "MAP", 22_000_000, 8_000_000);
    map.map = Some(serde_json::json!({"entity_id": "france"}));

    let resolved =
        resolve_chain_overlaps_with_scene_ends(vec![chain, map], &chain_ends(40_000_000));
    let map = resolved
        .iter()
        .find(|item| item.id == "map")
        .expect("resolved map");
    assert_eq!((22_000_000, 30_000_000), map.window_us());
    assert_plan_valid(resolved);
}

#[test]
fn cumulative_chain_moves_a_map_off_a_segment_into_a_pause() {
    let chain = chain_item(
        "chain",
        10_000_000,
        30_000_000,
        &[
            (10_000_000, 4_000_000),
            (18_000_000, 4_000_000),
            (32_000_000, 8_000_000),
        ],
    );
    let mut map = overlay_item("map", "map", "MAP", 12_000_000, 8_000_000);
    map.map = Some(serde_json::json!({"entity_id": "france"}));

    let resolved =
        resolve_chain_overlaps_with_scene_ends(vec![chain, map], &chain_ends(40_000_000));
    let map = resolved
        .iter()
        .find(|item| item.id == "map")
        .expect("resolved map");
    assert_eq!((22_000_000, 30_000_000), map.window_us());
    assert_plan_valid(resolved);
}

#[test]
fn timeline_dates_use_chain_gaps_and_keep_a_readable_hold() {
    let chain = chain_item(
        "chain",
        0,
        12_700_000,
        &[(0, 2_500_000), (8_700_000, 4_000_000)],
    );
    let mut date_in_gap = overlay_item(
        "date-gap",
        "number",
        "TIMELINE_DATE_CARD",
        4_500_000,
        5_000_000,
    );
    date_in_gap.scene_id = "scene-1".to_string();
    let mut date_at_segment_tail = overlay_item(
        "date-tail",
        "number",
        "TIMELINE_DATE_CARD",
        12_600_000,
        5_000_000,
    );
    date_at_segment_tail.scene_id = "scene-1".to_string();
    let blocked_image = overlay_item("photo", "image", "IMAGE_OVERLAY", 4_000_000, 1_000_000);

    let resolved = resolve_chain_overlaps(vec![
        chain,
        date_in_gap,
        date_at_segment_tail,
        blocked_image,
    ]);
    let date_gap = resolved
        .iter()
        .find(|item| item.id == "date-gap")
        .expect("date in gap");
    assert_eq!((4_500_000, 8_700_000), date_gap.window_us());
    let date_tail = resolved
        .iter()
        .find(|item| item.id == "date-tail")
        .expect("date after segment");
    assert_eq!((12_700_000, 17_700_000), date_tail.window_us());
    let photo = resolved
        .iter()
        .find(|item| item.id == "photo")
        .expect("photo fits in the two-second gap before the date");
    assert_eq!((2_500_000, 4_500_000), photo.window_us());
}

#[test]
fn scene_image_uses_chain_gap_before_being_pruned() {
    let chain = chain_item(
        "chain",
        0,
        12_700_000,
        &[(0, 2_500_000), (8_700_000, 4_000_000)],
    );
    let photo = overlay_item("photo", "image", "IMAGE_OVERLAY", 9_000_000, 3_000_000);
    let resolved = resolve_chain_overlaps(vec![chain, photo]);
    let photo = resolved
        .iter()
        .find(|item| item.id == "photo")
        .expect("photo moved to gap");
    assert_eq!((2_500_000, 5_500_000), photo.window_us());
}

#[test]
fn scene_image_uses_free_space_after_chain_segments() {
    let chain = chain_item(
        "chain-after",
        5_000_000,
        5_000_000,
        &[(5_000_000, 2_000_000)],
    );
    let photo = overlay_item(
        "photo-after",
        "image",
        "IMAGE_OVERLAY",
        6_000_000,
        2_000_000,
    );
    let resolved = resolve_chain_overlaps(vec![chain, photo]);
    let photo = resolved
        .iter()
        .find(|item| item.id == "photo-after")
        .expect("photo moved into the suffix after the chain");
    assert_eq!((7_000_000, 9_500_000), photo.window_us());
}

#[test]
fn chain_window_uses_absolute_end_not_start_plus_end() {
    let chain = chain_item(
        "late-chain",
        10_000_000,
        5_000_000,
        &[(10_000_000, 2_000_000)],
    );
    let photo = overlay_item(
        "late-photo",
        "image",
        "IMAGE_OVERLAY",
        12_000_000,
        2_000_000,
    );
    let resolved = resolve_chain_overlaps(vec![chain, photo]);
    let photo = resolved
        .iter()
        .find(|item| item.id == "late-photo")
        .expect("photo fits after the chain's visible segment");
    assert_eq!((12_000_000, 14_000_000), photo.window_us());
}

#[test]
fn date_is_not_blocked_by_a_chain_that_loses_chain_admission() {
    let winner = chain_item("winner", 0, 5_000_000, &[(0, 2_500_000)]);
    let loser = chain_item("loser", 4_000_000, 5_000_000, &[(6_000_000, 2_500_000)]);
    let mut date = overlay_item(
        "date-after-loser",
        "number",
        "TIMELINE_DATE_CARD",
        6_000_000,
        5_000_000,
    );
    date.scene_id = "scene-1".to_string();

    let resolved = resolve_chain_overlaps(vec![winner, loser, date]);
    let date = resolved
        .iter()
        .find(|item| item.id == "date-after-loser")
        .expect("date is outside the surviving chain");
    assert_eq!((6_000_000, 11_000_000), date.window_us());
    assert!(!resolved.iter().any(|item| item.id == "loser"));
}

#[test]
fn chain_drops_a_tail_below_the_readable_minimum() {
    let request = request();
    let chain = chain_item(
        "chain",
        0,
        3_000_000,
        &[
            (0, 1_000_000),
            (1_000_000, 1_000_000),
            (2_000_000, 1_000_000),
        ],
    );
    let clipped = clip_items_to_scene_bounds(vec![chain], &request, &mut Vec::new());
    assert_eq!(1, clipped.len());
    let item = &clipped[0];
    assert_eq!((0, 2_000_000), item.window_us());
    let params = item.params.as_ref().expect("params");
    assert_eq!(2, params["chain_count"].as_i64().unwrap());
    assert_eq!(2, params["chain_segments"].as_array().unwrap().len());
    assert_eq!(2, params["chain_motions"].as_array().unwrap().len());
}

#[test]
fn chain_without_two_readable_segments_is_dropped() {
    let request = request();
    let chain = chain_item(
        "chain",
        0,
        2_000_000,
        &[(0, 1_500_000), (1_500_000, 500_000)],
    );
    let clipped = clip_items_to_scene_bounds(vec![chain], &request, &mut Vec::new());
    assert!(clipped.is_empty());
}

#[test]
fn general_chain_is_opt_in_and_chain_disabled_wins() {
    let items = vec![
        chain_phrase("a", "alpha", 100_000, 500_000, "motion_a"),
        chain_phrase("b", "beta", 700_000, 500_000, "motion_b"),
    ];
    let ends = chain_ends(10_000_000);
    let plain = super::coalesce_chained_overlays(items.clone(), &chain_request(&[]), &ends);
    assert_eq!(2, plain.len());
    assert!(plain.iter().all(|item| item.kind == "text_phrase"));

    let disabled = super::coalesce_chained_overlays(
        items,
        &chain_request(&[("chain_enabled", 1), ("chain_disabled", 1)]),
        &ends,
    );
    assert_eq!(2, disabled.len());
    assert!(disabled.iter().all(|item| item.kind == "text_phrase"));
}

#[test]
fn general_chain_fuses_nearby_phrases_with_sequential_segments() {
    let mut first = chain_phrase("a", "alpha", 100_000, 500_000, "motion_a");
    first.group_id = "group-a".to_string();
    first.subgroup_id = "child-a".to_string();
    first.motion_params = Some(serde_json::json!({"enter_frames": 17, "vendor": "payload-owned"}));
    first.params = Some(serde_json::json!({"font_family": "Inter", "font_size_px": 72}));
    first.style = Some(serde_json::json!({"font_family": "Inter"}));
    let second = chain_phrase("b", "beta", 700_000, 500_000, "motion_b");
    let fused = super::coalesce_chained_overlays(
        vec![first, second],
        &chain_request(&[("chain_gap_ms", 600)]),
        &chain_ends(10_000_000),
    );
    assert_eq!(1, fused.len());
    let chain = &fused[0];
    assert_eq!("phrase_chain", chain.kind);
    assert_eq!("PHRASE_CHAIN", chain.template_id);
    assert!(chain.preset_id.is_empty());
    assert!(chain.motion_id.is_empty());
    assert_eq!((100_000, 1_500_000), chain.window_us());
    let params = chain.params.as_ref().expect("chain params");
    assert_eq!(2, params["chain_count"].as_i64().unwrap());
    assert_eq!("fly_under_fade", params["chain_camera"].as_str().unwrap());
    assert_eq!(400_000, params["chain_gap_us"].as_i64().unwrap());
    assert!(params.get("font_family").is_none());
    let segments = params["chain_segments"].as_array().expect("segments");
    assert_eq!(2, segments.len());
    assert_eq!(100_000, segments[0]["start_us"].as_i64().unwrap());
    assert_eq!(1_000_000, segments[1]["start_us"].as_i64().unwrap());
    assert_eq!("motion_a", segments[0]["motion_id"].as_str().unwrap());
    assert_eq!("motion_b", segments[1]["motion_id"].as_str().unwrap());
    assert_eq!("group-a", segments[0]["group_id"].as_str().unwrap());
    assert_eq!(
        17,
        segments[0]["motion_params"]["enter_frames"]
            .as_i64()
            .unwrap()
    );
    assert_eq!(
        "Inter",
        segments[0]["params"]["font_family"].as_str().unwrap()
    );
    assert_eq!(
        "Inter",
        segments[0]["style"]["font_family"].as_str().unwrap()
    );
}

#[test]
fn cumulative_mixed_chain_keeps_spoken_times_and_cross_group_identity() {
    let mut image = chain_image("totti", 110_000_000, 3_000_000, "image_focus_reveal");
    image.kind = "entity_image".to_string();
    image.template_id = "image_popup".to_string();
    image.entity_id = "person:francesco-totti".to_string();
    image.group_id = "image-group".to_string();
    image.subgroup_id = "photo".to_string();
    let mut date = chain_phrase("date", "1992", 113_000_000, 3_000_000, "date_slide_in");
    date.kind = "timeline_date".to_string();
    date.template_id = "TIMELINE_DATE_CARD".to_string();
    date.group_id = "date-group".to_string();
    date.subgroup_id = "year".to_string();
    let mut phrase = chain_phrase(
        "phrase",
        "Un momento decisivo",
        116_000_000,
        3_000_000,
        "motion_a",
    );
    phrase.group_id = "phrase-group".to_string();
    phrase.subgroup_id = "important".to_string();

    let fused = super::coalesce_chained_overlays(
        vec![image, date, phrase],
        &chain_request(&[
            ("chain_mode_cumulative", 1),
            ("chain_gap_ms", 4_000),
            ("chain_max_segments", 5),
        ]),
        &chain_ends(130_000_000),
    );
    assert_eq!(1, fused.len());
    let chain = &fused[0];
    assert_eq!("mixed_chain", chain.kind);
    assert_eq!((110_000_000, 119_000_000), chain.window_us());
    let params = chain.params.as_ref().expect("cumulative chain params");
    assert_eq!("cumulative", params["chain_mode"].as_str().unwrap());
    assert_eq!(
        "previous_settled_png_blurred",
        params["chain_background"].as_str().unwrap()
    );
    assert_eq!(12, params["chain_background_blur_px"].as_i64().unwrap());
    assert!(params["chain_cross_group"].as_bool().unwrap());
    assert!(params["chain_preserve_timing"].as_bool().unwrap());
    assert!(params["chain_preserve_motion"].as_bool().unwrap());
    assert_eq!(0, params["chain_gap_us"].as_i64().unwrap());
    let segments = params["chain_segments"].as_array().expect("segments");
    assert_eq!(3, segments.len());
    assert_eq!(
        (110_000_000, 3_000_000),
        (
            segments[0]["start_us"].as_i64().unwrap(),
            segments[0]["duration_us"].as_i64().unwrap(),
        )
    );
    assert_eq!(
        (113_000_000, 3_000_000),
        (
            segments[1]["start_us"].as_i64().unwrap(),
            segments[1]["duration_us"].as_i64().unwrap(),
        )
    );
    assert_eq!(
        (116_000_000, 3_000_000),
        (
            segments[2]["start_us"].as_i64().unwrap(),
            segments[2]["duration_us"].as_i64().unwrap(),
        )
    );
    assert_eq!("image-group", segments[0]["group_id"].as_str().unwrap());
    assert_eq!("date-group", segments[1]["group_id"].as_str().unwrap());
    assert_eq!("phrase-group", segments[2]["group_id"].as_str().unwrap());
}

#[test]
fn cumulative_chain_keeps_a_plain_photo_and_a_date_in_one_sequence() {
    let image = chain_image("plain", 100_000_000, 3_000_000, "image_focus_reveal");
    let mut date = chain_phrase("date", "1992", 104_000_000, 3_000_000, "date_slide_in");
    date.kind = "timeline_date".to_string();
    date.template_id = "TIMELINE_DATE_CARD".to_string();
    let phrase = chain_phrase(
        "phrase",
        "Un momento decisivo",
        108_000_000,
        3_000_000,
        "motion_a",
    );
    let items = vec![image, date, phrase];
    let ends = chain_ends(120_000_000);

    let fused = super::coalesce_chained_overlays(
        items.clone(),
        &chain_request(&[
            ("chain_mode_cumulative", 1),
            ("chain_gap_ms", 5_000),
            ("chain_max_segments", 5),
        ]),
        &ends,
    );
    assert_eq!(1, fused.len());
    assert_eq!("mixed_chain", fused[0].kind);
    assert_eq!((100_000_000, 111_000_000), fused[0].window_us());
    let segments = fused[0].params.as_ref().expect("params")["chain_segments"]
        .as_array()
        .expect("segments")
        .clone();
    assert_eq!(3, segments.len());
    assert_eq!("image", segments[0]["kind"].as_str().unwrap());
    assert_eq!("timeline_date", segments[1]["kind"].as_str().unwrap());
    assert_eq!("text_phrase", segments[2]["kind"].as_str().unwrap());

    let default = super::coalesce_chained_overlays(
        items,
        &chain_request(&[("chain_gap_ms", 5_000), ("chain_max_segments", 5)]),
        &ends,
    );
    // Without the explicit knob, an image followed by a different overlay
    // family still fuses: the photo introduces the date, so the run keeps each
    // authored window and composes the date over the settled photo.
    assert_eq!(1, default.len());
    assert_eq!("mixed_chain", default[0].kind);
    assert_eq!((100_000_000, 111_000_000), default[0].window_us());
    let automatic = default[0].params.as_ref().expect("params");
    assert_eq!("cumulative", automatic["chain_mode"].as_str().unwrap());
    assert_eq!(
        "previous_settled_png_blurred",
        automatic["chain_background"].as_str().unwrap()
    );
    let automatic_segments = automatic["chain_segments"].as_array().expect("segments");
    assert_eq!(3, automatic_segments.len());
    assert_eq!(
        100_000_000,
        automatic_segments[0]["start_us"].as_i64().unwrap()
    );
    assert_eq!(
        104_000_000,
        automatic_segments[1]["start_us"].as_i64().unwrap()
    );
    assert_eq!(
        108_000_000,
        automatic_segments[2]["start_us"].as_i64().unwrap()
    );
}

#[test]
fn general_chain_composes_an_image_with_the_text_that_follows_it() {
    let items = vec![
        chain_image("img", 100_000, 500_000, "image_focus_reveal"),
        chain_phrase("a", "alpha", 700_000, 500_000, "motion_a"),
        chain_phrase("b", "beta", 1_300_000, 500_000, "motion_b"),
    ];
    let fused = super::coalesce_chained_overlays(
        items,
        &chain_request(&[("chain_enabled", 1)]),
        &chain_ends(10_000_000),
    );
    assert_eq!(1, fused.len());
    assert_eq!("mixed_chain", fused[0].kind);
    let params = fused[0].params.as_ref().expect("params");
    assert_eq!("cumulative", params["chain_mode"].as_str().unwrap());
    assert_eq!(
        "previous_settled_png_blurred",
        params["chain_background"].as_str().unwrap()
    );
    let segments = params["chain_segments"].as_array().expect("segments");
    assert_eq!(3, segments.len());
    assert_eq!("image", segments[0]["kind"].as_str().unwrap());
    assert_eq!("alpha", segments[1]["text"].as_str().unwrap());
    assert_eq!("beta", segments[2]["text"].as_str().unwrap());
    assert_eq!(100_000, segments[0]["start_us"].as_i64().unwrap());
    assert_eq!(700_000, segments[1]["start_us"].as_i64().unwrap());
    assert_eq!(1_300_000, segments[2]["start_us"].as_i64().unwrap());
}

#[test]
fn automatic_settled_backdrop_trims_the_previous_segment_at_the_next_start() {
    let image = chain_image("img", 100_000_000, 3_000_000, "image_focus_reveal");
    let mut date = chain_phrase("date", "1992", 102_000_000, 3_000_000, "date_slide_in");
    date.kind = "timeline_date".to_string();
    date.template_id = "TIMELINE_DATE_CARD".to_string();

    let fused = super::coalesce_chained_overlays(
        vec![image, date],
        &chain_request(&[("chain_enabled", 1)]),
        &chain_ends(120_000_000),
    );
    assert_eq!(1, fused.len());
    let params = fused[0].params.as_ref().expect("params");
    assert_eq!(
        "cumulative",
        params["chain_mode"].as_str().unwrap(),
        "overlapping authored windows still compose over the settled prefix"
    );
    let segments = params["chain_segments"].as_array().expect("segments");
    assert_eq!(2, segments.len());
    assert_eq!(100_000_000, segments[0]["start_us"].as_i64().unwrap());
    assert_eq!(
        2_000_000,
        segments[0]["duration_us"].as_i64().unwrap(),
        "the image tail past the date's start is never rendered"
    );
    assert_eq!(102_000_000, segments[1]["start_us"].as_i64().unwrap());
    assert_eq!(105_000_000, fused[0].window_us().1);
}

#[test]
fn automatic_settled_backdrop_waits_for_the_previous_entrance() {
    let image = chain_image("img", 100_000_000, 3_000_000, "image_focus_reveal");
    let phrase = chain_phrase("phrase", "alpha", 100_300_000, 1_000_000, "motion_a");

    let fused = super::coalesce_chained_overlays(
        vec![image, phrase],
        &chain_request(&[("chain_enabled", 1)]),
        &chain_ends(120_000_000),
    );
    assert_eq!(
        2,
        fused.len(),
        "a photo that is still entering keeps its own window"
    );
    assert!(
        fused.iter().all(|item| item
            .params
            .as_ref()
            .is_none_or(|params| params.get("chain_mode").is_none())),
        "no settled prefix exists when the next overlay enters immediately"
    );
    assert_eq!((100_000_000, 103_000_000), fused[0].window_us());
    assert_eq!((100_300_000, 101_300_000), fused[1].window_us());
}

#[test]
fn general_chain_keeps_one_entitys_card_and_portrait_sequential() {
    let portrait = super::AssetRefV2 {
        asset_id: "portrait-ada".to_string(),
        url: "https://example.test/ada.jpg".to_string(),
        sha256: "a".repeat(64),
        media_type: "image/jpeg".to_string(),
    };
    let mut image = chain_image("ada", 0, 2_000_000, "image_focus_reveal");
    image.kind = "entity_image".to_string();
    image.template_id = "image_popup".to_string();
    image.entity_id = "ent_ada".to_string();
    image.entity_caption = "Ada".to_string();
    image.caption_layout = "below".to_string();
    image.asset_refs = vec![portrait];
    let mut card = chain_phrase("ada-card", "", 2_400_000, 2_000_000, "card_motion");
    card.kind = "entity_card".to_string();
    card.template_id = "person_default".to_string();
    card.entity_id = "ent_ada".to_string();
    card.entity_caption = "Ada".to_string();

    let fused = super::coalesce_chained_overlays(
        vec![image, card],
        &chain_request(&[("chain_enabled", 1)]),
        &chain_ends(10_000_000),
    );
    assert_eq!(1, fused.len());
    let params = fused[0].params.as_ref().expect("params");
    assert!(
        params.get("chain_mode").is_none(),
        "one entity's card and portrait are the same overlay, not a transition"
    );
    assert_eq!(400_000, params["chain_gap_us"].as_i64().unwrap());
}

#[test]
fn cumulative_mode_keeps_a_date_card_out_of_entity_attachments() {
    let mut request = chain_request(&[
        ("chain_mode_cumulative", 1),
        ("chain_gap_ms", 4_000),
        ("chain_max_segments", 5),
    ]);
    request.scenes[0].text = "Francesco Totti nel 1992.".to_string();
    let mut image = chain_entity_image("totti", "Francesco Totti", 110_000_000, 3_000_000);
    image.group_id = "image-group".to_string();
    let mut date = overlay_item(
        "date-1992",
        "number",
        "TIMELINE_DATE_CARD",
        113_000_000,
        3_000_000,
    );
    date.kind = "timeline_date".to_string();
    date.text = "1992".to_string();
    date.group_id = "date-group".to_string();
    let mut phrase = chain_phrase(
        "phrase",
        "Ha avuto una relazione con Ilary Blasi",
        116_000_000,
        3_000_000,
        "motion_a",
    );
    phrase.group_id = "phrase-group".to_string();

    let mut items = vec![image, date, phrase];
    let attached = attach_dates_to_entities(&mut items, &request, &mut Vec::new());
    assert_eq!(
        0, attached,
        "cumulative segments keep their own date motion"
    );
    assert!(items
        .iter()
        .any(|item| item.template_id == "TIMELINE_DATE_CARD"));

    let fused = super::coalesce_chained_overlays(items, &request, &chain_ends(130_000_000));
    assert_eq!(1, fused.len());
    assert_eq!("mixed_chain", fused[0].kind);
    let segments = fused[0].params.as_ref().unwrap()["chain_segments"]
        .as_array()
        .unwrap();
    assert_eq!(3, segments.len());
    assert_eq!("1992", segments[1]["text"].as_str().unwrap());
    assert_eq!(113_000_000, segments[1]["start_us"].as_i64().unwrap());
    assert_eq!("date-group", segments[1]["group_id"].as_str().unwrap());
    assert_eq!(116_000_000, segments[2]["start_us"].as_i64().unwrap());
}

#[test]
fn cumulative_chain_stops_before_the_scene_end_and_leaves_the_tail_alive() {
    let image = chain_image("a", 100_000_000, 4_000_000, "image_focus_reveal");
    let mut date = chain_phrase("date", "1992", 106_000_000, 4_000_000, "date_slide_in");
    date.kind = "timeline_date".to_string();
    date.template_id = "TIMELINE_DATE_CARD".to_string();
    let phrase = chain_phrase("tail", "Un momento", 112_000_000, 3_000_000, "motion_a");

    let fused = super::coalesce_chained_overlays(
        vec![image, date, phrase],
        &chain_request(&[("chain_mode_cumulative", 1), ("chain_gap_ms", 5_000)]),
        &chain_ends(110_000_000),
    );
    assert_eq!(2, fused.len());
    let chain = fused
        .iter()
        .find(|item| item.kind == "mixed_chain")
        .expect("fitted cumulative chain");
    assert_eq!((100_000_000, 110_000_000), chain.window_us());
    let tail = fused
        .iter()
        .find(|item| item.id == "tail")
        .expect("tail after the scene end stays standalone");
    assert_eq!((112_000_000, 115_000_000), tail.window_us());
}

#[test]
fn cumulative_chain_still_requires_a_declared_motion() {
    let items = vec![
        chain_phrase("a", "alpha", 0, 2_000_000, "undeclared_motion"),
        chain_phrase("b", "beta", 3_000_000, 2_000_000, "undeclared_motion"),
    ];
    let fused = super::coalesce_chained_overlays(
        items,
        &chain_request(&[("chain_mode_cumulative", 1), ("chain_gap_ms", 5_000)]),
        &chain_ends(20_000_000),
    );
    assert_eq!(2, fused.len());
    assert!(fused.iter().all(|item| item.kind == "text_phrase"));
}

#[test]
fn cumulative_admits_a_declared_motion_without_shared_canvas() {
    let motions = serde_json::json!([
        {
            "motion_id": "authored_only",
            "target": "phrase",
            "supports_chain": false,
            "supports_shared_canvas": false
        },
        {
            "motion_id": "motion_b",
            "target": "phrase",
            "supports_chain": true,
            "supports_shared_canvas": true
        }
    ]);
    let items = vec![
        chain_phrase("a", "alpha", 0, 2_000_000, "authored_only"),
        chain_phrase("b", "beta", 3_000_000, 2_000_000, "motion_b"),
    ];
    let cumulative = super::coalesce_chained_overlays(
        items.clone(),
        &chain_request_with_capabilities(
            &[("chain_mode_cumulative", 1), ("chain_gap_ms", 5_000)],
            motions,
        ),
        &chain_ends(20_000_000),
    );
    assert_eq!(1, cumulative.len());
    assert_eq!("phrase_chain", cumulative[0].kind);

    let default = super::coalesce_chained_overlays(
        items,
        &chain_request(&[("chain_gap_ms", 5_000)]),
        &chain_ends(20_000_000),
    );
    assert_eq!(2, default.len());
    assert!(default.iter().all(|item| item.kind == "text_phrase"));
}

#[test]
fn cumulative_image_chain_does_not_replace_segment_motions_with_camera_pan() {
    let items = vec![
        chain_image("a", 0, 3_000_000, "image_focus_reveal"),
        chain_image("b", 3_000_000, 3_000_000, "image_slide_left"),
    ];
    let fused = super::coalesce_chained_overlays(
        items,
        &chain_request(&[
            ("chain_mode_cumulative", 1),
            ("chain_gap_ms", 4_000),
            ("chain_camera", 1),
        ]),
        &chain_ends(10_000_000),
    );
    assert_eq!(1, fused.len());
    assert_eq!("image_chain", fused[0].kind);
    let params = fused[0].params.as_ref().expect("chain params");
    assert_eq!("cumulative", params["chain_mode"].as_str().unwrap());
    assert_eq!("fly_under_fade", params["chain_camera"].as_str().unwrap());
    let segments = params["chain_segments"].as_array().unwrap();
    assert_eq!(
        "image_focus_reveal",
        segments[0]["motion_id"].as_str().unwrap()
    );
    assert_eq!(
        "image_slide_left",
        segments[1]["motion_id"].as_str().unwrap()
    );
}

#[test]
fn general_chain_handoff_can_be_removed() {
    let items = vec![
        chain_phrase("a", "alpha", 100_000, 500_000, "motion_a"),
        chain_phrase("b", "beta", 700_000, 500_000, "motion_b"),
    ];
    let fused = super::coalesce_chained_overlays(
        items,
        &chain_request(&[("chain_enabled", 1), ("chain_handoff_ms", 0)]),
        &chain_ends(10_000_000),
    );
    let chain = &fused[0];
    let params = chain.params.as_ref().expect("chain params");
    assert_eq!(0, params["chain_gap_us"].as_i64().unwrap());
    let segments = params["chain_segments"].as_array().expect("segments");
    assert_eq!(100_000, segments[0]["start_us"].as_i64().unwrap());
    assert_eq!(600_000, segments[1]["start_us"].as_i64().unwrap());
    assert_eq!((100_000, 1_100_000), chain.window_us());
}

#[test]
fn general_chain_handoff_is_configurable() {
    let items = vec![
        chain_phrase("a", "alpha", 100_000, 500_000, "motion_a"),
        chain_phrase("b", "beta", 700_000, 500_000, "motion_b"),
    ];
    let fused = super::coalesce_chained_overlays(
        items,
        &chain_request(&[("chain_enabled", 1), ("chain_handoff_ms", 1_500)]),
        &chain_ends(10_000_000),
    );
    let chain = &fused[0];
    let params = chain.params.as_ref().expect("chain params");
    assert_eq!(1_500_000, params["chain_gap_us"].as_i64().unwrap());
    let segments = params["chain_segments"].as_array().expect("segments");
    assert_eq!(2_100_000, segments[1]["start_us"].as_i64().unwrap());
    assert_eq!((100_000, 2_600_000), chain.window_us());
}

#[test]
fn general_chain_fuses_captioned_entity_images_into_a_sequence() {
    let mut first = chain_image("ada", 100_000, 3_000_000, "image_focus_reveal");
    first.kind = "entity_image".to_string();
    first.template_id = "image_popup".to_string();
    first.entity_id = "ent_ada".to_string();
    first.entity_caption = "Ada Lovelace".to_string();
    first.caption_layout = "below".to_string();
    first.entity_style_id = "premium_below_random_v1".to_string();
    first.params = Some(serde_json::json!({
        "position_x": 0.0, "position_y": 0.0, "width": 820.0, "height": 820.0
    }));
    let mut second = chain_image("grace", 3_400_000, 3_000_000, "image_fade_reveal");
    second.kind = "entity_image".to_string();
    second.template_id = "image_popup".to_string();
    second.entity_id = "ent_grace".to_string();
    second.entity_caption = "Grace Hopper".to_string();
    second.caption_layout = "below".to_string();
    second.entity_style_id = "premium_below_random_v1".to_string();
    second.params = Some(serde_json::json!({
        "position_x": 0.0, "position_y": 0.0, "width": 820.0, "height": 820.0
    }));
    let plain = chain_image("photo", 8_000_000, 2_000_000, "image_scale_reveal");

    let fused = super::coalesce_chained_overlays(
        vec![first, second, plain],
        &chain_request(&[("chain_enabled", 1)]),
        &chain_ends(20_000_000),
    );
    assert_eq!(
        2,
        fused.len(),
        "cards fuse, the plain photo stays standalone"
    );
    let chain = fused
        .iter()
        .find(|item| item.kind == "image_chain")
        .expect("captioned entity cards must form an image_chain");
    let segments = chain.params.as_ref().unwrap()["chain_segments"]
        .as_array()
        .unwrap();
    assert_eq!(2, segments.len());
    assert_eq!(
        "Ada Lovelace",
        segments[0]["entity_caption"].as_str().unwrap()
    );
    assert_eq!(
        "Grace Hopper",
        segments[1]["entity_caption"].as_str().unwrap()
    );
    for segment in segments {
        assert_eq!("below", segment["caption_layout"].as_str().unwrap());
        assert_eq!(
            "premium_below_random_v1",
            segment["entity_style_id"].as_str().unwrap()
        );
        assert_eq!(
            0.0,
            segment["params"]["position_x"].as_f64().unwrap(),
            "a chained card must keep its centered viewport"
        );
    }
    assert!(fused.iter().any(|item| item.kind == "image"));
}

#[test]
fn captioned_entity_image_overlapping_a_generic_chain_stays_independent() {
    let mut portrait = chain_entity_image("ada", "Ada Lovelace", 6_000_000, 2_500_000);
    portrait
        .asset_refs
        .push(crate::editorial_plan_v2::AssetRefV2 {
            asset_id: "ada-portrait".to_string(),
            url: String::new(),
            sha256: "a".repeat(64),
            media_type: "image/jpeg".to_string(),
        });
    let location = chain_item("location", 0, 2_500_000, &[(0, 2_500_000)]);
    let photo = chain_image("photo", 5_000_000, 5_000_000, "image_scale_reveal");
    let planned = super::coalesce_chained_overlays(
        vec![location, photo, portrait],
        &chain_request(&[("chain_enabled", 1)]),
        &chain_ends(20_000_000),
    );
    assert!(
        planned
            .iter()
            .any(|item| item.id == "ada" && item.kind == "entity_image"),
        "the verified portrait must stay independently placeable"
    );
}

#[test]
fn general_chain_fuses_pending_entity_cards_with_verified_entity_images() {
    let verified = chain_entity_image("ada", "Ada Lovelace", 0, 2_000_000);
    let mut pending = chain_entity_image("grace", "Grace Hopper", 2_400_000, 2_000_000);
    pending.kind = "entity_card".to_string();
    pending.template_id = "person_default".to_string();
    pending.asset_refs.clear();
    let second_verified = chain_entity_image("alan", "Alan Turing", 4_800_000, 2_000_000);
    let fused = super::coalesce_chained_overlays(
        vec![verified, pending, second_verified],
        &chain_request(&[("chain_enabled", 1)]),
        &chain_ends(20_000_000),
    );
    assert_eq!(1, fused.len(), "identity cards and images form one run");
    let segments = fused[0].params.as_ref().unwrap()["chain_segments"]
        .as_array()
        .unwrap();
    assert_eq!(3, segments.len());
    assert_eq!(
        vec!["entity_image", "entity_card", "entity_image"],
        segments
            .iter()
            .map(|segment| segment["kind"].as_str().unwrap())
            .collect::<Vec<_>>()
    );
    assert_eq!(
        "mixed_chain", fused[0].kind,
        "Go promotes the pending card and re-labells the container as an image_chain"
    );
}

#[test]
fn general_chain_keeps_plain_image_runs_standalone() {
    let items = (0..4)
        .map(|index| {
            chain_image(
                &format!("img-{index}"),
                index * 5_000_000,
                5_000_000,
                "image_motion",
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(4, items.len());
    assert!(items.iter().all(|item| item.scene_id == "scene-1"));
    assert_eq!(
        21_200_000,
        super::projected_chain_end_us(&items, super::CHAIN_HANDOFF_US)
    );
    let room = super::coalesce_chained_overlays(
        items,
        &chain_request(&[("chain_enabled", 1)]),
        &chain_ends(40_000_000),
    );
    // Plain photos are never fused, even when a chain would fit: the
    // renderer draws a chain's generic image segments as a simultaneous
    // deck instead of a sequence. Only captioned entity cards chain.
    assert_eq!(4, room.len());
    assert!(room.iter().all(|item| item.kind == "image"));
    assert_eq!(
        room.iter().map(|item| item.start_us).collect::<Vec<_>>(),
        vec![0, 5_000_000, 10_000_000, 15_000_000]
    );
}

#[test]
fn chain_camera_knob_selects_a_camera_pan_for_image_chains_only() {
    let image_items = vec![
        chain_entity_image("ada", "Ada Lovelace", 0, 2_000_000),
        chain_entity_image("grace", "Grace Hopper", 2_400_000, 2_000_000),
    ];
    for (value, want) in [
        (1, "image_group_camera_pan_right"),
        (2, "image_group_camera_pan_left"),
        (3, "image_group_camera_pan_down"),
        (4, "image_group_camera_pan_up"),
    ] {
        let fused = super::coalesce_chained_overlays(
            image_items.clone(),
            &chain_request(&[("chain_enabled", 1), ("chain_camera", value)]),
            &chain_ends(20_000_000),
        );
        let chain = fused
            .iter()
            .find(|item| item.kind == "image_chain")
            .expect("captioned images must chain");
        assert_eq!(
            want,
            chain.params.as_ref().unwrap()["chain_camera"]
                .as_str()
                .unwrap(),
            "chain_camera={value} must select {want}"
        );
    }

    let text_items = vec![
        chain_phrase("a", "alpha", 100_000, 500_000, "motion_a"),
        chain_phrase("b", "beta", 700_000, 500_000, "motion_b"),
    ];
    let fused_text = super::coalesce_chained_overlays(
        text_items,
        &chain_request(&[("chain_enabled", 1), ("chain_camera", 1)]),
        &chain_ends(20_000_000),
    );
    assert_eq!(
        "fly_under_fade",
        fused_text[0].params.as_ref().unwrap()["chain_camera"]
            .as_str()
            .unwrap(),
        "a text chain keeps the legacy handoff"
    );
}

#[test]
fn general_chain_trims_a_captioned_run_at_the_scene_end() {
    let items = vec![
        chain_entity_image("ada", "Ada Lovelace", 0, 5_000_000),
        chain_entity_image("grace", "Grace Hopper", 5_400_000, 5_000_000),
        chain_entity_image("alan", "Alan Turing", 10_800_000, 5_000_000),
    ];
    let fused = super::coalesce_chained_overlays(
        items,
        &chain_request(&[("chain_enabled", 1)]),
        &chain_ends(10_000_000),
    );
    let chains = fused
        .iter()
        .filter(|item| item.kind == "image_chain")
        .collect::<Vec<_>>();
    assert_eq!(
        1,
        chains.len(),
        "the run must chain instead of being dropped"
    );
    let segments = chains[0].params.as_ref().unwrap()["chain_segments"]
        .as_array()
        .unwrap();
    assert_eq!(
        2,
        segments.len(),
        "only the segments that start inside the scene are fused"
    );
    assert!(
        fused
            .iter()
            .any(|item| item.kind == "entity_image" && item.entity_caption == "Alan Turing"),
        "the card that cannot start inside the scene stays standalone"
    );
}

#[test]
fn general_chain_drops_a_tail_without_a_readable_window() {
    // grace ends at 8.8s, so alan would start at 9.2s: 800ms before the
    // scene end. That used to be fused and clamped to a sub-second flash.
    let items = vec![
        chain_entity_image("ada", "Ada Lovelace", 0, 4_000_000),
        chain_entity_image("grace", "Grace Hopper", 4_400_000, 4_400_000),
        chain_entity_image("alan", "Alan Turing", 9_200_000, 5_000_000),
    ];
    let fused = super::coalesce_chained_overlays(
        items,
        &chain_request(&[("chain_enabled", 1)]),
        &chain_ends(10_000_000),
    );
    let chain = fused
        .iter()
        .find(|item| item.kind == "image_chain")
        .expect("readable run must chain");
    let segments = chain.params.as_ref().unwrap()["chain_segments"]
        .as_array()
        .unwrap();
    assert_eq!(
        2,
        segments.len(),
        "a sub-second tail must not become a segment"
    );
    assert!(
        fused
            .iter()
            .any(|item| item.kind == "entity_image" && item.entity_caption == "Alan Turing"),
        "the unreadable tail stays standalone"
    );
}

#[test]
fn general_chain_caps_a_run_at_ten_segments() {
    let items = || {
        (0..12)
            .map(|index| chain_phrase("phrase", "text", index * 600_000, 500_000, "motion_a"))
            .collect::<Vec<_>>()
    };
    let fused = super::coalesce_chained_overlays(
        items(),
        &chain_request(&[("chain_enabled", 1)]),
        &chain_ends(60_000_000),
    );
    let chains = fused
        .iter()
        .filter(|item| item.kind == "phrase_chain")
        .collect::<Vec<_>>();
    assert_eq!(2, chains.len(), "twelve items are two chains, not one");
    let first = chains[0].params.as_ref().unwrap()["chain_segments"]
        .as_array()
        .unwrap();
    assert_eq!(super::MAX_CHAIN_SEGMENTS, first.len());

    // A configured value above the ceiling cannot raise it.
    let capped = super::coalesce_chained_overlays(
        items(),
        &chain_request(&[("chain_enabled", 1), ("chain_max_segments", 50)]),
        &chain_ends(60_000_000),
    );
    let count = capped
        .iter()
        .filter(|item| item.kind == "phrase_chain")
        .map(|item| {
            item.params.as_ref().unwrap()["chain_segments"]
                .as_array()
                .unwrap()
                .len()
        })
        .max()
        .unwrap_or(0);
    assert_eq!(super::MAX_CHAIN_SEGMENTS, count);
}

#[test]
fn general_chain_honors_max_segments_and_clamps_the_gap() {
    let items = (0..4)
        .map(|index| chain_phrase("phrase", "text", index * 600_000, 500_000, "motion_a"))
        .collect::<Vec<_>>();
    let fused = super::coalesce_chained_overlays(
        items,
        &chain_request(&[("chain_gap_ms", 1_000), ("chain_max_segments", 2)]),
        &chain_ends(10_000_000),
    );
    assert_eq!(2, fused.len());
    assert!(fused.iter().all(|item| item.kind == "phrase_chain"));

    let far = vec![
        chain_phrase("a", "first", 0, 1_000_000, "motion_a"),
        chain_phrase("b", "second", 6_000_001, 1_000_000, "motion_b"),
    ];
    assert_eq!(
        2,
        super::coalesce_chained_overlays(
            far.clone(),
            &chain_request(&[("chain_gap_ms", 10_000)]),
            &chain_ends(20_000_000),
        )
        .len(),
        "the configured gap is clamped to five seconds"
    );
    assert_eq!(
        2,
        super::coalesce_chained_overlays(
            far,
            &chain_request(&[("chain_gap_ms", i64::MAX)]),
            &chain_ends(20_000_000),
        )
        .len(),
        "an oversized gap must clamp without overflowing"
    );
}

#[test]
fn general_chain_fuses_date_cards_like_image_cards_and_metric_numbers_chain() {
    let mut date_a = chain_phrase(
        "date-0",
        "3 giugno 2007",
        1_600_000,
        3_200_000,
        "date_fade_rise",
    );
    date_a.kind = "number".to_string();
    date_a.template_id = "TIMELINE_DATE_CARD".to_string();
    let mut date_b = chain_phrase(
        "date-1",
        "14 ottobre 2010",
        4_900_000,
        3_200_000,
        "date_timeline_tick",
    );
    date_b.kind = "number".to_string();
    date_b.template_id = "TIMELINE_DATE_CARD".to_string();
    let dates = super::coalesce_chained_overlays(
        vec![date_a, date_b],
        &chain_request(&[("chain_enabled", 1)]),
        &chain_ends(20_000_000),
    );
    assert_eq!(1, dates.len(), "nearby date cards fuse into one chain");
    assert_eq!("mixed_chain", dates[0].kind);
    assert_eq!((1_600_000, 8_400_000), dates[0].window_us());
    let date_segments = dates[0].params.as_ref().expect("params")["chain_segments"]
        .as_array()
        .expect("segments");
    assert_eq!(2, date_segments.len());
    assert_eq!(
        "TIMELINE_DATE_CARD",
        date_segments[0]["template_id"].as_str().unwrap()
    );
    assert_eq!("number", date_segments[0]["kind"].as_str().unwrap());
    assert_eq!(
        "date_fade_rise",
        date_segments[0]["motion_id"].as_str().unwrap()
    );
    // The first card keeps its authored start, the second follows the 400 ms
    // handoff exactly like a captioned image run.
    assert_eq!(1_600_000, date_segments[0]["start_us"].as_i64().unwrap());
    assert_eq!(5_200_000, date_segments[1]["start_us"].as_i64().unwrap());
    assert_eq!(
        "date_timeline_tick",
        date_segments[1]["motion_id"].as_str().unwrap()
    );

    let mut metric_a = chain_phrase("metric-0", "42", 0, 2_000_000, "metric_counter_rise");
    metric_a.kind = "number".to_string();
    metric_a.template_id = "METRIC_STAT_CARD".to_string();
    let mut metric_b = chain_phrase("metric-1", "18", 2_500_000, 2_000_000, "metric_slide_left");
    metric_b.kind = "number".to_string();
    metric_b.template_id = "METRIC_STAT_CARD".to_string();
    let metrics = super::coalesce_chained_overlays(
        vec![metric_a, metric_b],
        &chain_request(&[("chain_enabled", 1)]),
        &chain_ends(20_000_000),
    );
    assert_eq!(1, metrics.len());
    assert_eq!("phrase_chain", metrics[0].kind);
}

#[test]
fn general_chain_keeps_maps_and_chart_groups_standalone() {
    let mut map_a = chain_phrase("map-a", "", 0, 3_000_000, "map_motion");
    map_a.kind = "map".to_string();
    map_a.template_id = "MAP".to_string();
    map_a.map = Some(serde_json::json!({"provider": "local"}));
    let mut map_b = chain_phrase("map-b", "", 1_000_000, 3_000_000, "map_motion");
    map_b.kind = "map".to_string();
    map_b.template_id = "MAP".to_string();
    map_b.map = Some(serde_json::json!({"provider": "local"}));
    let maps = super::coalesce_chained_overlays(
        vec![map_a, map_b],
        &chain_request(&[("chain_enabled", 1)]),
        &chain_ends(20_000_000),
    );
    assert_eq!(2, maps.len());
    assert!(maps.iter().all(|item| item.kind == "map"));

    let alpha = chain_phrase("a", "alpha", 0, 2_000_000, "motion_a");
    let mut chart = chain_phrase("chart", "42%", 2_000_000, 2_000_000, "motion_chart");
    chart.params = Some(serde_json::json!({"chart_card": true, "chart_group_id": "g1"}));
    let beta = chain_phrase("b", "beta", 4_000_000, 2_000_000, "motion_b");
    let charted = super::coalesce_chained_overlays(
        vec![alpha, chart, beta],
        &chain_request(&[("chain_enabled", 1)]),
        &chain_ends(20_000_000),
    );
    assert_eq!(3, charted.len());
    assert!(charted.iter().all(|item| item.kind == "text_phrase"));
    assert!(charted.iter().any(|item| item
        .params
        .as_ref()
        .is_some_and(|params| params["chart_card"] == true)));
}

#[test]
fn general_chain_keeps_short_phrase_recipes_standalone() {
    let items = vec![
        chain_phrase("a", "alpha", 0, 2_500_000, "short_phrase_burst"),
        chain_phrase(
            "b",
            "beta",
            2_700_000,
            2_500_000,
            "short_phrase_editorial_focus_resolve",
        ),
    ];
    let fused = super::coalesce_chained_overlays(
        items,
        &chain_request(&[("chain_enabled", 1)]),
        &chain_ends(10_000_000),
    );
    assert_eq!(2, fused.len());
    assert!(fused.iter().all(|item| item.kind == "text_phrase"));
}

#[test]
fn general_chain_treats_important_word_as_text_family() {
    let mut first = chain_phrase("a", "alpha", 0, 2_000_000, "text_word_rise");
    first.kind = "important_word".to_string();
    first.template_id = "IMPORTANT_WORD".to_string();
    let mut second = chain_phrase("b", "beta", 2_100_000, 2_000_000, "text_word_slide");
    second.kind = "important_word".to_string();
    second.template_id = "IMPORTANT_WORD".to_string();
    let fused = super::coalesce_chained_overlays(
        vec![first, second],
        &chain_request(&[("chain_enabled", 1)]),
        &chain_ends(10_000_000),
    );
    assert_eq!(1, fused.len());
    assert_eq!("phrase_chain", fused[0].kind);
}

#[test]
fn general_chain_keeps_a_text_card_textual_and_the_portrait_with_its_owner() {
    let portrait = super::AssetRefV2 {
        asset_id: "portrait-ada".to_string(),
        url: "https://example.test/ada.jpg".to_string(),
        sha256: "a".repeat(64),
        media_type: "image/jpeg".to_string(),
    };
    let mut image = chain_image("img", 8_000_000, 2_500_000, "image_focus_reveal");
    image.kind = "entity_image".to_string();
    image.template_id = "image_popup".to_string();
    image.entity_id = "ent_ada".to_string();
    image.entity_caption = "Ada".to_string();
    image.asset_refs = vec![portrait];
    let mut card = chain_phrase("card", "", 10_500_000, 2_500_000, "card_motion");
    card.kind = "entity_card".to_string();
    card.template_id = "person_default".to_string();
    card.entity_id = "ent_ada".to_string();
    card.entity_caption = "Ada".to_string();
    let phrase = chain_phrase("phrase", "la frase", 12_000_000, 2_000_000, "phrase_motion");

    let disabled = super::coalesce_chained_overlays(
        vec![image.clone(), card.clone(), phrase.clone()],
        &chain_request(&[]),
        &chain_ends(30_000_000),
    );
    assert_eq!(3, disabled.len());
    let card_out = disabled.iter().find(|item| item.id == "card").unwrap();
    assert_eq!(
        "entity_card", card_out.kind,
        "coalescing never promotes a text card"
    );
    assert!(
        card_out.asset_refs.is_empty(),
        "a portrait is bound by the card builder, not copied from a donor"
    );

    let chained = super::coalesce_chained_overlays(
        vec![image, card, phrase],
        &chain_request(&[("chain_enabled", 1)]),
        &chain_ends(30_000_000),
    );
    assert_eq!(1, chained.len(), "one run, one container");
    let mixed = chained
        .iter()
        .find(|item| item.kind == "mixed_chain")
        .expect("mixed chain");
    let segments = mixed.params.as_ref().unwrap()["chain_segments"]
        .as_array()
        .unwrap();
    assert_eq!(3, segments.len());
    assert_eq!("ent_ada", segments[0]["entity_id"].as_str().unwrap());
    assert_eq!(
        "portrait-ada",
        segments[0]["assets"][0]["asset_id"].as_str().unwrap()
    );
    assert!(
        segments[1]
            .get("assets")
            .is_none_or(|assets| assets.as_array().is_none_or(|assets| assets.is_empty())),
        "the text card stays text inside the chain: {:?}",
        segments[1]
    );
}

#[test]
fn general_chain_segments_stay_chronological_for_shuffled_input() {
    // The planner must not inherit the caller's item order: coalescing sorts
    // before fuse, and every emitted chain segment must remain chronological
    // for the Go seal and the renderer.
    let items = vec![
        chain_phrase("late", "late", 2_000_000, 500_000, "motion_late"),
        chain_phrase("early", "early", 100_000, 500_000, "motion_early"),
        chain_phrase("middle", "middle", 1_000_000, 500_000, "motion_middle"),
    ];
    let fused = super::coalesce_chained_overlays(
        items,
        &chain_request(&[("chain_enabled", 1)]),
        &chain_ends(10_000_000),
    );
    assert_eq!(1, fused.len());
    let segments = fused[0].params.as_ref().expect("params")["chain_segments"]
        .as_array()
        .expect("segments");
    let starts = segments
        .iter()
        .map(|segment| segment["start_us"].as_i64().expect("start_us"))
        .collect::<Vec<_>>();
    assert_eq!(starts, vec![100_000, 1_000_000, 1_900_000]);
    assert!(starts.windows(2).all(|pair| pair[0] <= pair[1]));
}

#[test]
fn chain_text_split_and_scene_clamp_stay_chronological() {
    let long = "parola ".repeat(120); // 840 runes: forces the 180-rune split
    let mut item = PlanItemV2 {
        id: "chronological-chain".to_string(),
        scene_id: "scene-1".to_string(),
        kind: "mixed_chain".to_string(),
        start_us: 0,
        duration_us: 12_000_000,
        params: Some(serde_json::json!({
            "chain_segments": [
                {
                    "kind": "text_phrase",
                    "text": long,
                    "start_us": 0,
                    "duration_us": 8_000_000
                },
                {
                    "kind": "entity_image",
                    "start_us": 8_000_000,
                    "duration_us": 4_000_000
                }
            ]
        })),
        ..Default::default()
    };
    super::split_long_chain_text(&mut item);
    let mut request = request();
    request.scenes[0].duration_us = 12_000_000;
    request.scenes[0].duration_ms = 12_000;
    let clipped = clip_items_to_scene_bounds(vec![item], &request, &mut Vec::new());
    assert_eq!(1, clipped.len());
    let segments = clipped[0].params.as_ref().expect("params")["chain_segments"]
        .as_array()
        .expect("segments");
    let starts = segments
        .iter()
        .map(|segment| segment["start_us"].as_i64().expect("start_us"))
        .collect::<Vec<_>>();
    assert!(
        starts.windows(2).all(|pair| pair[0] <= pair[1]),
        "chain segments must stay chronological: {starts:?}"
    );
    assert!(
        segments.iter().all(|segment| segment["duration_us"]
            .as_i64()
            .is_some_and(|duration| duration > 0)),
        "every kept segment needs a readable window"
    );
    let total: i64 = segments
        .iter()
        .map(|segment| segment["duration_us"].as_i64().expect("duration_us"))
        .sum();
    assert_eq!(
        12_000_000, total,
        "split and clamp must conserve the window"
    );
}

/// Builds the request with the declared capability catalog the producer now
/// ships in every call (ED-08).
fn chain_request_with_capabilities(
    counts: &[(&str, i64)],
    motions: serde_json::Value,
) -> EditorialPlanV2Request {
    let mut request = chain_request(counts);
    request.motion_capabilities = Some(
        crate::editorial_composition::Catalog::from_value(&serde_json::json!({
            "schema_version": "motion_capabilities.v1",
            "motions": motions,
        }))
        .expect("declared capabilities"),
    );
    request
}

#[test]
fn declared_capability_admits_a_short_phrase_into_a_chain() {
    let capabilities = serde_json::json!([
        {
            "motion_id": "short_phrase_editorial_focus_resolve",
            "target": "phrase",
            "supports_chain": true,
            "supports_shared_canvas": true
        }
    ]);
    let items = vec![
        chain_phrase(
            "a",
            "alpha",
            0,
            2_500_000,
            "short_phrase_editorial_focus_resolve",
        ),
        chain_phrase(
            "b",
            "beta",
            2_700_000,
            2_500_000,
            "short_phrase_editorial_focus_resolve",
        ),
    ];
    let fused = super::coalesce_chained_overlays(
        items,
        &chain_request_with_capabilities(&[("chain_enabled", 1)], capabilities),
        &chain_ends(10_000_000),
    );
    assert_eq!(1, fused.len());
    assert_eq!("phrase_chain", fused[0].kind);
}

#[test]
fn adjacent_short_burst_phrases_fuse_into_one_linked_overlay() {
    // The production catalog declares `short_phrase_burst` chain capable: two
    // adjacent short important phrases must lower as one overlay with two
    // animations, not as two separate cards.
    let capabilities = serde_json::json!([
        {
            "motion_id": "short_phrase_burst",
            "target": "phrase",
            "supports_chain": true,
            "supports_shared_canvas": true
        }
    ]);
    let items = vec![
        chain_phrase("a", "Un solo uomo", 0, 2_500_000, "short_phrase_burst"),
        chain_phrase(
            "b",
            "Cambio di potere",
            2_700_000,
            2_500_000,
            "short_phrase_burst",
        ),
    ];
    let fused = super::coalesce_chained_overlays(
        items,
        &chain_request_with_capabilities(&[("chain_enabled", 1)], capabilities),
        &chain_ends(10_000_000),
    );
    assert_eq!(
        1,
        fused.len(),
        "adjacent short phrases must share one overlay"
    );
    assert_eq!("phrase_chain", fused[0].kind);
    let segments = fused[0].params.as_ref().expect("params")["chain_segments"]
        .as_array()
        .expect("segments");
    assert_eq!(2, segments.len());
    for segment in segments {
        assert_eq!("short_phrase_burst", segment["motion_id"].as_str().unwrap());
    }
}

#[test]
fn declared_capability_refuses_a_motion_without_the_short_phrase_prefix() {
    let capabilities = serde_json::json!([
        {
            "motion_id": "phrase_motion",
            "target": "phrase",
            "supports_chain": false,
            "supports_shared_canvas": false
        }
    ]);
    let items = vec![
        chain_phrase("a", "alpha", 0, 2_500_000, "phrase_motion"),
        chain_phrase("b", "beta", 2_700_000, 2_500_000, "phrase_motion"),
    ];
    let fused = super::coalesce_chained_overlays(
        items,
        &chain_request_with_capabilities(&[("chain_enabled", 1)], capabilities),
        &chain_ends(10_000_000),
    );
    assert_eq!(2, fused.len());
    assert!(fused.iter().all(|item| item.kind == "text_phrase"));
}

#[test]
fn undeclared_phrase_stays_standalone_under_a_fail_closed_catalog() {
    // The catalog declares one motion and stays silent about `short_phrase_burst`:
    // fail-closed means the undeclared id stays standalone. The verdict no
    // longer depends on the id's prefix.
    let capabilities = serde_json::json!([
        {
            "motion_id": "short_phrase_editorial_focus_resolve",
            "target": "phrase",
            "supports_chain": true,
            "supports_shared_canvas": true
        }
    ]);
    let items = vec![
        chain_phrase("a", "alpha", 0, 2_500_000, "short_phrase_burst"),
        chain_phrase("b", "beta", 2_700_000, 2_500_000, "short_phrase_burst"),
    ];
    let fused = super::coalesce_chained_overlays(
        items,
        &chain_request_with_capabilities(&[("chain_enabled", 1)], capabilities),
        &chain_ends(10_000_000),
    );
    assert_eq!(2, fused.len());
}

#[test]
fn catalog_absent_keeps_text_standalone() {
    // An older producer that sends no catalog cannot opt a text motion into a
    // chain by accident: absence is a refusal, not a prefix fallback.
    let mut request = chain_request(&[("chain_enabled", 1)]);
    request.motion_capabilities = None;
    let items = vec![
        chain_phrase("a", "alpha", 0, 2_500_000, "motion_a"),
        chain_phrase("b", "beta", 2_700_000, 2_500_000, "motion_b"),
    ];
    let fused = super::coalesce_chained_overlays(items, &request, &chain_ends(10_000_000));
    assert_eq!(2, fused.len());
    assert!(fused.iter().all(|item| item.kind == "text_phrase"));
}

#[test]
fn the_declared_catalog_survives_the_request_wire() {
    let capabilities = serde_json::json!([
        {
            "motion_id": "short_phrase_editorial_focus_resolve",
            "target": "phrase",
            "supports_chain": true,
            "supports_shared_canvas": true
        },
        {
            "motion_id": "short_phrase_burst",
            "target": "phrase",
            "supports_chain": false,
            "supports_shared_canvas": false
        }
    ]);
    let request = chain_request_with_capabilities(&[("chain_enabled", 1)], capabilities);
    let encoded = serde_json::to_value(&request).expect("encode request");
    assert!(encoded["motion_capabilities"]["motions"].is_array());
    let decoded: EditorialPlanV2Request = serde_json::from_value(encoded).expect("decode request");
    let catalog = decoded
        .motion_capabilities
        .expect("catalog survives the wire");
    assert_eq!(2, catalog.len());
    assert!(catalog.chain_capable("short_phrase_editorial_focus_resolve"));
    assert!(!catalog.chain_capable("short_phrase_burst"));
}

/// ED-12/ED-14: once the date hangs from the entity card it must survive the
/// chain as one attachment, never as a second standalone card. Both cards fuse
/// into one `image_chain`, so the assertion also proves the segment carries the
/// attachment through `fuse_chain` and that a duplicate date candidate is
/// folded into the same value instead of rendering twice.
#[test]
fn a_date_attached_to_a_chained_entity_card_is_never_replayed_standalone() {
    let mut request = chain_request(&[("chain_enabled", 1)]);
    request.scenes[0].text = "Tim Cook nasce nel 1955.".to_string();
    request.scenes[0].annotations = Some(
        serde_json::from_value(serde_json::json!({
            "numbers": [
                {"text": "1955", "type": "DATE", "start_us": 0, "duration_us": 500000}
            ]
        }))
        .expect("annotations"),
    );
    let mut first = chain_entity_image("tim", "Tim Cook", 0, 2_000_000);
    first.entity_id = "person-tim".to_string();
    let second = chain_entity_image("grace", "Grace Hopper", 2_400_000, 2_000_000);
    let mut date = overlay_item("date-1955", "number", "TIMELINE_DATE_CARD", 0, 2_000_000);
    date.text = "1955".to_string();
    let mut duplicate = date.clone();
    duplicate.id = "date-1955-copy".to_string();

    let mut items = vec![date, duplicate, first, second];
    let attached = attach_dates_to_entities(&mut items, &request, &mut Vec::new());
    assert_eq!(2, attached, "both date cards fold into one attachment");

    let fused = super::coalesce_chained_overlays(items, &request, &chain_ends(20_000_000));
    assert_eq!(1, fused.len(), "the two cards fuse, the date adds no item");
    assert_eq!("image_chain", fused[0].kind);
    let segments = fused[0].params.as_ref().unwrap()["chain_segments"]
        .as_array()
        .unwrap();
    assert_eq!(2, segments.len());
    let attachments = segments[0]["params"]["attachments"]
        .as_array()
        .expect("the segment keeps its date attachment");
    assert_eq!(
        1,
        attachments.len(),
        "one value, one attachment: {attachments:?}"
    );
    assert_eq!("date", attachments[0]["role"].as_str().unwrap());
    assert_eq!("1955", attachments[0]["value"].as_str().unwrap());
    assert!(
        !fused
            .iter()
            .any(|item| item.template_id == "TIMELINE_DATE_CARD"),
        "the chain must not replay the attached date as a standalone card: {fused:?}"
    );
}

#[test]
fn exact_date_directive_keeps_its_visible_card_instead_of_attaching_to_entity() {
    let mut request = chain_request(&[]);
    request.scenes[0].text = "Maria De Filippi incontra Maurizio Costanzo nel 1989.".to_string();
    request.canvas.animation_directives = vec![serde_json::json!({
        "mode": "exact",
        "target": "date",
        "scene_ref": "scene-1",
        "content": "1989",
        "motion_id": "date_typewriter_timeline_feed",
        "chain_sequence_id": "timeline",
        "sequence_index": 0
    })];
    let mut date = overlay_item(
        "date-1989",
        "number",
        "TIMELINE_DATE_CARD",
        1_000_000,
        5_000_000,
    );
    date.text = "1989".to_string();
    let image = chain_entity_image("maria", "Maria De Filippi", 0, 4_000_000);
    let mut items = vec![image, date];

    let attached = attach_dates_to_entities(&mut items, &request, &mut Vec::new());
    assert_eq!(0, attached, "the exact date is a required visible leaf");
    assert!(items.iter().any(|item| item.id == "date-1989"));
}

#[test]
fn a_map_without_a_pause_removes_the_conflicting_chain_instead_of_failing_the_plan() {
    // Dense chain: every segment abuts the next, so an 8s map cannot be moved
    // into a pause or outside the chain inside the scene. The map survives and
    // the optional chain yields; the sealed plan must stay valid.
    let chain = chain_item(
        "chain",
        0,
        30_000_000,
        &[
            (0, 10_000_000),
            (10_000_000, 10_000_000),
            (20_000_000, 10_000_000),
        ],
    );
    let mut map = overlay_item("map", "map", "MAP", 12_000_000, 8_000_000);
    map.map = Some(serde_json::json!({"entity_id": "france"}));

    let resolved =
        resolve_chain_overlaps_with_scene_ends(vec![chain, map], &chain_ends(30_000_000));
    assert!(
        resolved
            .iter()
            .all(|item| item.kind != "mixed_chain" && item.kind != "image_chain"),
        "the map must win over the optional chain: {resolved:?}"
    );
    assert!(resolved.iter().any(|item| item.id == "map"));
    assert_plan_valid(resolved);
}

#[test]
fn exact_chain_sequence_reserves_requested_dates_before_nearest_neighbor_coalescing() {
    let mut request = chain_request(&[("chain_gap_ms", 5_000), ("chain_max_segments", 2)]);
    request.canvas.animation_directives = vec![
        serde_json::json!({"scope":"element","scene_ref":"scene-1","target":"date","mode":"exact","content":"1992","motion_id":"date_slide_in","chain_sequence_id":"timeline-recap","sequence_index":0}),
        serde_json::json!({"scope":"element","scene_ref":"scene-1","target":"date","mode":"exact","content":"2000","motion_id":"date_slide_in","chain_sequence_id":"timeline-recap","sequence_index":1}),
    ];
    let mut date_1992 = chain_phrase("date-1992", "1992", 10_000_000, 2_500_000, "date_slide_in");
    date_1992.kind = "number".to_string();
    date_1992.template_id = "TIMELINE_DATE_CARD".to_string();
    date_1992.params = Some(serde_json::json!({"motion_origin":"explicit"}));
    let mut date_1996 = chain_phrase("date-1996", "1996", 10_500_000, 2_500_000, "date_slide_in");
    date_1996.kind = "number".to_string();
    date_1996.template_id = "TIMELINE_DATE_CARD".to_string();
    let mut date_2000 = chain_phrase("date-2000", "2000", 12_000_000, 2_500_000, "date_slide_in");
    date_2000.kind = "number".to_string();
    date_2000.template_id = "TIMELINE_DATE_CARD".to_string();
    date_2000.params = Some(serde_json::json!({"motion_origin":"explicit"}));
    let mut date_2001 = chain_phrase("date-2001", "2001", 11_000_000, 2_500_000, "date_slide_in");
    date_2001.kind = "number".to_string();
    date_2001.template_id = "TIMELINE_DATE_CARD".to_string();

    let items = super::coalesce_chained_overlays(
        vec![date_1992, date_1996, date_2000, date_2001],
        &request,
        &chain_ends(30_000_000),
    );
    let explicit = items
        .iter()
        .find(|item| {
            item.params
                .as_ref()
                .and_then(|params| params.get("chain_sequence_id"))
                == Some(&serde_json::json!("timeline-recap"))
        })
        .expect("requested timeline chain");
    assert_eq!("scene-1:chain-sequence:timeline-recap", explicit.id);
    let children = explicit.params.as_ref().unwrap()["chain_segments"]
        .as_array()
        .unwrap();
    assert_eq!(
        vec!["1992", "2000"],
        children
            .iter()
            .map(|child| child["text"].as_str().unwrap())
            .collect::<Vec<_>>()
    );
    assert!(
        !children.iter().any(|child| child["text"] == "1996"),
        "nearer unrequested event must not replace the explicit second date"
    );
    let resolved = super::resolve_chain_overlaps_with_scene_ends(items, &chain_ends(30_000_000));
    assert!(
        resolved
            .iter()
            .any(|item| item.id == "scene-1:chain-sequence:timeline-recap"),
        "automatic overlap must not evict the explicit chain"
    );
}

#[test]
fn exact_chain_uses_the_pinned_occurrence_when_a_date_repeats_in_scene() {
    let mut request = chain_request(&[("chain_gap_ms", 5_000), ("chain_max_segments", 2)]);
    request.canvas.animation_directives = vec![
        serde_json::json!({"scope":"element","scene_ref":"scene-1","target":"date","mode":"exact","content":"1989","motion_id":"date_typewriter_timeline_feed","chain_sequence_id":"timeline","sequence_index":0}),
        serde_json::json!({"scope":"element","scene_ref":"scene-1","target":"date","mode":"exact","content":"1995","motion_id":"date_typewriter_timeline_feed","chain_sequence_id":"timeline","sequence_index":1}),
    ];
    let date = |id: &str, text: &str, start_us: i64, motion: &str| {
        let mut item = chain_phrase(id, text, start_us, 5_000_000, motion);
        item.kind = "number".to_string();
        item.template_id = "TIMELINE_DATE_CARD".to_string();
        if motion == "date_typewriter_timeline_feed" {
            item.params = Some(serde_json::json!({"motion_origin":"explicit"}));
        }
        item
    };
    let items = vec![
        date("1995-early", "1995", 1_465_916, "date_slide_in"),
        date("1995-middle", "1995", 39_612_916, "date_slide_in"),
        date("1989", "1989", 54_351_541, "date_typewriter_timeline_feed"),
        {
            let mut duplicate = date(
                "1995-auto-same-motion",
                "1995",
                56_442_458,
                "date_typewriter_timeline_feed",
            );
            duplicate.params = Some(serde_json::json!({"motion_origin":"auto"}));
            duplicate
        },
        date(
            "1995-after",
            "1995",
            59_851_541,
            "date_typewriter_timeline_feed",
        ),
    ];

    let planned = super::coalesce_chained_overlays(items, &request, &chain_ends(100_000_000));

    let explicit = planned
        .iter()
        .find(|item| item.id == "scene-1:chain-sequence:timeline")
        .expect("the pinned repeated-year occurrence forms the required chain");
    let segments = explicit.params.as_ref().unwrap()["chain_segments"]
        .as_array()
        .unwrap();
    assert_eq!(
        vec!["1989", "1995"],
        segments
            .iter()
            .map(|segment| segment["text"].as_str().unwrap())
            .collect::<Vec<_>>()
    );
    assert_eq!(
        "date_typewriter_timeline_feed",
        segments[1]["motion_id"].as_str().unwrap()
    );
}
