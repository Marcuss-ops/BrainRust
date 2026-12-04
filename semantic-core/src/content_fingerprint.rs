//! Content fingerprint of every embedded lexicon asset.
//!
//! The persistent worker cache outlives a process, so its key cannot trust the
//! hand-written version labels in [`AnalyzerVersions`](crate::AnalyzerVersions):
//! a lexicon edit that changes behaviour without a label bump would let a new
//! build serve a manifest produced by the old data. This module hashes the
//! bytes that are actually compiled into the binary, so any content change
//! moves the key.
//!
//! The list below mirrors the `include_str!` assets used by `lexicon`,
//! `entity_linker` and the generated packs. It is intentionally explicit: a
//! path that moves fails to compile instead of silently dropping out of the
//! fingerprint.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use sha2::{Digest, Sha256};

use crate::text::lowercase_hex;

/// SHA-256 over a deterministic set of named assets.
///
/// Each entry contributes its name, its length and its bytes, and the entries
/// are sorted by name, so the result does not depend on insertion order.
pub fn hash_assets<'a, I>(assets: I) -> String
where
    I: IntoIterator<Item = (&'a str, &'a [u8])>,
{
    let mut entries: Vec<(&str, &[u8])> = assets.into_iter().collect();
    entries.sort_by_key(|(name, _)| *name);
    let mut hasher = Sha256::new();
    for (name, bytes) in entries {
        hasher.update(name.as_bytes());
        hasher.update(b"\0");
        hasher.update((bytes.len() as u64).to_le_bytes());
        hasher.update(bytes);
    }
    lowercase_hex(&hasher.finalize())
}

/// SHA-256 over the relative names and bytes of every file under `root`.
///
/// `domain` separates consumers that share the traversal but must not share an
/// identity (the semantic lexicon override and the GLiNER model directory, for
/// example). Names are sorted and normalized to `/`, so the digest is
/// independent of insertion order and of the deployment path.
///
/// Directory, metadata and file read failures are hashed explicitly instead of
/// being skipped: an unreadable directory must not fingerprint like an empty
/// one, or two broken deployments could reuse each other's cached analysis.
/// The error strings contain only the relative path, never the absolute root.
pub fn directory_fingerprint(root: &Path, domain: &[u8]) -> String {
    fn collect(
        root: &Path,
        dir: &Path,
        files: &mut Vec<(String, PathBuf)>,
        errors: &mut Vec<String>,
    ) {
        let relative_dir = dir
            .strip_prefix(root)
            .unwrap_or(dir)
            .to_string_lossy()
            .replace('\\', "/");
        let entries = match std::fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(error) => {
                errors.push(format!("dir:{relative_dir}:{error}"));
                return;
            }
        };
        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => {
                    errors.push(format!("entry:{relative_dir}:{error}"));
                    continue;
                }
            };
            let path = entry.path();
            let relative = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            let metadata = match entry.metadata() {
                Ok(metadata) => metadata,
                Err(error) => {
                    errors.push(format!("metadata:{relative}:{error}"));
                    continue;
                }
            };
            if metadata.is_dir() {
                collect(root, &path, files, errors);
            } else if metadata.is_file() {
                files.push((relative, path));
            } else {
                errors.push(format!("unsupported:{relative}"));
            }
        }
    }

    let mut files = Vec::new();
    let mut errors = Vec::new();
    collect(root, root, &mut files, &mut errors);
    files.sort_by(|left, right| left.0.cmp(&right.0));
    errors.sort();
    let mut hasher = Sha256::new();
    hasher.update(domain);
    for (name, path) in files {
        hasher.update(name.as_bytes());
        hasher.update([0u8]);
        match std::fs::read(&path) {
            Ok(bytes) => {
                hasher.update((bytes.len() as u64).to_le_bytes());
                hasher.update(&bytes);
            }
            Err(error) => {
                hasher.update(b"error");
                hasher.update(error.to_string().as_bytes());
            }
        }
    }
    for error in errors {
        hasher.update(b"error");
        hasher.update(error.as_bytes());
    }
    lowercase_hex(&hasher.finalize())
}

/// Fingerprint of the assets compiled into this build.
pub fn embedded_content_fingerprint() -> &'static str {
    static FINGERPRINT: OnceLock<String> = OnceLock::new();
    FINGERPRINT
        .get_or_init(|| {
            let assets = embedded_assets();
            hash_assets(
                assets
                    .iter()
                    .map(|(name, body)| (name.as_str(), body.as_bytes())),
            )
        })
        .as_str()
}

