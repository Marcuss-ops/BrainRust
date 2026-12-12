//! Per-scene bridge from local entity indices to canonical identity ids.
//!
//! The engine analyses scene by scene, but identity is script-wide: the same
//! person in three scenes must keep one canonical id. Each scene registers its
//! grounded entities with the shared [`IdentityRegistry`] and remembers the
//! local-index -> canonical-id mapping so proposals can reference ids instead
//! of scene-local positions.

use semantic_core::IdentityRegistry;
use visualner::VisualEntity;

/// Maps scene-local entity indices to canonical identity ids.
pub struct IdentityLookup {
    ids: Vec<String>,
}

impl IdentityLookup {
    /// Registers every grounded entity of one scene and builds the lookup.
    ///
    /// A bare surname the script introduced elsewhere ("Stasi") is registered
    /// as a mention of its full name's identity, so the manifest never grows a
    /// second person for the same subject. The mention keeps the surface that
    /// is actually in the scene, so evidence stays grounded.
    pub fn build(
        registry: &mut IdentityRegistry,
        scene_id: &str,
        entities: &[VisualEntity],
        context: &visualner::ScriptContext,
        language: &str,
    ) -> Self {
        let ids = entities
            .iter()
            .map(|entity| {
                let lower = entity.text.to_lowercase();
                if entity.r#type == "PERSON" {
                    if let Some(canonical) = context.person_aliases.get(&lower) {
                        return registry.register_mention(
                            "PERSON",
                            canonical,
                            &entity.text,
                            scene_id,
                            entity.start,
                            entity.end,
                        );
                    }
                }
                if entity.r#type == "PERSON" && lower.split_whitespace().count() == 1 {
                    // German marks possession on the name (\"Merkels Amtszeit\"),
                    // and the genitive token mentions that same person.
                    let genitive = lower
                        .strip_suffix('s')
                        .filter(|stem| stem.len() >= 3)
                        .filter(|stem| {
                            context.person_surnames.contains_key(*stem)
                                || context.person_names.iter().any(|name| {
                                    name.split_whitespace().last() == Some(*stem)
                                })
                        });
                    let canonical: Option<String> = context
                        .person_surnames
                        .get(&lower)
                        .cloned()
                        .or_else(|| {
                            genitive
                                .and_then(|stem| context.person_surnames.get(stem))
                                .cloned()
                        })
                        .or_else(|| {
                            let matches: Vec<&String> = context
                                .person_names
                                .iter()
                                .filter(|name| {
                                    name.split_whitespace().any(|token| token == lower.as_str())
                                        || genitive.is_some_and(|stem| {
                                            name.split_whitespace().last() == Some(stem)
                                                || name.split_whitespace().next() == Some(stem)
                                        })
                                })
                                .collect();
                            (matches.len() == 1).then(|| matches[0].clone())
                        });
                    if let Some(canonical) = canonical {
                        return registry.register_mention(
                            "PERSON",
                            &canonical,
                            &entity.text,
                            scene_id,
                            entity.start,
                            entity.end,
                        );
                    }
                }
                if entity.r#type == "PERSON" {
                    let prefix_matches: Vec<&String> = context
                        .person_names
                        .iter()
                        .filter(|name| name.starts_with(&format!("{lower} ")))
                        .collect();
                    if prefix_matches.len() == 1 {
                        return registry.register_mention(
                            "PERSON",
                            prefix_matches[0],
                            &entity.text,
                            scene_id,
                            entity.start,
                            entity.end,
                        );
                    }
                }
                // Use a certified dictionary form for stable identity matching
                // (Polish oblique nouns, feminine adjective surnames and
                // curated place aliases). IdentityRegistry keeps `entity.text`
                // as the public first-seen surface while deriving its key and
                // canonical id from this normalized form.
                let canonical =
                    visualner::canonical_surface(&entity.text, language, &entity.r#type);
                registry.register_mention(
                    &entity.r#type,
                    &canonical,
                    &entity.text,
                    scene_id,
                    entity.start,
                    entity.end,
                )
            })
            .collect();
        Self { ids }
    }

    /// Canonical id for a scene-local entity index. Indices are always in
    /// range (proposals carry indices from the same list), but this stays
    /// total so a stale index degrades to a placeholder instead of panicking.
    pub fn id_of(&self, index: usize) -> String {
        self.ids
            .get(index)
            .cloned()
            .unwrap_or_else(|| format!("entity_{:02}", index + 1))
    }
}
