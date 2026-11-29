//! Chapter overlay adoption (ED-09/ED-10): the producer's `chapter_overlay`
//! decides the mode, the authored titles and the scenes a chapter owns alone.
//!
//! Every test runs the production segmentation path over verified scene
//! identities, so the assertion is about the manifest the runtime consumes and
//! not about a helper.

use super::super::*;
use super::common::*;

fn overlay(mode: &str, grounding: &str, titles: Vec<ChapterOverlayTitle>) -> ChapterOverlay {
    ChapterOverlay {
        mode: mode.into(),
        style_family: "documentary".into(),
        duration_ms: 3500,
        grounding: grounding.into(),
        titles,
    }
}

fn authored_title(scene_id: &str, title: &str, chapter_number: usize) -> ChapterOverlayTitle {
    ChapterOverlayTitle {
        scene_id: scene_id.into(),
        title: title.into(),
        chapter_number,
        scene_index: None,
    }
}

/// Four sentences per scene, so the chapter spans and the scene spans are
/// different partitions of the same transcript.
fn overlay_fixture() -> (Request, Vec<SceneInput>) {
    let sentences = generated_chapter_sentences(12);
    let mut inputs = Vec::new();
    for (index, chunk) in sentences.chunks(4).enumerate() {
        inputs.push(SceneInput {
            scene_id: format!("scene_{index:02}"),
            text: chunk.join(" "),
            topic: None,
            start_byte: None,
            end_byte: None,
        });
    }
    (lexical_chapter_request(&sentences), inputs)
}

#[test]
fn an_authored_title_replaces_the_extraction_and_is_not_verbatim_grounded() {
    let (request, inputs) = overlay_fixture();
    let authored = "Parte seconda: il crollo";
    let options = ChapterOptions {
        overlay: Some(overlay(
            CHAPTER_MODE_EXPLICIT,
            CHAPTER_GROUNDING_AUTHORED,
            vec![authored_title("scene_01", authored, 1)],
        )),
        ..chapter_test_options()
    };
    let doc = run_with_scene_inputs(request.clone(), &inputs, &options).unwrap();

    // The authored sentence never appears in the transcript, so a verbatim
    // rule could not have produced it.
    assert!(!request.transcript.contains(authored));
    assert_eq!(doc.chapter_manifest.mode, CHAPTER_MODE_EXPLICIT);
    assert_eq!(doc.chapter_manifest.duration_ms, 3500);
    assert_eq!(doc.chapter_manifest.style_family, "documentary");
    let authored_chapters: Vec<&Chapter> = doc
        .chapter_manifest
        .chapters
        .iter()
        .filter(|chapter| chapter.title_source == "authored")
        .collect();
    assert_eq!(authored_chapters.len(), 1);
    assert_eq!(authored_chapters[0].title, authored);
    // The title belongs to the chapter that opens on its scene.
    let scene_01_start = doc
        .chapter_manifest
        .chapters
        .iter()
        .find(|chapter| chapter.title_source == "authored")
        .map(|chapter| chapter.start_sentence)
        .unwrap();
    let baseline = run_with_scene_inputs(request, &inputs, &chapter_test_options()).unwrap();
    assert!(
        baseline
            .chapter_manifest
            .chapters
            .iter()
            .any(|chapter| chapter.start_sentence <= scene_01_start
                && chapter.end_sentence > scene_01_start),
        "the authored chapter must exist in the automatic partition too"
    );
    assert!(
        baseline
            .chapter_manifest
            .chapters
            .iter()
            .all(|chapter| chapter.title_source != "authored"),
        "only the producer authors a title"
    );
}

#[test]
fn a_title_for_an_unknown_scene_never_invents_a_chapter() {
    let (request, inputs) = overlay_fixture();
    let options = ChapterOptions {
        overlay: Some(overlay(
            CHAPTER_MODE_EXPLICIT,
            CHAPTER_GROUNDING_AUTHORED,
            vec![authored_title("scene_missing", "Titolo orfano", 1)],
        )),
        ..chapter_test_options()
    };
    let doc = run_with_scene_inputs(request, &inputs, &options).unwrap();
    assert!(doc
        .chapter_manifest
        .chapters
        .iter()
        .all(|chapter| chapter.title_source != "authored"));
}

