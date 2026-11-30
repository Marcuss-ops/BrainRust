#[test]
fn editorial_bullet_pin_controls_font_and_entrance() {
    let mut request = request();
    request.canvas.editorial_bullet_styles = serde_json::from_value(serde_json::json!([{
        "scene_id": "scene-1",
        "font_family": "oswald",
        "font_size_px": 96,
        "motion_id": "air_rise_type_on"
    }]))
    .expect("bullet pin");
    let compiled = compile_plan(&request).expect("plan");
    let bullet = compiled
        .plan
        .items
        .iter()
        .find(|item| {
            item.params
                .as_ref()
                .and_then(|params| params.get("editorial_role"))
                .and_then(serde_json::Value::as_str)
                == Some("scene_bullet")
        })
        .expect("scene bullet");
    assert_eq!("air_rise_type_on", bullet.motion_id);
    assert_eq!(
        Some("oswald"),
        bullet.params.as_ref().expect("params")["font_family"].as_str()
    );
    assert_eq!(
        Some(96.0),
        bullet.params.as_ref().expect("params")["font_size_px"].as_f64()
    );
    assert_eq!(
        Some(96.0),
        bullet.style.as_ref().expect("style")["font_size"].as_f64()
    );
}

#[test]
fn short_phrase_motion_follows_the_word_count_bucket() {
    let mut request = request();
    request.canvas.short_phrase_motions_by_word = std::collections::BTreeMap::from([
        (
            "2".to_string(),
            vec!["typewriter_slow_type_short".to_string()],
        ),
        (
            "4".to_string(),
            vec!["typewriter_word_burst_short".to_string()],
        ),
    ]);
    let mut items = vec![
        phrase_item("two", "Nike corre", None),
        phrase_item("four", "Nike corre al museo", None),
        phrase_item("bullet", "Nike corre", Some("scene_bullet")),
        phrase_item(
            "long",
            "una frase decisamente troppo lunga per la corsia breve",
            None,
        ),
    ];
    assign_short_phrase_motions(&mut items, &request, &mut motion_state())
        .expect("short phrase motions");
    assert_eq!(items[0].motion_id, "typewriter_slow_type_short");
    assert_eq!(items[1].motion_id, "typewriter_word_burst_short");
    assert_eq!(
        items[2].motion_id, "typewriter_slow_type_short",
        "an unpinned editorial bullet rotates the bucket like a plain phrase"
    );
    assert_eq!(
        items[3].motion_id, "",
        "six words and up belong to the long lane"
    );
}

#[test]
fn editorial_bullets_and_titles_rotate_without_a_motion_pin() {
    let mut request = request();
    request.canvas.short_phrase_motions_by_word = std::collections::BTreeMap::from([(
        "3".to_string(),
        vec![
            "typewriter_glyph_drift_short".to_string(),
            "typewriter_rapid_fire_short".to_string(),
            "typewriter_word_lift_short".to_string(),
        ],
    )]);
    let mut items = vec![
        phrase_item("title", "Tre parole qui", Some("scene_title")),
        phrase_item("bullet-a", "Tre parole qui", Some("scene_bullet")),
        phrase_item("bullet-b", "Tre parole qui", Some("chapter_bullet")),
    ];
    assign_short_phrase_motions(&mut items, &request, &mut motion_state())
        .expect("short phrase motions");
    let motions = items
        .iter()
        .map(|item| item.motion_id.as_str())
        .collect::<Vec<_>>();
    let expected = [
        "typewriter_glyph_drift_short",
        "typewriter_rapid_fire_short",
        "typewriter_word_lift_short",
    ];
    let unique: std::collections::BTreeSet<&str> = motions.iter().copied().collect();
    assert_eq!(
        unique.len(),
        expected.len(),
        "editorial titles and bullets must rotate distinct entries, got {motions:?}"
    );
    assert!(
        motions.iter().all(|motion| expected.contains(motion)),
        "editorial titles and bullets must not fall back to the preset default, got {motions:?}"
    );
}

#[test]
fn bullet_pin_motion_wins_but_font_only_pin_still_rotates() {
    let mut request = request();
    request.canvas.short_phrase_motions_by_word = std::collections::BTreeMap::from([(
        "3".to_string(),
        vec!["typewriter_staccato_short".to_string()],
    )]);
    request.canvas.editorial_bullet_styles = serde_json::from_value(serde_json::json!([
        {"scene_id": "scene-1", "font_family": "oswald", "motion_id": "air_rise_type_on"},
        {"scene_id": "scene-2", "font_family": "abril_fatface"}
    ]))
    .expect("bullet pins");
    let mut pinned = phrase_item("pinned", "Tre parole qui", Some("scene_bullet"));
    pinned.scene_id = "scene-1".to_string();
    let mut font_only = phrase_item("font-only", "Tre parole qui", Some("scene_bullet"));
    font_only.scene_id = "scene-2".to_string();
    let mut items = vec![pinned, font_only];
    assign_short_phrase_motions(&mut items, &request, &mut motion_state())
        .expect("short phrase motions");
    assert_eq!(
        items[0].motion_id, "",
        "a motion pin is written later by apply_editorial_bullet_pins"
    );
    assert_eq!(
        items[1].motion_id, "typewriter_staccato_short",
        "a font-only pin does not select an entrance"
    );
}

#[test]
fn short_phrase_pin_wins_over_the_bucket() {
    let mut request = request();
    request.canvas.short_phrase_motion = "typewriter_glyph_square_short".to_string();
    let mut items = vec![
        phrase_item("two", "Nike corre", None),
        phrase_item("four", "Nike corre al museo", None),
    ];
    assign_short_phrase_motions(&mut items, &request, &mut motion_state())
        .expect("short phrase motions");
    assert_eq!(items[0].motion_id, "typewriter_glyph_square_short");
    assert_eq!(items[1].motion_id, "typewriter_glyph_square_short");
}