/// Every embedded asset that can change an analysis result, with its build
/// path. Public so a test (or a diagnostic command) can hash a modified copy
/// and prove the fingerprint is content-derived.
pub fn embedded_assets() -> Vec<(String, &'static str)> {
    let mut assets: Vec<(String, &'static str)> = vec![
        (
            "lexicon/entity_gazetteer.json".to_string(),
            include_str!("../../lexicon/entity_gazetteer.json"),
        ),
        (
            "lexicon/entity_gazetteer_delta.json".to_string(),
            include_str!("../../lexicon/entity_gazetteer_delta.json"),
        ),
        (
            "lexicon/place_inflections.json".to_string(),
            include_str!("../../lexicon/place_inflections.json"),
        ),
        (
            "lexicon/months.json".to_string(),
            include_str!("../../lexicon/months.json"),
        ),
        (
            "lexicon/stopwords.json".to_string(),
            include_str!("../../lexicon/stopwords.json"),
        ),
        (
            "lexicon/object_vocabulary.json".to_string(),
            include_str!("../../lexicon/object_vocabulary.json"),
        ),
        (
            "lexicon/entity_type_terms.json".to_string(),
            include_str!("../../lexicon/entity_type_terms.json"),
        ),
        (
            "lexicon/orthography.json".to_string(),
            include_str!("../../lexicon/orthography.json"),
        ),
        (
            "lexicon/language_profiles.json".to_string(),
            include_str!("../../lexicon/language_profiles.json"),
        ),
        (
            "lexicon/ordered_steps.json".to_string(),
            include_str!("../../lexicon/ordered_steps.json"),
        ),
        (
            "lexicon/scale_words.json".to_string(),
            include_str!("../../lexicon/scale_words.json"),
        ),
        (
            "lexicon/number_words.json".to_string(),
            include_str!("../../lexicon/number_words.json"),
        ),
        (
            "lexicon/units.json".to_string(),
            include_str!("../../lexicon/units.json"),
        ),
        (
            "lexicon/chart_cues.json".to_string(),
            include_str!("../../lexicon/chart_cues.json"),
        ),
        (
            "lexicon/relative_time.json".to_string(),
            include_str!("../../lexicon/relative_time.json"),
        ),
        (
            "lexicon/location_cues.json".to_string(),
            include_str!("../../lexicon/location_cues.json"),
        ),
        (
            "lexicon/process_phases.json".to_string(),
            include_str!("../../lexicon/process_phases.json"),
        ),
        (
            "lexicon/facility_facts.json".to_string(),
            include_str!("../../lexicon/facility_facts.json"),
        ),
        (
            "lexicon/attribute_predicates.json".to_string(),
            include_str!("../../lexicon/attribute_predicates.json"),
        ),
        (
            "lexicon/intro_agenda.json".to_string(),
            include_str!("../../lexicon/intro_agenda.json"),
        ),
        (
            "lexicon/discourse_cues.json".to_string(),
            include_str!("../../lexicon/discourse_cues.json"),
        ),
        (
            "lexicon/discourse_reference_terms_v1.json".to_string(),
            include_str!("../../lexicon/discourse_reference_terms_v1.json"),
        ),
        (
            "lexicon/relation_cues.json".to_string(),
            include_str!("../../lexicon/relation_cues.json"),
        ),
        (
            "lexicon/entity_index_v1.json".to_string(),
            include_str!("../../lexicon/entity_index_v1.json"),
        ),
        (
            "lexicon/link_weights_v1.json".to_string(),
            include_str!("../../lexicon/link_weights_v1.json"),
        ),
        (
            "lexicon/type_cues.json".to_string(),
            include_str!("../../lexicon/type_cues.json"),
        ),
        (
            "lexicon/roles/en.json".to_string(),
            include_str!("../../lexicon/roles/en.json"),
        ),
        (
            "lexicon/roles/it.json".to_string(),
            include_str!("../../lexicon/roles/it.json"),
        ),
        (
            "lexicon/roles/es.json".to_string(),
            include_str!("../../lexicon/roles/es.json"),
        ),
        (
            "lexicon/roles/de.json".to_string(),
            include_str!("../../lexicon/roles/de.json"),
        ),
        (
            "lexicon/roles/fr.json".to_string(),
            include_str!("../../lexicon/roles/fr.json"),
        ),
        (
            "lexicon/roles/id.json".to_string(),
            include_str!("../../lexicon/roles/id.json"),
        ),
        (
            "lexicon/roles/nl.json".to_string(),
            include_str!("../../lexicon/roles/nl.json"),
        ),
        (
            "lexicon/roles/pl.json".to_string(),
            include_str!("../../lexicon/roles/pl.json"),
        ),
        (
            "lexicon/roles/pt.json".to_string(),
            include_str!("../../lexicon/roles/pt.json"),
        ),
        (
            "lexicon/roles/ru.json".to_string(),
            include_str!("../../lexicon/roles/ru.json"),
        ),
        (
            "lexicon/roles/tr.json".to_string(),
            include_str!("../../lexicon/roles/tr.json"),
        ),
        (
            "lexicon/events/en.json".to_string(),
            include_str!("../../lexicon/events/en.json"),
        ),
        (
            "lexicon/events/it.json".to_string(),
            include_str!("../../lexicon/events/it.json"),
        ),
        (
            "lexicon/events/es.json".to_string(),
            include_str!("../../lexicon/events/es.json"),
        ),
        (
            "lexicon/events/fr.json".to_string(),
            include_str!("../../lexicon/events/fr.json"),
        ),
        (
            "lexicon/events/pt.json".to_string(),
            include_str!("../../lexicon/events/pt.json"),
        ),
        (
            "lexicon/events/de.json".to_string(),
            include_str!("../../lexicon/events/de.json"),
        ),
        (
            "lexicon/events/nl.json".to_string(),
            include_str!("../../lexicon/events/nl.json"),
        ),
        (
            "lexicon/events/id.json".to_string(),
            include_str!("../../lexicon/events/id.json"),
        ),
        (
            "lexicon/events/pl.json".to_string(),
            include_str!("../../lexicon/events/pl.json"),
        ),
        (
            "lexicon/events/ru.json".to_string(),
            include_str!("../../lexicon/events/ru.json"),
        ),
        (
            "lexicon/events/tr.json".to_string(),
            include_str!("../../lexicon/events/tr.json"),
        ),
        (
            "lexicon/place_index_v1.json".to_string(),
            include_str!("../../lexicon/place_index_v1.json"),
        ),
        (
            "lexicon/place_index_us_v1.json".to_string(),
            include_str!("../../lexicon/place_index_us_v1.json"),
        ),
        (
            "lexicon/place_roles.json".to_string(),
            include_str!("../../lexicon/place_roles.json"),
        ),
        (
            "lexicon/languages/de/pronouns.json".to_string(),
            include_str!("../../lexicon/languages/de/pronouns.json"),
        ),
        (
            "lexicon/languages/en/pronouns.json".to_string(),
            include_str!("../../lexicon/languages/en/pronouns.json"),
        ),
        (
            "lexicon/languages/es/pronouns.json".to_string(),
            include_str!("../../lexicon/languages/es/pronouns.json"),
        ),
        (
            "lexicon/languages/fr/pronouns.json".to_string(),
            include_str!("../../lexicon/languages/fr/pronouns.json"),
        ),
        (
            "lexicon/languages/id/pronouns.json".to_string(),
            include_str!("../../lexicon/languages/id/pronouns.json"),
        ),
        (
            "lexicon/languages/it/pronouns.json".to_string(),
            include_str!("../../lexicon/languages/it/pronouns.json"),
        ),
        (
            "lexicon/languages/nl/pronouns.json".to_string(),
            include_str!("../../lexicon/languages/nl/pronouns.json"),
        ),
        (
            "lexicon/languages/pl/pronouns.json".to_string(),
            include_str!("../../lexicon/languages/pl/pronouns.json"),
        ),
        (
            "lexicon/languages/pt/pronouns.json".to_string(),
            include_str!("../../lexicon/languages/pt/pronouns.json"),
        ),
        (
            "lexicon/languages/ru/pronouns.json".to_string(),
            include_str!("../../lexicon/languages/ru/pronouns.json"),
        ),
        (
            "lexicon/languages/tr/pronouns.json".to_string(),
            include_str!("../../lexicon/languages/tr/pronouns.json"),
        ),
        (
            "lexicon/family_relations.json".to_string(),
            include_str!("../../lexicon/family_relations.json"),
        ),
        (
            "lexicon/given_names.json".to_string(),
            include_str!("../../lexicon/given_names.json"),
        ),
        (
            "lexicon/place_kind_cues.json".to_string(),
            include_str!("../../lexicon/place_kind_cues.json"),
        ),
        (
            "lexicon/route_cues.json".to_string(),
            include_str!("../../lexicon/route_cues.json"),
        ),
        // The legal pack index decides which domain packs load and is parsed at
        // startup, so it is a compiled asset like the packs themselves.
        (
            "lexicon/legal/index.json".to_string(),
            include_str!("../../lexicon/legal/index.json"),
        ),
    ];
    assets.push((
        "lexicon/units/index.json".to_string(),
        include_str!("../../lexicon/units/index.json"),
    ));
    assets.extend([
        (
            "lexicon/units/de.json".to_string(),
            include_str!("../../lexicon/units/de.json"),
        ),
        (
            "lexicon/units/en.json".to_string(),
            include_str!("../../lexicon/units/en.json"),
        ),
        (
            "lexicon/units/es.json".to_string(),
            include_str!("../../lexicon/units/es.json"),
        ),
        (
            "lexicon/units/fr.json".to_string(),
            include_str!("../../lexicon/units/fr.json"),
        ),
        (
            "lexicon/units/id.json".to_string(),
            include_str!("../../lexicon/units/id.json"),
        ),
        (
            "lexicon/units/it.json".to_string(),
            include_str!("../../lexicon/units/it.json"),
        ),
        (
            "lexicon/units/nl.json".to_string(),
            include_str!("../../lexicon/units/nl.json"),
        ),
        (
            "lexicon/units/pl.json".to_string(),
            include_str!("../../lexicon/units/pl.json"),
        ),
        (
            "lexicon/units/pt.json".to_string(),
            include_str!("../../lexicon/units/pt.json"),
        ),
        (
            "lexicon/units/ru.json".to_string(),
            include_str!("../../lexicon/units/ru.json"),
        ),
        (
            "lexicon/units/tr.json".to_string(),
            include_str!("../../lexicon/units/tr.json"),
        ),
    ]);
    for (language, body) in crate::generated_language_packs::PACKS {
        assets.push((format!("lexicon/packs/{language}.json"), body));
    }
    for (language, body) in crate::generated_language_profiles::PROFILES {
        assets.push((format!("lexicon/profiles/{language}.json"), body));
    }
    for (language, body) in crate::generated_legal_packs::LEGAL_PACKS {
        assets.push((format!("lexicon/legal/{language}.json"), body));
    }
    assets
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fingerprint_is_a_stable_sha256() {
        let first = embedded_content_fingerprint();
        let second = embedded_content_fingerprint();
        assert_eq!(first, second, "the fingerprint is computed once");
        assert_eq!(first.len(), 64);
        assert!(first.bytes().all(|byte| byte.is_ascii_hexdigit()));
    }

    #[test]
    fn changing_one_byte_of_an_asset_changes_the_fingerprint() {
        let assets: Vec<(String, Vec<u8>)> = embedded_assets()
            .into_iter()
            .map(|(name, body)| (name, body.as_bytes().to_vec()))
            .collect();
        let baseline = hash_assets(
            assets
                .iter()
                .map(|(name, body)| (name.as_str(), body.as_slice())),
        );

        // Append one byte to one asset, as an edit to the lexicon would.
        let mut edited = assets.clone();
        let index = edited
            .iter()
            .position(|(name, _)| name.ends_with("stopwords.json"))
            .expect("stopwords asset is embedded");
        edited[index].1.push(b' ');
        let after_edit = hash_assets(
            edited
                .iter()
                .map(|(name, body)| (name.as_str(), body.as_slice())),
        );

        assert_ne!(
            baseline, after_edit,
            "a content change must move the fingerprint without a label bump"
        );
    }

    #[test]
    fn asset_order_does_not_change_the_fingerprint() {
        let forward = hash_assets([("a", b"one".as_slice()), ("b", b"two".as_slice())]);
        let reversed = hash_assets([("b", b"two".as_slice()), ("a", b"one".as_slice())]);
        assert_eq!(forward, reversed);
    }

    #[test]
    fn the_asset_list_covers_every_embedded_pack() {
        let assets = embedded_assets();
        let has = |name: &str| assets.iter().any(|(asset, _)| asset == name);

        for name in [
            "lexicon/entity_gazetteer_delta.json",
            "lexicon/entity_index_v1.json",
            "lexicon/discourse_reference_terms_v1.json",
            "lexicon/link_weights_v1.json",
            "lexicon/type_cues.json",
            "lexicon/place_index_v1.json",
            "lexicon/family_relations.json",
            "lexicon/given_names.json",
            "lexicon/place_kind_cues.json",
            "lexicon/legal/index.json",
        ] {
            assert!(has(name), "{name} missing from the content fingerprint");
        }
        let languages = [
            "de", "en", "es", "fr", "id", "it", "nl", "pl", "pt", "ru", "tr",
        ];
        for language in languages {
            for table in ["roles", "events", "languages"] {
                let name = if table == "languages" {
                    format!("lexicon/languages/{language}/pronouns.json")
                } else {
                    format!("lexicon/{table}/{language}.json")
                };
                assert!(has(&name), "{name} missing from the content fingerprint");
            }
        }
        for (language, _) in crate::generated_language_packs::PACKS {
            assert!(has(&format!("lexicon/packs/{language}.json")));
        }
        for (language, _) in crate::generated_language_profiles::PROFILES {
            assert!(has(&format!("lexicon/profiles/{language}.json")));
        }
        for (language, _) in crate::generated_legal_packs::LEGAL_PACKS {
            assert!(has(&format!("lexicon/legal/{language}.json")));
        }
    }

    /// Guards the invariant the fingerprint relies on: a table that is added to
    /// `lexicon/` and compiled into the binary must appear in the digest. The
    /// generated pack/profile indexes and the frozen place-index source are
    /// build-tool inputs; their generated/runtime outputs are fingerprinted.
    #[test]
    fn every_compiled_lexicon_table_is_in_the_fingerprint() {
        const BUILD_TOOL_ONLY: &[&str] = &[
            "packs/index.json",
            "profiles/index.json",
            "entity_index_sources_v1.json",
            "entity_index_collisions_v1.json",
            "entity_index_confusables_v1.json",
            "source/wikidata_country_capitals_20261121.json",
        ];
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../lexicon");
        let Ok(top) = std::fs::read_dir(&root) else {
            return; // packaged crate without the repository data
        };
        let names: Vec<String> = embedded_assets()
            .into_iter()
            .map(|(name, _)| name)
            .collect();
        let mut checked = 0usize;
        for entry in top.flatten() {
            let relative = format!("lexicon/{}", entry.file_name().to_string_lossy());
            if entry.path().is_dir() {
                for inner in std::fs::read_dir(entry.path())
                    .expect("read lexicon subdir")
                    .flatten()
                {
                    let child = format!("{relative}/{}", inner.file_name().to_string_lossy());
                    if !child.ends_with(".json") || BUILD_TOOL_ONLY.contains(&&child[8..]) {
                        continue;
                    }
                    assert!(
                        names.contains(&child),
                        "{child} is embedded but missing from the content fingerprint"
                    );
                    checked += 1;
                }
            } else if relative.ends_with(".json") && !BUILD_TOOL_ONLY.contains(&&relative[8..]) {
                assert!(
                    names.contains(&relative),
                    "{relative} is embedded but missing from the content fingerprint"
                );
                checked += 1;
            }
        }
        assert!(checked >= 40, "scanned only {checked} lexicon tables");
    }

    fn temp_dir(label: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "brainrust-fingerprint-{label}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    #[test]
    fn directory_fingerprint_is_content_and_domain_sensitive() {
        let dir = temp_dir("content");
        std::fs::write(dir.join("a.json"), b"alpha").expect("write a");
        std::fs::write(dir.join("b.json"), b"beta").expect("write b");

        let first = directory_fingerprint(&dir, b"domain-a");
        assert_eq!(first, directory_fingerprint(&dir, b"domain-a"));
        assert_ne!(first, directory_fingerprint(&dir, b"domain-b"));
        assert_ne!(first, directory_fingerprint(&dir, b"domain-a") + "x");

        std::fs::write(dir.join("b.json"), b"gamma").expect("rewrite b");
        assert_ne!(first, directory_fingerprint(&dir, b"domain-a"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_unreadable_directory_does_not_fingerprint_like_an_empty_one() {
        let dir = temp_dir("error");
        let empty = directory_fingerprint(&dir, b"domain");
        let file = dir.join("not-a-directory");
        std::fs::write(&file, b"x").expect("blocker");

        let failed = directory_fingerprint(&file, b"domain");
        assert_ne!(
            empty, failed,
            "a read_dir failure must contribute an error marker"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
