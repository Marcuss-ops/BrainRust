//! Shared lookup for the generated per-language pack tables.
//!
//! Language packs and legal packs have different payload types, but their
//! index file and generated `(language, json)` table have the same shape.
//! This module owns that lookup so a missing or renamed language is handled
//! once instead of in two near-identical loaders.

use serde::Deserialize;
use std::collections::HashMap;

#[derive(Debug, Deserialize)]
struct RawIndex {
    languages: Vec<String>,
}

/// Calls `visit` once per language present in both the committed index and
/// the generated table, in index order. Unknown languages are skipped; a
/// malformed index yields no entries (declared degradation, never a panic).
pub(crate) fn for_each_generated_pack(
    index_json: &str,
    entries: &'static [(&'static str, &'static str)],
    mut visit: impl FnMut(&str, &str),
) {
    let index: RawIndex = serde_json::from_str(index_json).unwrap_or(RawIndex {
        languages: Vec::new(),
    });
    let available: std::collections::HashMap<&str, &str> = entries.iter().copied().collect();
    for language in index.languages {
        let Some(json) = available.get(language.as_str()) else {
            continue;
        };
        visit(&language, json);
    }
}

/// Resolves a BCP-47 tag (`it-IT`, `it_IT`, ` IT `) to the exact key or its
/// base language (`it`) in `packs`.
///
/// The ONE resolution rule for every generated pack type: language packs,
/// legal packs and any future table must not disagree about regional tags.
pub(crate) fn get_pack<'a, T>(packs: &'a HashMap<String, T>, language: &str) -> Option<&'a T> {
    let key = language.trim().to_lowercase();
    if key.is_empty() {
        return None;
    }
    if let Some(pack) = packs.get(&key) {
        return Some(pack);
    }
    let base = key
        .split(['-', '_'])
        .next()
        .filter(|part| !part.is_empty())
        .unwrap_or(&key);
    packs.get(base)
}

/// Languages with a committed pack, sorted for diagnostics and coverage tests.
pub(crate) fn supported_languages<T>(packs: &HashMap<String, T>) -> Vec<&str> {
    let mut languages: Vec<&str> = packs.keys().map(String::as_str).collect();
    languages.sort_unstable();
    languages
}

#[cfg(test)]
mod tests {
    use super::*;

    fn packs() -> HashMap<String, &'static str> {
        HashMap::from([
            ("it".to_string(), "italian"),
            ("en".to_string(), "english"),
            ("pt".to_string(), "portuguese"),
        ])
    }

    #[test]
    fn regional_and_underscore_tags_fall_back_to_the_base_pack() {
        let packs = packs();
        assert_eq!(get_pack(&packs, "it-IT"), Some(&"italian"));
        assert_eq!(get_pack(&packs, " IT_it "), Some(&"italian"));
        assert_eq!(get_pack(&packs, "pt_br"), Some(&"portuguese"));
        assert_eq!(get_pack(&packs, "pt-BR"), Some(&"portuguese"));
    }

    #[test]
    fn empty_unknown_and_partial_tags_do_not_resolve() {
        let packs = packs();
        assert_eq!(get_pack(&packs, ""), None);
        assert_eq!(get_pack(&packs, "   "), None);
        assert_eq!(get_pack(&packs, "fr-FR"), None);
        assert_eq!(get_pack(&packs, "-IT"), None);
    }

    #[test]
    fn supported_languages_are_sorted_and_include_regional_keys() {
        assert_eq!(supported_languages(&packs()), vec!["en", "it", "pt"]);
    }
}