#[test]
fn short_phrase_sampling_uses_all_families_without_repeats() {
    let mut request = request();
    let typewriters = [
        "typewriter_glyph_drift_short",
        "typewriter_glyph_square_short",
        "typewriter_impact_push_short",
        "typewriter_rapid_fire_short",
        "typewriter_slow_type_short",
        "typewriter_soft_glide_short",
        "typewriter_staccato_short",
        "typewriter_word_burst_short",
        "typewriter_word_lift_short",
        "typewriter_word_step_short",
    ];
    let mut bucket = vec!["legacy_first".to_string(), "legacy_second".to_string()];
    bucket.extend(typewriters.iter().map(|id| id.to_string()));
    request.canvas.short_phrase_motions_by_word =
        std::collections::BTreeMap::from([("3".to_string(), bucket)]);
    let build = || {
        let mut items: Vec<PlanItemV2> = (0..12)
            .map(|index| phrase_item(&format!("p{index}"), "tre parole qui", None))
            .collect();
        assign_short_phrase_motions(&mut items, &request, &mut motion_state())
            .expect("short phrase motions");
        items
            .into_iter()
            .map(|item| item.motion_id)
            .collect::<Vec<_>>()
    };
    let motions = build();
    assert_eq!(
        motions,
        build(),
        "replaying the same plan must pick the same rotation"
    );
    let unique: std::collections::BTreeSet<&str> = motions.iter().map(String::as_str).collect();
    assert_eq!(
        unique.len(),
        motions.len(),
        "a twelve-phrase run must not repeat a gesture: {motions:?}"
    );
    assert!(
        motions[..10].iter().any(|id| id.starts_with("legacy_"))
            && motions[..10]
                .iter()
                .any(|id| typewriters.contains(&id.as_str())),
        "a short run must sample both legacy and typewriter motions: {motions:?}"
    );
}

#[test]
fn phrase_motion_family_filters_short_and_long_pools() {
    let mut request = request();
    request.canvas.phrase_motion_family = "typewriter".to_string();
    request.canvas.short_phrase_motions_by_word = std::collections::BTreeMap::from([(
        "3".to_string(),
        vec![
            "typewriter_glyph_drift_short".to_string(),
            "legacy_first".to_string(),
        ],
    )]);
    request.canvas.long_phrase_motions = vec![
        "typewriter_glyph_wrap_long".to_string(),
        "doc_01_yellow_marker_sweep".to_string(),
    ];
    // Classification is metadata, never the id text: `legacy_first` is a web
    // gesture despite its spelling, and the two typewriter ids are classified
    // by the catalog projection.
    request.canvas.phrase_motion_families = std::collections::BTreeMap::from([
        (
            "typewriter_glyph_drift_short".to_string(),
            "typewriter".to_string(),
        ),
        (
            "typewriter_glyph_wrap_long".to_string(),
            "typewriter".to_string(),
        ),
        ("legacy_first".to_string(), "web".to_string()),
        (
            "doc_01_yellow_marker_sweep".to_string(),
            "typewriter".to_string(),
        ),
    ]);
    let mut short_items: Vec<PlanItemV2> = (0..4)
        .map(|index| phrase_item(&format!("s{index}"), "tre parole qui", None))
        .collect();
    assign_short_phrase_motions(&mut short_items, &request, &mut motion_state())
        .expect("short phrase motions");
    assert!(
        short_items
            .iter()
            .all(|item| item.motion_id == "typewriter_glyph_drift_short"),
        "a requested family must filter foreign short motions: {:?}",
        short_items
            .iter()
            .map(|item| item.motion_id.as_str())
            .collect::<Vec<_>>()
    );
    let mut long_items = vec![phrase_item(
        "long",
        "una frase di sei parole esatte qui adesso",
        None,
    )];
    assign_long_phrase_motions(&mut long_items, &request, &mut motion_state())
        .expect("long phrase motions");
    assert_eq!(
        long_items[0].motion_id, "typewriter_glyph_wrap_long",
        "the requested family must also filter the long pool"
    );
}

/// PHRASEMOT-06: a new family whose id shares no legacy prefix must be
/// recognised from metadata and selected, never degraded to `other`.
#[test]
fn family_metadata_recognises_a_new_family_without_a_legacy_prefix() {
    let mut request = request();
    request.canvas.phrase_motion_family = "future_family".to_string();
    request.canvas.phrase_motion_family_policy = "strict".to_string();
    request.canvas.short_phrase_motions_by_word = std::collections::BTreeMap::from([(
        "3".to_string(),
        vec!["zzz_unprefixed".to_string(), "legacy_first".to_string()],
    )]);
    request.canvas.phrase_motion_families = std::collections::BTreeMap::from([
        ("zzz_unprefixed".to_string(), "future_family".to_string()),
        ("legacy_first".to_string(), "web".to_string()),
    ]);
    let mut items = vec![phrase_item("future", "tre parole qui", None)];
    assign_short_phrase_motions(&mut items, &request, &mut motion_state())
        .expect("a metadata-declared family must be selectable");
    assert_eq!("zzz_unprefixed", items[0].motion_id);
    assert_eq!(
        Some("future_family"),
        items[0]
            .params
            .as_ref()
            .and_then(|params| params.get("motion_family"))
            .and_then(serde_json::Value::as_str)
    );
}

#[test]
fn a_three_word_motion_never_reaches_a_five_word_phrase() {
    // NEG-03: bucket membership is the exact word count. A 3-word-only gesture
    // is absent from the 5-word pool, and an absent bucket leaves the phrase
    // without an automatic entrance instead of borrowing a neighbouring one.
    let mut request = request();
    request.canvas.short_phrase_motions_by_word = std::collections::BTreeMap::from([
        ("3".to_string(), vec!["three_only".to_string()]),
        ("5".to_string(), vec!["five_only".to_string()]),
    ]);
    let mut items = vec![
        phrase_item("three", "tre parole qui", None),
        phrase_item("five", "cinque parole qui ora adesso", None),
        phrase_item("four", "quattro parole qui ora", None),
    ];
    assign_short_phrase_motions(&mut items, &request, &mut motion_state())
        .expect("short phrase motions");
    assert_eq!(items[0].motion_id, "three_only");
    assert_eq!(items[1].motion_id, "five_only");
    assert_eq!(
        items[2].motion_id, "",
        "a missing 4-word bucket must not borrow the 3-word or 5-word pool"
    );
}

