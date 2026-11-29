//! BR-AUDIT-26: the versioned primitive equivalence matrix.
//!
//! Eleven language profiles across the primitives that had more than one
//! implementation. Identical copies were retired into `semantic_core::text`;
//! the remaining differences are intentional rules (documented in
//! `docs/tickets/audit-2026-11-29/PRIMITIVE-MATRIX.md`) and are pinned here so
//! a future "cleanup" cannot merge them by name.

use semantic_core::text::{ranges_overlap, word_count};

/// One representative sample per supported language profile. They deliberately
/// include punctuation, digits, dates, an apostrophe and non-Latin scripts.
const SAMPLES: [(&str, &str); 11] = [
    (
        "it",
        "Il ministro ha visitato Milano il 3 marzo 2024. Poi è partito per Roma!",
    ),
    (
        "en",
        "The minister visited Milan on 3 March 2024. Then he left for Rome!",
    ),
    (
        "de",
        "Der Minister besuchte Mailand am 3. März 2024. Danach reiste er nach Rom!",
    ),
    (
        "fr",
        "Le ministre a visité Milan le 3 mars 2024. Puis il est parti pour Rome !",
    ),
    (
        "es",
        "El ministro visitó Milán el 3 de marzo de 2024. Después partió hacia Roma.",
    ),
    (
        "pt",
        "O ministro visitou Milão em 3 de março de 2024. Depois partiu para Roma.",
    ),
    (
        "pl",
        "Minister odwiedził Mediolan 3 marca 2024. Następnie wyjechał do Rzymu.",
    ),
    (
        "ru",
        "Министр посетил Милан 3 марта 2024 года. Затем он уехал в Рим.",
    ),
    (
        "id",
        "Menteri mengunjungi Milan pada 3 Maret 2024. Lalu ia berangkat ke Roma.",
    ),
    (
        "ja",
        "大臣は2024年3月3日にミラノを訪れた。その後ローマへ出発した。",
    ),
    ("zh", "部长于2024年3月3日访问了米兰。随后他前往罗马。"),
];

#[test]
fn canonical_word_count_is_one_definition_for_all_eleven_languages() {
    for (language, sample) in SAMPLES {
        assert_eq!(
            word_count(sample),
            sample.split_whitespace().count(),
            "{language}"
        );
    }
    assert_eq!(word_count(""), 0);
    assert_eq!(word_count("   \t\n"), 0);
    assert_eq!(
        word_count("a\u{00a0}b"),
        2,
        "a Unicode space separates words"
    );
}

#[test]
fn canonical_sentence_spans_are_ordered_and_cover_every_language() {
    for (language, sample) in SAMPLES {
        let spans = semantic_core::sentences::split_sentences(sample, language, None);
        assert!(!spans.is_empty(), "{language}: no sentence");
        let mut previous_end = 0usize;
        for span in &spans {
            assert!(
                span.start_byte >= previous_end,
                "{language}: overlapping sentence spans"
            );
            assert!(span.end_byte > span.start_byte, "{language}: empty span");
            assert!(
                span.end_byte <= sample.len(),
                "{language}: span past the input"
            );
            assert!(
                sample.is_char_boundary(span.start_byte) && sample.is_char_boundary(span.end_byte),
                "{language}: span splits a character"
            );
            previous_end = span.end_byte;
        }
    }
}

#[test]
fn the_phrase_impact_adapter_projects_the_canonical_spans() {
    for (language, sample) in SAMPLES {
        let segments = semantic_core::phrase_impact::split_sentences(sample, language);
        assert!(!segments.is_empty(), "{language}: no segment");
        for segment in segments {
            assert_eq!(
                sample.get(segment.start_byte..segment.end_byte),
                Some(segment.text.as_str()),
                "{language}: adapter text and offsets disagree"
            );
        }
    }
}

#[test]
fn half_open_interval_overlap_has_one_implementation() {
    assert!(ranges_overlap(0, 5, 4, 9));
    assert!(ranges_overlap(4, 9, 0, 5));
    assert!(!ranges_overlap(0, 5, 5, 9), "touching edges do not overlap");
    assert!(!ranges_overlap(5, 9, 0, 5));
    assert!(!ranges_overlap(0, 5, 0, 0), "empty ranges never overlap");
}

/// The copy that was actually identical (`split_whitespace().count()`) must not
/// reappear outside its one owner. Adapters that delegate are allowed.
#[test]
fn no_second_word_count_implementation_reappears_in_the_workspace() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("workspace root");
    let mut duplicates = Vec::new();
    for crate_dir in [
        "semantic-core",
        "semantic-engine",
        "overlay-compiler",
        "visualner",
        "script-qa",
        "pipelinegen-muscles",
        "mediasampler",
    ] {
        collect_rs(&root.join(crate_dir).join("src"), &mut |path, text| {
            if path.ends_with("semantic-core/src/text.rs") {
                return;
            }
            if text.contains("fn word_count(") && text.contains("split_whitespace().count()") {
                duplicates.push(path.to_path_buf());
            }
        });
    }
    assert!(
        duplicates.is_empty(),
        "a second word_count implementation reappeared: {duplicates:?}"
    );
}

fn collect_rs(dir: &std::path::Path, visit: &mut impl FnMut(&std::path::Path, &str)) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_rs(&path, visit);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            if let Ok(text) = std::fs::read_to_string(&path) {
                visit(&path, &text);
            }
        }
    }
}
