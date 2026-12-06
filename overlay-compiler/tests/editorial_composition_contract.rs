//! Corpus traversal for the editorial composition contract.
//!
//! The fixtures live in `contracts/editorial-composition-v1` at the workspace
//! root and are the same files PipelineGen validates and RenderingGen admits.
//! A standalone BrainRust checkout has no workspace corpus, so the test skips
//! there instead of inventing a second source of truth.

use std::path::PathBuf;

use overlay_compiler::editorial_composition::{capabilities::Catalog, decode};
use serde::Deserialize;

const CORPUS_DIR: &str = "contracts/editorial-composition-v1";

#[derive(Deserialize)]
struct Manifest {
    schema_version: String,
    capabilities: String,
    fixtures: Vec<Fixture>,
}

#[derive(Deserialize)]
struct Fixture {
    id: String,
    source: String,
    expect: String,
    #[serde(default)]
    lowered: String,
    #[serde(default)]
    layers: u64,
    #[serde(default)]
    code: String,
    #[serde(default)]
    error_contains: String,
}

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn load_corpus() -> Option<(PathBuf, Manifest, Catalog)> {
    let root = workspace_root();
    let manifest_path = root.join(CORPUS_DIR).join("manifest.json");
    let Ok(raw) = std::fs::read(&manifest_path) else {
        eprintln!("skip: {} is not available", manifest_path.display());
        return None;
    };
    let manifest: Manifest =
        serde_json::from_slice(&raw).expect("decode editorial corpus manifest");
    let catalog_raw =
        std::fs::read(root.join(&manifest.capabilities)).expect("read capability catalog");
    let catalog = Catalog::parse(&catalog_raw).expect("parse capability catalog");
    Some((root, manifest, catalog))
}

#[test]
fn corpus_declares_every_verdict() {
    let Some((_, manifest, catalog)) = load_corpus() else {
        return;
    };
    assert_eq!(manifest.schema_version, "editorial-composition-corpus.v1");
    assert!(
        manifest.fixtures.len() >= 12,
        "corpus has {} fixtures, need at least 12",
        manifest.fixtures.len()
    );
    assert!(
        catalog.len() >= 8,
        "catalog declares {} motions",
        catalog.len()
    );

    let mut ids = std::collections::BTreeSet::new();
    let mut rejected = 0;
    for fixture in &manifest.fixtures {
        assert!(
            ids.insert(fixture.id.clone()),
            "duplicate fixture {}",
            fixture.id
        );
        match fixture.expect.as_str() {
            "compiled" => {
                assert!(
                    !fixture.lowered.is_empty(),
                    "{} misses lowered bytes",
                    fixture.id
                );
                assert!(fixture.layers > 0, "{} misses a layer count", fixture.id);
            }
            "rejected" => {
                rejected += 1;
                assert!(!fixture.code.is_empty(), "{} misses a code", fixture.id);
                assert!(
                    !fixture.error_contains.is_empty(),
                    "{} misses a message fragment",
                    fixture.id
                );
            }
            other => panic!("{} has unknown expectation {other}", fixture.id),
        }
    }
    assert!(rejected >= 5, "corpus has {rejected} rejected fixtures");
}

#[test]
fn corpus_verdicts_match_the_planner_contract() {
    let Some((root, manifest, catalog)) = load_corpus() else {
        return;
    };
    for fixture in &manifest.fixtures {
        let raw = std::fs::read(root.join(&fixture.source))
            .unwrap_or_else(|error| panic!("read {}: {error}", fixture.source));
        match fixture.expect.as_str() {
            "rejected" => {
                let composition = decode(&raw);
                let error = match composition {
                    Ok(composition) => composition
                        .validate(&catalog)
                        .expect_err("composition validated, want a rejection"),
                    Err(error) => error,
                };
                assert_eq!(error.code, fixture.code, "{}: {error}", fixture.id);
                assert!(
                    error.to_string().contains(&fixture.error_contains),
                    "{}: {error} does not contain {:?}",
                    fixture.id,
                    fixture.error_contains
                );
            }
            "compiled" => {
                let composition =
                    decode(&raw).unwrap_or_else(|error| panic!("{}: {error}", fixture.id));
                composition
                    .validate(&catalog)
                    .unwrap_or_else(|error| panic!("{}: {error}", fixture.id));
                let lowered = root.join(&fixture.lowered);
                assert!(
                    lowered.is_file(),
                    "{} misses {}",
                    fixture.id,
                    fixture.lowered
                );
            }
            other => panic!("{} has unknown expectation {other}", fixture.id),
        }
    }
}

/// The chain verdict is declared by the catalog, not by the motion id prefix.
/// Both motions below share the `short_phrase_` prefix and disagree, which is
/// exactly what an id-prefix rule cannot say.
#[test]
fn chain_admission_is_a_declared_capability() {
    let Some((_, _, catalog)) = load_corpus() else {
        return;
    };
    assert!(catalog
        .lookup("short_phrase_editorial_focus_resolve")
        .is_some());
    assert!(catalog.chain_capable("short_phrase_editorial_focus_resolve"));
    // Adjacent short important phrases must fuse into one linked overlay, so
    // the burst recipe is a declared chain member alongside the editorial one.
    assert!(catalog.chain_capable("short_phrase_burst"));
    assert!(!catalog.chain_capable("short_phrase_editorial_claude_terminal_focus"));
    assert!(!catalog.chain_capable("a_motion_nobody_declared"));
    assert!(!catalog.hold_capable("short_phrase_editorial_focus_resolve", 9_000_001));
    assert!(catalog.hold_capable("short_phrase_editorial_focus_resolve", 9_000_000));
}

#[test]
fn strict_decode_rejects_unknown_fields_and_kinds() {
    let unknown_field = br#"{
      "schema_version": "editorial_composition.v1",
      "composition_id": "comp", "scene_id": "scene",
      "window": {"start_us": 0, "duration_us": 1000000},
      "members": [],
      "future_contract_field": true
    }"#;
    let error = decode(unknown_field).expect_err("unknown top-level field must be rejected");
    assert_eq!(error.code, "unknown_field");

    let unknown_kind = br#"{
      "schema_version": "editorial_composition.v1",
      "composition_id": "comp", "scene_id": "scene",
      "window": {"start_us": 0, "duration_us": 1000000},
      "members": [{"member_id":"x","kind":"hologram","start_us":0,"duration_us":100000}]
    }"#;
    let error = decode(unknown_kind).expect_err("unknown member kind must be rejected");
    assert_eq!(error.code, "unsupported_member_kind");

    let unknown_member_field = br#"{
      "schema_version": "editorial_composition.v1",
      "composition_id": "comp", "scene_id": "scene",
      "window": {"start_us": 0, "duration_us": 1000000},
      "members": [{"member_id":"p","kind":"phrase","start_us":0,"duration_us":100000,"text":"x","lane":"short","future":true}]
    }"#;
    let error = decode(unknown_member_field).expect_err("unknown member field must be rejected");
    assert_eq!(error.code, "unknown_field");
}

#[test]
fn unsupported_schema_is_rejected_before_any_rule() {
    let raw = br#"{
      "schema_version": "editorial_composition.v2",
      "composition_id": "comp", "scene_id": "scene",
      "window": {"start_us": 0, "duration_us": 1000000},
      "members": []
    }"#;
    let error = decode(raw).expect_err("unknown schema must be rejected");
    assert_eq!(error.code, "unsupported_schema");
}