#[test]
fn short_phrase_motion_is_stable_and_length_specific() {
    let mut request = request();
    request.canvas.short_phrase_motions_by_word = std::collections::BTreeMap::from([
        (
            "2".to_string(),
            vec!["a".to_string(), "b".to_string(), "c".to_string()],
        ),
        ("4".to_string(), vec!["d".to_string(), "e".to_string()]),
    ]);
    let build = || {
        let mut items = vec![
            phrase_item("one", "due parole", None),
            phrase_item("two", "quattro parole qui ora", None),
            phrase_item("three", "due parole", None),
        ];
        assign_short_phrase_motions(&mut items, &request, &mut motion_state())
            .expect("short phrase motions");
        items
            .into_iter()
            .map(|item| item.motion_id)
            .collect::<Vec<_>>()
    };
    let first = build();
    assert_eq!(
        first,
        build(),
        "replaying the same plan must pick the same motions"
    );
    assert!(["a", "b", "c"].contains(&first[0].as_str()));
    assert!(["d", "e"].contains(&first[1].as_str()));
}

#[test]
fn long_phrase_motion_rotates_the_long_pool() {
    let mut request = request();
    request.canvas.long_phrase_motions = vec![
        "typewriter_glyph_wrap_long".to_string(),
        "doc_01_yellow_marker_sweep".to_string(),
    ];
    let mut items = vec![
        phrase_item("long", "una frase di sei parole esatte qui adesso", None),
        phrase_item("short", "Nike corre al museo", None),
    ];
    assign_long_phrase_motions(&mut items, &request, &mut motion_state())
        .expect("long phrase motions");
    assert!(
        ["typewriter_glyph_wrap_long", "doc_01_yellow_marker_sweep"]
            .contains(&items[0].motion_id.as_str()),
        "long lane picked {:?}",
        items[0].motion_id
    );
    assert_eq!(
        items[1].motion_id, "",
        "the short lane belongs to the short selector"
    );
}

#[test]
fn long_phrase_without_a_pool_keeps_the_presentation_default() {
    let mut request = request();
    request.canvas.long_phrase_motions = Vec::new();
    let mut items = vec![phrase_item(
        "long",
        "una frase di sei parole esatte qui adesso",
        None,
    )];
    assign_long_phrase_motions(&mut items, &request, &mut motion_state())
        .expect("long phrase motions");
    assert_eq!(items[0].motion_id, "");
}

#[test]
fn long_text_is_split_into_candidates_before_chain_coalescing() {
    let long = "parole di prova ".repeat(40); // 640 runes
    let mut first = phrase_item("long-a", &long, None);
    first.start_us = 0;
    first.duration_us = 8_000_000;
    first.start_ms = 0;
    first.end_ms = 8_000;
    let mut second = phrase_item("long-b", &long, None);
    second.start_us = 8_000_000;
    second.duration_us = 8_000_000;
    second.start_ms = 8_000;
    second.end_ms = 16_000;

    let budgeted = super::split_long_text_candidates(vec![first, second])
        .into_iter()
        .map(|mut item| {
            // The split inherits the parent's empty motion; production always
            // assigns one. The fail-closed catalog needs a declared id here.
            if item.kind == "text_phrase" {
                item.motion_id = "motion_a".to_string();
            }
            item
        })
        .collect::<Vec<_>>();
    assert!(
        budgeted.len() > 2,
        "long candidates must be split before they enter a chain"
    );
    assert!(
        budgeted
            .iter()
            .filter(|item| item.kind == "text_phrase")
            .all(|item| item.text.chars().count() <= super::MAX_TEXT_RUNES),
        "every candidate must respect the copy budget"
    );

    let fused = super::coalesce_chained_overlays(
        budgeted,
        &chain_request(&[("chain_enabled", 1)]),
        &chain_ends(20_000_000),
    );
    let chain = fused
        .iter()
        .find(|item| item.kind == "phrase_chain")
        .expect("the budgeted phrases must still fuse into a chain");
    let segments = chain.params.as_ref().expect("chain params")["chain_segments"]
        .as_array()
        .expect("chain segments");
    assert!(segments.len() > 2);
    assert!(
        segments.iter().all(|segment| {
            segment["text"].as_str().unwrap().chars().count() <= super::MAX_TEXT_RUNES
        }),
        "a fused chain must never contain an over-budget segment"
    );
}

#[test]
fn long_phrase_split_is_counted_in_intake() {
    let mut request = request();
    let editorial = request.editorial.as_mut().expect("editorial");
    editorial.scenes[0].title = None;
    editorial.scenes[0].bullets.clear();
    request.scenes[0].annotations = Some(
            serde_json::from_value(serde_json::json!({
                "phrases": [{
                    "text": "This is a deliberately long certified phrase that must be split into multiple render items without lying about the sealed intake accounting ".repeat(2),
                    "start_us": 0,
                    "duration_us": 2_000_000,
                    "score": 1.0
                }],
                "end_us": 2_000_000
            }))
            .expect("annotations"),
        );
    let compiled = compile_plan(&request).expect("plan with split phrase");
    let phrases = compiled
        .plan
        .items
        .iter()
        .filter(|item| item.kind == "text_phrase")
        .count();
    assert!(phrases >= 2, "long phrase must produce split items");
    assert!(
        compiled.plan.intake.candidates >= compiled.plan.intake.planned,
        "sealed intake must account for the split items"
    );
    assert!(
        compiled
            .plan
            .intake
            .candidates_by_kind
            .get("text_phrase")
            .copied()
            .unwrap_or(0)
            >= 2,
        "split items must be accounted for by kind"
    );
}

