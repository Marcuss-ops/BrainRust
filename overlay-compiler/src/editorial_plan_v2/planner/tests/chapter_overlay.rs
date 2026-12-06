// Chapter overlay adoption (ED-09/ED-10) on the planner boundary.
//
// An authored chapter title is editorial authorship: it opens its chapter at
// the named scene for the declared beat instead of being located in the
// spoken timing, and a `chapter_only` scene admits that card and nothing else.

fn chapter_request(chapter_only_scene_ids: &[&str], beat_ms: i64) -> EditorialPlanV2Request {
    let mut request = request();
    // A chapter card belongs to a body scene; the fixture scene starts as
    // `body`, which the shared boundary reads as protected fixed media.
    request.scenes[0].execution_mode = "generated".to_string();
    request.chapters = Some(super::super::request::ChapterManifestV2 {
        schema_version: "chapter_manifest.v1".to_string(),
        chapters: vec![super::super::request::ChapterV2 {
            title: "Parte seconda".to_string(),
            title_source: "authored".to_string(),
            chapter_number: 2,
            opening_scene_id: "scene-1".to_string(),
            ..Default::default()
        }],
        mode: "explicit".to_string(),
        style_family: "documentary".to_string(),
        duration_ms: beat_ms,
        chapter_only_scene_ids: chapter_only_scene_ids
            .iter()
            .map(|scene_id| (*scene_id).to_string())
            .collect(),
    });
    request
}

fn chapter_card(items: &[PlanItemV2]) -> Vec<&PlanItemV2> {
    items
        .iter()
        .filter(|item| {
            item.params
                .as_ref()
                .and_then(|params| params.get("editorial_role"))
                .and_then(serde_json::Value::as_str)
                == Some("chapter_title")
        })
        .collect()
}

#[test]
fn an_authored_chapter_title_opens_the_scene_with_the_declared_beat() {
    let request = chapter_request(&[], 1500);
    let compiled = compile_plan(&request).expect("plan");
    let cards = chapter_card(&compiled.plan.items);
    assert_eq!(cards.len(), 1, "one authored chapter, one card");
    let card = cards[0];
    assert_eq!(card.scene_id, "scene-1");
    assert_eq!(card.text, "Parte seconda");
    assert_eq!(card.start_us, 0, "the card opens the scene");
    assert_eq!(card.duration_us, 1_500_000, "the declared beat is honoured");
    // The authored title is not grounded in the narration: it must not be
    // treated as a transcript surface, and the extracted scene title yields.
    assert!(!request.scenes[0].text.contains(&card.text));
    assert_eq!(
        0,
        compiled
            .plan
            .items
            .iter()
            .filter(|item| {
                item.params
                    .as_ref()
                    .and_then(|params| params.get("editorial_role"))
                    .and_then(serde_json::Value::as_str)
                    == Some("scene_title")
            })
            .count(),
        "one title per scene: the authored card owns it"
    );
}

#[test]
fn the_declared_beat_never_outlives_its_scene() {
    let request = chapter_request(&[], 60_000);
    let compiled = compile_plan(&request).expect("plan");
    let card = chapter_card(&compiled.plan.items)[0];
    assert_eq!(card.duration_us, 2_000_000, "clamped to the scene window");
}

#[test]
fn a_chapter_only_scene_admits_the_chapter_and_nothing_else() {
    let request = chapter_request(&["scene-1"], 1500);
    let compiled = compile_plan(&request).expect("plan");
    assert!(
        !compiled.plan.items.is_empty(),
        "the chapter card survives the suppression"
    );
    for item in &compiled.plan.items {
        assert_eq!(item.scene_id, "scene-1");
        let role = item
            .params
            .as_ref()
            .and_then(|params| params.get("editorial_role"))
            .and_then(serde_json::Value::as_str);
        assert!(
            matches!(role, Some("chapter_title" | "chapter_bullet")),
            "scene item {:?} ({}) survived a chapter_only scene",
            item.text,
            item.kind
        );
    }
    assert!(
        compiled
            .plan
            .decisions
            .iter()
            .any(|decision| decision.reason_code == "CHAPTER_ONLY_SCENE"
                && decision.stage == "chapter_only"),
        "the dropped lanes are recorded with a typed reason: {:?}",
        compiled.plan.decisions
    );
}

#[test]
fn an_authored_chapter_title_opens_a_fixed_media_scene() {
    // The fixture scene starts as `body`, i.e. protected fixed media. An
    // authored chapter title is editorial authorship and still opens there;
    // only transcript-derived overlays are suppressed on that picture.
    let mut request = chapter_request(&[], 1500);
    request.scenes[0].execution_mode = "body".to_string();
    let compiled = compile_plan(&request).expect("plan");
    let cards = chapter_card(&compiled.plan.items);
    assert_eq!(cards.len(), 1, "a fixed-media chapter still opens its card");
    assert_eq!(cards[0].scene_id, "scene-1");
    assert_eq!(cards[0].text, "Parte seconda");
    assert_eq!(cards[0].duration_us, 1_500_000);
}

#[test]
fn a_chapter_only_fixed_media_scene_admits_its_chapter_card() {
    let mut request = chapter_request(&["scene-1"], 1500);
    request.scenes[0].execution_mode = "body".to_string();
    let compiled = compile_plan(&request).expect("plan");
    assert_eq!(chapter_card(&compiled.plan.items).len(), 1);
}

#[test]
fn a_chapter_manifest_without_an_authored_title_projects_no_card() {
    let mut request = request();
    request.chapters = Some(super::super::request::ChapterManifestV2 {
        schema_version: "chapter_manifest.v1".to_string(),
        chapters: vec![super::super::request::ChapterV2 {
            title: "Primo titolo".to_string(),
            title_source: "extractive_keyphrase".to_string(),
            opening_scene_id: "scene-1".to_string(),
            ..Default::default()
        }],
        mode: "auto".to_string(),
        ..Default::default()
    });
    let compiled = compile_plan(&request).expect("plan");
    assert!(
        chapter_card(&compiled.plan.items).is_empty(),
        "an extracted chapter title is not a card"
    );
}