#[test]
fn chapter_mode_off_emits_no_chapter_layer() {
    let (request, inputs) = overlay_fixture();
    let options = ChapterOptions {
        overlay: Some(ChapterOverlay {
            mode: CHAPTER_MODE_OFF.into(),
            ..ChapterOverlay::default()
        }),
        ..chapter_test_options()
    };
    let doc = run_with_scene_inputs(request, &inputs, &options).unwrap();
    assert!(doc.chapter_manifest.chapters.is_empty());
    assert_eq!(doc.chapter_manifest.mode, CHAPTER_MODE_OFF);
    assert!(
        !doc.bullet_points.is_empty(),
        "the rest of the product stays"
    );
}

#[test]
fn chapter_only_names_the_scenes_that_admit_nothing_else() {
    let (request, inputs) = overlay_fixture();
    let options = ChapterOptions {
        overlay: Some(overlay(
            CHAPTER_MODE_ONLY,
            CHAPTER_GROUNDING_AUTHORED,
            vec![
                authored_title("scene_02", "Epilogo", 2),
                authored_title("scene_00", "Apertura", 1),
            ],
        )),
        ..chapter_test_options()
    };
    let doc = run_with_scene_inputs(request, &inputs, &options).unwrap();
    assert_eq!(
        doc.chapter_manifest.chapter_only_scene_ids,
        vec!["scene_00".to_string(), "scene_02".to_string()]
    );
}

#[test]
fn an_invalid_chapter_policy_fails_closed() {
    let (request, inputs) = overlay_fixture();
    let cases = vec![
        ChapterOverlay {
            mode: "slideshow".into(),
            ..ChapterOverlay::default()
        },
        overlay(CHAPTER_MODE_AUTO, CHAPTER_GROUNDING_AUTHORED, Vec::new()),
        overlay(
            CHAPTER_MODE_EXPLICIT,
            CHAPTER_GROUNDING_AUTHORED,
            vec![
                authored_title("scene_00", "Uno", 1),
                authored_title("scene_01", "Due", 1),
            ],
        ),
        overlay(
            CHAPTER_MODE_EXPLICIT,
            CHAPTER_GROUNDING_AUTHORED,
            Vec::new(),
        ),
        ChapterOverlay {
            mode: CHAPTER_MODE_AUTO.into(),
            grounding: CHAPTER_GROUNDING_TRANSCRIPT.into(),
            duration_ms: 0,
            ..ChapterOverlay::default()
        },
    ];
    for case in cases {
        let options = ChapterOptions {
            overlay: Some(case.clone()),
            ..chapter_test_options()
        };
        assert!(
            run_with_scene_inputs(request.clone(), &inputs, &options).is_err(),
            "policy {case:?} must be rejected"
        );
    }
}

#[test]
fn an_authored_title_opens_the_chapter_at_a_later_scene() {
    // The automatic minimum keeps this transcript in one chapter that opens on
    // scene_00; the authored title on scene_01 must still define the boundary,
    // otherwise the card would land on the wrong scene.
    let sentences = generated_chapter_sentences(4);
    let mut inputs = Vec::new();
    for (index, chunk) in sentences.chunks(2).enumerate() {
        inputs.push(SceneInput {
            scene_id: format!("scene_{index:02}"),
            text: chunk.join(" "),
            topic: None,
            start_byte: None,
            end_byte: None,
        });
    }
    let request = lexical_chapter_request(&sentences);
    let authored = "Parte seconda: la rinascita";
    let options = ChapterOptions {
        overlay: Some(overlay(
            CHAPTER_MODE_EXPLICIT,
            CHAPTER_GROUNDING_AUTHORED,
            vec![authored_title("scene_01", authored, 1)],
        )),
        ..chapter_test_options()
    };
    let doc = run_with_scene_inputs(request, &inputs, &options).unwrap();
    assert_eq!(
        doc.chapter_manifest.chapters.len(),
        1,
        "one authored title, one chapter"
    );
    let chapter = &doc.chapter_manifest.chapters[0];
    assert_eq!(chapter.opening_scene_id.as_deref(), Some("scene_01"));
    assert_eq!(chapter.start_sentence, 2);
    assert_eq!(chapter.title_source, "authored");
    assert_eq!(chapter.title, authored);
}