/// ANIMRAND-03: a presentation-time split is a normal phrase card. Every
/// fragment takes a certified long-phrase entrance for its own length, with no
/// repeats until the pool is exhausted — never the old hardcoded
/// `air_rise_type_on` on all fragments.
#[test]
fn split_fragments_take_distinct_certified_motions() {
    let mut request = request();
    request.canvas.long_phrase_motions = ["long_a", "long_b", "long_c", "long_d"]
        .iter()
        .map(|id| id.to_string())
        .collect();
    let long = "parole di prova ".repeat(60);
    let mut item = phrase_item("split-src", &long, None);
    item.start_us = 0;
    item.duration_us = 20_000_000;
    item.start_ms = 0;
    item.end_ms = 20_000;
    let mut parts = super::split_long_overlay_text(&item).expect("split");
    assert!(parts.len() >= 5, "expected several fragments");
    assert!(
        parts.iter().all(|part| part.motion_id.is_empty()),
        "the split must not pin a motion"
    );
    super::assign_split_fragment_motions(&mut parts, &request, &mut motion_state())
        .expect("split fragment motions");
    assert!(
        parts
            .iter()
            .all(|part| request.canvas.long_phrase_motions.contains(&part.motion_id)),
        "every fragment must use the certified pool: {:?}",
        parts.iter().map(|part| &part.motion_id).collect::<Vec<_>>()
    );
    let distinct: std::collections::BTreeSet<&str> =
        parts.iter().map(|part| part.motion_id.as_str()).collect();
    assert_eq!(
        4,
        distinct.len(),
        "the bag must exhaust the pool before repeating: {distinct:?}"
    );
}

/// ANIMRAND-12: the registry map is authoritative. An id that looks like a
/// typewriter but is tagged documentary must not pass the typewriter filter.
#[test]
fn phrase_family_metadata_wins_over_the_id_prefix() {
    let mut request = request();
    request.canvas.phrase_motion_family = "typewriter".to_string();
    request.canvas.short_phrase_motions_by_word = std::collections::BTreeMap::from([(
        "3".to_string(),
        vec![
            "legacy_first".to_string(),
            "typewriter_glyph_drift_short".to_string(),
        ],
    )]);
    request.canvas.phrase_motion_families = std::collections::BTreeMap::from([
        ("legacy_first".to_string(), "typewriter".to_string()),
        (
            "typewriter_glyph_drift_short".to_string(),
            "documentary".to_string(),
        ),
    ]);
    let mut items = vec![phrase_item("metadata", "tre parole qui", None)];
    assign_short_phrase_motions(&mut items, &request, &mut motion_state())
        .expect("metadata-filtered short motions");
    assert_eq!(
        items[0].motion_id, "legacy_first",
        "the registry family, not the id prefix, must decide eligibility"
    );
}

/// ANIMRAND-05: a requested family with no candidate is a typed contract
/// error, never a silent fallback to the whole pool.
#[test]
fn requested_family_without_candidates_is_an_error() {
    let mut request = request();
    request.canvas.phrase_motion_family = "documentary".to_string();
    request.canvas.short_phrase_motions_by_word = std::collections::BTreeMap::from([(
        "3".to_string(),
        vec!["typewriter_glyph_drift_short".to_string()],
    )]);
    let mut items = vec![phrase_item("unavailable", "tre parole qui", None)];
    let err = assign_short_phrase_motions(&mut items, &request, &mut motion_state())
        .expect_err("an unavailable family must fail closed");
    assert!(
        format!("{err}").contains("phrase_motion_family"),
        "error must name the field: {err}"
    );
    assert_eq!(
        items[0].motion_id, "",
        "the lane must not assign a foreign motion"
    );

    let mut long = request.clone();
    long.canvas.phrase_motion_family = "documentary".to_string();
    long.canvas.long_phrase_motions = vec!["typewriter_glyph_wrap_long".to_string()];
    let mut long_items = vec![phrase_item(
        "unavailable-long",
        "una frase di sei parole esatte qui adesso",
        None,
    )];
    let err = assign_long_phrase_motions(&mut long_items, &long, &mut motion_state())
        .expect_err("an unavailable family must fail closed on the long lane too");
    assert!(format!("{err}").contains("phrase_motion_family"), "{err}");
}

/// ANIMRAND-07: short and long share one used set. A web motion selected by
/// the short lane must not be drawn again by the long lane in the same plan.
#[test]
fn short_and_long_lanes_share_the_no_repeat_state() {
    let mut request = request();
    request.canvas.short_phrase_motions_by_word =
        std::collections::BTreeMap::from([("3".to_string(), vec!["shared_web".to_string()])]);
    request.canvas.long_phrase_motions = vec!["shared_web".to_string(), "long_only".to_string()];
    let mut items = [
        phrase_item("short", "tre parole qui", None),
        phrase_item("long", "una frase di sei parole esatte qui adesso", None),
    ];
    let mut state = motion_state();
    assign_short_phrase_motions(&mut items[..1], &request, &mut state)
        .expect("short phrase motions");
    assign_long_phrase_motions(&mut items[1..], &request, &mut state).expect("long phrase motions");
    assert_eq!(items[0].motion_id, "shared_web");
    assert_eq!(
        items[1].motion_id, "long_only",
        "the long lane reused a gesture the short lane already spent"
    );
}

/// ANIMRAND-03: a split changes the phrase length. An automatic entrance must
/// be cleared and re-drawn; a producer pin is authored intent and survives.
#[test]
fn split_clears_automatic_motion_but_preserves_an_explicit_pin() {
    let long = "parole di prova ".repeat(60);
    let mut automatic = phrase_item("split-auto", &long, None);
    automatic.start_us = 0;
    automatic.duration_us = 20_000_000;
    automatic.start_ms = 0;
    automatic.end_ms = 20_000;
    automatic.motion_id = "automatic_entrance".to_string();
    mark_motion_origin(&mut automatic, ORIGIN_AUTO);
    let parts = super::split_long_overlay_text(&automatic).expect("split");
    assert!(
        parts.iter().all(|part| part.motion_id.is_empty()),
        "an automatic entrance must not be cloned onto the fragments"
    );
    assert!(
        parts.iter().all(|part| motion_origin(part).is_none()),
        "the stale auto origin must be cleared with the motion"
    );

    let mut pinned = automatic.clone();
    pinned.motion_id = "pinned_entrance".to_string();
    mark_motion_origin(&mut pinned, ORIGIN_EXPLICIT);
    let parts = super::split_long_overlay_text(&pinned).expect("split");
    assert!(
        parts.iter().all(|part| part.motion_id == "pinned_entrance"),
        "an explicit pin must survive the split"
    );
    assert!(
        parts
            .iter()
            .all(|part| motion_origin(part) == Some(ORIGIN_EXPLICIT)),
        "the explicit origin must survive with the pin"
    );
}

/// ANIMRAND-09: a production plan must not reach the renderer with an
/// IMPORTANT_PHRASE that has no entrance. The renderer fallback exists for
/// legacy plans, not for a freshly compiled one with certified pools.
#[test]
fn compiled_production_phrases_all_carry_an_entrance() {
    let mut request = request();
    request.budgets.as_mut().expect("budgets").phrase_overlays = 8;
    request.budgets.as_mut().expect("budgets").max_per_scene = 8;
    let compiled = compile_plan(&request).expect("compiled plan");
    let phrases: Vec<&PlanItemV2> = compiled
        .plan
        .items
        .iter()
        .filter(|item| item.kind == "text_phrase" && item.template_id == "IMPORTANT_PHRASE")
        .collect();
    assert!(
        !phrases.is_empty(),
        "fixture must admit at least one phrase"
    );
    for item in phrases {
        assert!(
            !item.motion_id.trim().is_empty(),
            "production phrase {} has no motion: {item:?}",
            item.id
        );
    }
}

/// ANIMRAND-07: the creative seed is the only entropy for automatic phrase
/// selection. Different seeds must be visible in the compiled plan; the same
/// seed must reproduce it byte-for-byte.
#[test]
fn different_creative_seeds_change_phrase_selection() {
    let request = request();
    let build = |seed: &str| {
        let mut candidate = request.clone();
        candidate.plan.motion_seed = seed.to_string();
        compile_plan(&candidate)
            .expect("compiled plan")
            .plan
            .items
            .into_iter()
            .filter(|item| item.kind == "text_phrase")
            .map(|item| item.motion_id)
            .collect::<Vec<_>>()
    };
    let baseline = build("seed-a");
    assert_eq!(baseline, build("seed-a"), "a replay must be identical");
    let mut seen = std::collections::BTreeSet::new();
    for seed in ["seed-a", "seed-b", "seed-c", "seed-d", "seed-e", "seed-f"] {
        seen.insert(build(seed));
    }
    assert!(
        seen.len() > 1,
        "different motion seeds must change the compiled phrase selection: {seen:?}"
    );
}

/// PHRASEMOT-07: `fallback` is a declared policy, not a silent substitution.
/// The item keeps a usable entrance AND carries the requested/applied pair so
/// the downgrade is measurable in the sealed plan.
#[test]
fn fallback_family_policy_declares_the_substitution() {
    let mut request = request();
    request.canvas.phrase_motion_family = "documentary".to_string();
    request.canvas.phrase_motion_family_policy = "fallback".to_string();
    request.canvas.short_phrase_motions_by_word =
        std::collections::BTreeMap::from([("3".to_string(), vec!["web_alpha".to_string()])]);
    request.canvas.phrase_motion_families =
        std::collections::BTreeMap::from([("web_alpha".to_string(), "web".to_string())]);
    let mut items = vec![phrase_item("fallback", "tre parole qui", None)];
    assign_short_phrase_motions(&mut items, &request, &mut motion_state())
        .expect("fallback policy must still select");
    assert_eq!(items[0].motion_id, "web_alpha");
    let fallback = items[0]
        .params
        .as_ref()
        .and_then(|params| params.get("motion_family_fallback"))
        .expect("the substitution must be declared on the item");
    assert_eq!(Some("documentary"), fallback["requested"].as_str());
    assert_eq!(Some("auto"), fallback["applied"].as_str());
    assert!(fallback["reason"].as_str().is_some_and(|r| !r.is_empty()));
}

/// PHRASEMOT-07: `auto` is the explicit "no family constraint" policy. It
/// selects freely and must not invent a fallback record.
#[test]
fn auto_family_policy_ignores_the_selector_without_a_fallback_record() {
    let mut request = request();
    request.canvas.phrase_motion_family = "documentary".to_string();
    request.canvas.phrase_motion_family_policy = "auto".to_string();
    request.canvas.short_phrase_motions_by_word =
        std::collections::BTreeMap::from([("3".to_string(), vec!["web_alpha".to_string()])]);
    request.canvas.phrase_motion_families =
        std::collections::BTreeMap::from([("web_alpha".to_string(), "web".to_string())]);
    let mut items = vec![phrase_item("auto", "tre parole qui", None)];
    assign_short_phrase_motions(&mut items, &request, &mut motion_state())
        .expect("auto policy selects freely");
    assert_eq!(items[0].motion_id, "web_alpha");
    assert!(
        items[0]
            .params
            .as_ref()
            .and_then(|params| params.get("motion_family_fallback"))
            .is_none(),
        "auto is not a fallback and must not be recorded as one"
    );
}

/// PHRASEMOT-07: an unknown policy is a contract error even before a phrase
/// item reaches the lane.
#[test]
fn unknown_family_policy_is_rejected_at_the_boundary() {
    let mut request = request();
    request.canvas.phrase_motion_family_policy = "sometimes".to_string();
    let err = compile_plan(&request).expect_err("unknown policy must fail closed");
    assert!(
        format!("{err}").contains("phrase_motion_family_policy"),
        "error must name the field: {err}"
    );
}

/// PHRASEMOT-05: a gesture the catalog declares only for the 3-word bucket is
/// preferred over a universal shared gesture, and the shared complement is
/// still used once the specific one is spent.
#[test]
fn short_lane_prefers_bucket_specific_motions() {
    let mut request = request();
    request.canvas.short_phrase_motions_by_word = std::collections::BTreeMap::from([
        (
            "3".to_string(),
            vec![
                "bucket_specific_three".to_string(),
                "shared_universal".to_string(),
            ],
        ),
        ("4".to_string(), vec!["shared_universal".to_string()]),
        ("5".to_string(), vec!["shared_universal".to_string()]),
    ]);
    request.canvas.phrase_motion_families = std::collections::BTreeMap::from([
        (
            "bucket_specific_three".to_string(),
            "documentary".to_string(),
        ),
        ("shared_universal".to_string(), "web".to_string()),
    ]);
    let mut items = vec![
        phrase_item("first", "tre parole qui", None),
        phrase_item("second", "tre parole qui", None),
    ];
    assign_short_phrase_motions(&mut items, &request, &mut motion_state())
        .expect("short phrase motions");
    assert_eq!(
        items[0].motion_id, "bucket_specific_three",
        "the bucket-specific gesture must be drawn before the universal one"
    );
    assert_eq!(
        items[1].motion_id, "shared_universal",
        "the shared repertoire is the complement once the specific one is spent"
    );
}

/// PHRASEMOT-09: with no explicit family, a long plan spreads across families
/// instead of spending every slot on the largest one.
#[test]
fn long_lane_balances_families_instead_of_the_largest_one() {
    let mut request = request();
    let families = [
        "web",
        "documentary",
        "apple_clean",
        "classic_apple",
        "typewriter",
    ];
    let mut pool = Vec::new();
    let mut map = std::collections::BTreeMap::new();
    for (index, family) in families.iter().enumerate() {
        // Web owns twice the ids: a uniform draw would over-pick it.
        let copies = if *family == "web" { 6 } else { 3 };
        for copy in 0..copies {
            let id = format!("{family}_{copy}");
            pool.push(id.clone());
            map.insert(id, family.to_string());
            let _ = index;
        }
    }
    request.canvas.long_phrase_motions = pool;
    request.canvas.phrase_motion_families = map.clone();
    let mut items: Vec<PlanItemV2> = (0..6)
        .map(|index| {
            phrase_item(
                &format!("long-{index}"),
                "una frase di sei parole esatte qui adesso",
                None,
            )
        })
        .collect();
    assign_long_phrase_motions(&mut items, &request, &mut motion_state())
        .expect("long phrase motions");
    let mut counts = std::collections::BTreeMap::new();
    for item in &items {
        let family = map.get(&item.motion_id).expect("classified motion");
        *counts.entry(family.clone()).or_insert(0) += 1;
    }
    assert!(
        counts.len() >= 4,
        "six long phrases must cover at least four families: {counts:?}"
    );
    assert!(
        counts.get("web").copied().unwrap_or(0) <= 2,
        "web owns the largest pool and must not monopolise: {counts:?}"
    );
}

/// PHRASEMOT-09/10: 100 different seeds must produce measurable variety while
/// one seed replays identically, and every declared family must be reachable.
#[test]
fn one_hundred_seeded_plans_show_variety_and_replay_identically() {
    let build_request = |seed: &str| {
        let mut request = request();
        request.plan.motion_seed = seed.to_string();
        let mut pool = Vec::new();
        let mut map = std::collections::BTreeMap::new();
        for family in [
            "web",
            "documentary",
            "apple_clean",
            "classic_apple",
            "typewriter",
        ] {
            for copy in 0..3 {
                let id = format!("{family}_{copy}");
                pool.push(id.clone());
                map.insert(id, family.to_string());
            }
        }
        request.canvas.long_phrase_motions = pool;
        request.canvas.phrase_motion_families = map;
        request
    };
    let run = |seed: &str| {
        let request = build_request(seed);
        let mut items: Vec<PlanItemV2> = (0..6)
            .map(|index| {
                phrase_item(
                    &format!("phrase-{index}"),
                    "una frase di sei parole esatte qui adesso",
                    None,
                )
            })
            .collect();
        assign_long_phrase_motions(&mut items, &request, &mut motion_state())
            .expect("long phrase motions");
        items
            .into_iter()
            .map(|item| item.motion_id)
            .collect::<Vec<_>>()
    };
    assert_eq!(run("seed-7"), run("seed-7"), "a replay must be identical");
    let mut sequences = std::collections::BTreeSet::new();
    let mut families_seen = std::collections::BTreeSet::new();
    let families = build_request("seed-0").canvas.phrase_motion_families;
    for index in 0..100 {
        let motions = run(&format!("seed-{index}"));
        assert_eq!(
            6,
            motions
                .iter()
                .collect::<std::collections::BTreeSet<_>>()
                .len(),
            "a plan must not repeat an id while the pool allows it: {motions:?}"
        );
        for motion in &motions {
            families_seen.insert(families[motion].clone());
        }
        sequences.insert(motions);
    }
    let declared: std::collections::BTreeSet<&String> = families.values().collect();
    assert_eq!(
        declared.len(),
        families_seen.len(),
        "every declared family must be reachable: {families_seen:?}"
    );
    assert!(
        sequences.len() >= 50,
        "100 seeds produced only {} distinct sequences",
        sequences.len()
    );
}

/// PHRASEMOT-03 (chain half): splitting a chain segment must not clone an
/// automatic entrance onto every shorter fragment, while an explicit pin is
/// authored intent and survives.
#[test]
fn chain_split_clears_only_an_automatic_segment_entrance() {
    let long = "parola ".repeat(60);
    let mut item = PlanItemV2 {
        id: "chain".to_string(),
        kind: "phrase_chain".to_string(),
        template_id: "PHRASE_CHAIN".to_string(),
        params: Some(serde_json::json!({
            "chain_segments": [
                {
                    "kind": "text_phrase",
                    "text": long,
                    "motion_id": "auto_entrance",
                    "start_us": 0,
                    "duration_us": 6_000_000,
                    "params": {"motion_origin": "auto"}
                },
                {
                    "kind": "text_phrase",
                    "text": long,
                    "motion_id": "pinned_entrance",
                    "start_us": 6_000_000,
                    "duration_us": 6_000_000,
                    "params": {"motion_origin": "explicit"}
                }
            ]
        })),
        ..Default::default()
    };
    super::split_long_chain_text(&mut item);
    let segments = item.params.as_ref().expect("params")["chain_segments"]
        .as_array()
        .expect("segments");
    assert!(segments.len() > 2, "the long segments must be split");
    let automatic: Vec<&serde_json::Value> = segments
        .iter()
        .filter(|segment| segment["start_us"].as_i64().unwrap_or(0) < 6_000_000)
        .collect();
    assert!(
        automatic.iter().all(|segment| segment
            .get("motion_id")
            .and_then(serde_json::Value::as_str)
            .is_none()),
        "an automatic entrance must not survive the chain split"
    );
    let pinned: Vec<&serde_json::Value> = segments
        .iter()
        .filter(|segment| segment["start_us"].as_i64().unwrap_or(0) >= 6_000_000)
        .collect();
    assert!(
        pinned
            .iter()
            .all(|segment| segment["motion_id"].as_str() == Some("pinned_entrance")),
        "an explicit pin must survive the chain split"
    );
}

/// PHRASEMOT-01/10: a production plan leaves no phrase without an explicit
/// entrance, and every automatic one carries its policy version, canonical
/// family and declared family policy as selection evidence.
#[test]
fn every_production_phrase_carries_an_explicit_selection() {
    let mut request = request();
    request.canvas.animation_catalog_digest = "sha256:feedbeef:v1".to_string();
    request.canvas.phrase_motion_families = std::collections::BTreeMap::from([
        ("short_alpha".to_string(), "typewriter".to_string()),
        ("short_beta".to_string(), "typewriter".to_string()),
        ("short_gamma".to_string(), "typewriter".to_string()),
        ("long_alpha".to_string(), "documentary".to_string()),
        ("long_beta".to_string(), "documentary".to_string()),
        ("long_gamma".to_string(), "documentary".to_string()),
    ]);
    let compiled = compile_plan(&request).expect("plan");
    let phrases: Vec<&PlanItemV2> = compiled
        .plan
        .items
        .iter()
        .filter(|item| item.kind == "text_phrase" && item.template_id == "IMPORTANT_PHRASE")
        .collect();
    assert!(!phrases.is_empty(), "the fixture must produce phrase cards");
    for item in phrases {
        assert!(
            !item.motion_id.trim().is_empty(),
            "production phrase {} reached the renderer without a motion",
            item.id
        );
        let params = item
            .params
            .as_ref()
            .and_then(serde_json::Value::as_object)
            .unwrap_or_else(|| panic!("phrase {} has no params", item.id));
        if params
            .get("motion_origin")
            .and_then(serde_json::Value::as_str)
            != Some("auto")
        {
            continue;
        }
        assert_eq!(
            Some("phrase_selection_policy.v2"),
            params
                .get("motion_selection_policy")
                .and_then(serde_json::Value::as_str),
            "phrase {} has no policy version",
            item.id
        );
        assert_eq!(
            request
                .canvas
                .phrase_motion_families
                .get(&item.motion_id)
                .map(String::as_str),
            params
                .get("motion_family")
                .and_then(serde_json::Value::as_str),
            "phrase {} reports a family that is not the canonical one",
            item.id
        );
        assert!(
            params
                .get("motion_family_policy")
                .and_then(serde_json::Value::as_str)
                .is_some(),
            "phrase {} has no declared family policy",
            item.id
        );
        assert_eq!(
            Some("sha256:feedbeef:v1"),
            params
                .get("motion_catalog_digest")
                .and_then(serde_json::Value::as_str),
            "phrase {} does not record the catalog it was selected from",
            item.id
        );
    }
}

/// PHRASEMOT-05 acceptance: every short bucket must be exercised across 100
/// seeded plans, bucket-specific motions must actually be selected, and no
/// single id may monopolise the distribution.
#[test]
fn one_hundred_seeded_plans_exercise_every_short_bucket() {
    let mut request = request();
    let mut buckets = std::collections::BTreeMap::new();
    let mut families = std::collections::BTreeMap::new();
    for words in 1..=5 {
        let mut pool = Vec::new();
        for copy in 0..4 {
            let id = format!("w{words}_specific_{copy}");
            pool.push(id.clone());
            families.insert(
                id,
                if copy % 2 == 0 {
                    "web".to_string()
                } else {
                    "typewriter".to_string()
                },
            );
        }
        for copy in 0..2 {
            let id = format!("shared_{copy}");
            if !pool.contains(&id) {
                pool.push(id.clone());
            }
            families.insert(id, "documentary".to_string());
        }
        buckets.insert(words.to_string(), pool);
    }
    request.canvas.short_phrase_motions_by_word = buckets;
    request.canvas.phrase_motion_families = families;
    request.canvas.phrase_motion_family.clear();

    let mut counts: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
    let mut buckets_seen = std::collections::BTreeSet::new();
    let mut specific_seen = std::collections::BTreeSet::new();
    for index in 0..100 {
        request.plan.motion_seed = format!("hist-{index}");
        let mut items: Vec<PlanItemV2> = (1..=5)
            .map(|words| phrase_item(&format!("p{index}-{words}"), &"parola ".repeat(words), None))
            .collect();
        assign_short_phrase_motions(&mut items, &request, &mut motion_state())
            .expect("short phrase motions");
        for (position, item) in items.iter().enumerate() {
            let words = position + 1;
            assert_eq!(
                words,
                item.text.split_whitespace().count(),
                "the fixture must stay in its bucket"
            );
            buckets_seen.insert(words);
            *counts.entry(item.motion_id.clone()).or_default() += 1;
            if item.motion_id.starts_with(&format!("w{words}_")) {
                specific_seen.insert((words, item.motion_id.clone()));
            }
        }
    }

    assert_eq!(5, buckets_seen.len(), "a bucket was never exercised");
    for words in 1..=5 {
        assert!(
            specific_seen.iter().any(|(bucket, _)| *bucket == words),
            "bucket {words} never used a bucket-specific motion"
        );
    }
    let total: usize = counts.values().sum();
    assert_eq!(500, total);
    let ceiling = total / 2;
    let (top, top_count) = counts
        .iter()
        .max_by_key(|(_, count)| **count)
        .expect("draws");
    assert!(
        *top_count <= ceiling,
        "motion {top} took {top_count}/{total} draws: the shared pool monopolises the lane"
    );
    assert!(
        counts.len() >= 20,
        "only {} distinct motions across 500 draws",
        counts.len()
    );
}

/// PHRASEMOT-05: a motion that declares a longer minimum than the card has
/// frames can never render its entrance, so the short lane drops it before the
/// draw. A 48-frame card (2 s at 24 fps) cannot take a 60-frame reveal.
#[test]
fn short_lane_drops_a_motion_that_cannot_fit_the_card() {
    let mut request = request();
    request.canvas.short_phrase_motions_by_word = std::collections::BTreeMap::from([(
        "3".to_string(),
        vec![
            "needs_sixty_frames".to_string(),
            "adaptive_gesture".to_string(),
        ],
    )]);
    request.canvas.phrase_motion_families = std::collections::BTreeMap::from([
        ("needs_sixty_frames".to_string(), "web".to_string()),
        ("adaptive_gesture".to_string(), "typewriter".to_string()),
    ]);
    request.canvas.phrase_motion_duration_bounds = std::collections::BTreeMap::from([(
        "needs_sixty_frames".to_string(),
        crate::MotionDurationBoundsV2 {
            minimum_frames: 60,
            maximum_frames: 180,
        },
    )]);
    let mut item = phrase_item("short-card", "tre parole qui", None);
    item.start_us = 0;
    item.duration_us = 2_000_000;
    let mut items = vec![item];
    assign_short_phrase_motions(&mut items, &request, &mut motion_state()).expect("short motion");
    assert_eq!(
        items[0].motion_id, "adaptive_gesture",
        "a 60-frame entrance cannot animate a 48-frame card"
    );
}

/// The graceful half of the same rule: when every candidate declares a floor
/// the card cannot meet, the lane keeps its deterministic entrance instead of
/// leaving the phrase static.
#[test]
fn short_lane_keeps_an_entrance_when_no_motion_fits_the_card() {
    let mut request = request();
    request.canvas.short_phrase_motions_by_word = std::collections::BTreeMap::from([(
        "3".to_string(),
        vec!["needs_sixty_frames".to_string()],
    )]);
    request.canvas.phrase_motion_families =
        std::collections::BTreeMap::from([("needs_sixty_frames".to_string(), "web".to_string())]);
    request.canvas.phrase_motion_duration_bounds = std::collections::BTreeMap::from([(
        "needs_sixty_frames".to_string(),
        crate::MotionDurationBoundsV2 {
            minimum_frames: 60,
            maximum_frames: 180,
        },
    )]);
    let mut item = phrase_item("short-card", "tre parole qui", None);
    item.duration_us = 1_000_000;
    let mut items = vec![item];
    assign_short_phrase_motions(&mut items, &request, &mut motion_state()).expect("short motion");
    assert_eq!(
        items[0].motion_id, "needs_sixty_frames",
        "an empty compatible pool must not leave the phrase without an entrance"
    );
}

/// The long lane applies the same declared floor: a short card does not get a
/// 60-frame gesture just because the motion is long-copy capable.
#[test]
fn long_lane_drops_a_motion_that_cannot_fit_the_card() {
    let mut request = request();
    request.canvas.long_phrase_motions = vec![
        "needs_sixty_frames".to_string(),
        "adaptive_gesture".to_string(),
    ];
    request.canvas.phrase_motion_families = std::collections::BTreeMap::from([
        ("needs_sixty_frames".to_string(), "web".to_string()),
        ("adaptive_gesture".to_string(), "typewriter".to_string()),
    ]);
    request.canvas.phrase_motion_duration_bounds = std::collections::BTreeMap::from([(
        "needs_sixty_frames".to_string(),
        crate::MotionDurationBoundsV2 {
            minimum_frames: 60,
            maximum_frames: 180,
        },
    )]);
    let mut item = phrase_item(
        "long-card",
        "questa frase ha davvero molte parole in piu",
        None,
    );
    item.duration_us = 2_000_000;
    let mut items = vec![item];
    assign_long_phrase_motions(&mut items, &request, &mut motion_state()).expect("long motion");
    assert_eq!(items[0].motion_id, "adaptive_gesture");
}

/// The duration floor is applied before the family policy, so a strict request
/// never silently switches to another family's entrance.
#[test]
fn strict_family_fails_closed_when_its_only_motion_cannot_fit_the_card() {
    let mut request = request();
    request.canvas.short_phrase_motions_by_word = std::collections::BTreeMap::from([(
        "3".to_string(),
        vec![
            "needs_sixty_frames".to_string(),
            "adaptive_gesture".to_string(),
        ],
    )]);
    request.canvas.phrase_motion_families = std::collections::BTreeMap::from([
        ("needs_sixty_frames".to_string(), "web".to_string()),
        ("adaptive_gesture".to_string(), "typewriter".to_string()),
    ]);
    request.canvas.phrase_motion_family = "web".to_string();
    request.canvas.phrase_motion_family_policy = "strict".to_string();
    request.canvas.phrase_motion_duration_bounds = std::collections::BTreeMap::from([(
        "needs_sixty_frames".to_string(),
        crate::MotionDurationBoundsV2 {
            minimum_frames: 60,
            maximum_frames: 180,
        },
    )]);
    let mut item = phrase_item("strict-card", "tre parole qui", None);
    item.duration_us = 2_000_000;
    let mut items = vec![item];
    let error = assign_short_phrase_motions(&mut items, &request, &mut motion_state())
        .expect_err("strict family must not switch families for duration");
    assert!(
        format!("{error:?}").to_lowercase().contains("family"),
        "unexpected error: {error:?}"
    );
}

/// A malformed interval is rejected at the boundary, before any selection can
/// read it as a floor.
#[test]
fn canvas_rejects_an_inverted_duration_interval() {
    let mut request = request();
    request.canvas.phrase_motion_duration_bounds = std::collections::BTreeMap::from([(
        "bad".to_string(),
        crate::MotionDurationBoundsV2 {
            minimum_frames: 60,
            maximum_frames: 30,
        },
    )]);
    let error = request.validate().expect_err("inverted interval");
    assert!(
        format!("{error:?}").contains("minimum_frames"),
        "unexpected error: {error:?}"
    );
}
