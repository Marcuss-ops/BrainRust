use super::*;

/// Span set for the "organization + appositive person closing a location"
/// pattern, computed with indexes instead of the former location × organization
/// × person triple scan (O(n³) on dense scenes).
pub(crate) fn appositional_location_spans<'a>(
    items: impl Iterator<Item = (&'a str, usize, usize)>,
) -> BTreeSet<(usize, usize)> {
    let mut organizations_by_start: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    let mut persons_by_end: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    let mut locations = Vec::new();
    for (kind, start, end) in items {
        match kind {
            "LOCATION" => locations.push((start, end)),
            "ORG" | "ORGANIZATION" => organizations_by_start.entry(start).or_default().push(end),
            "PERSON" => persons_by_end.entry(end).or_default().push(start),
            _ => {}
        }
    }
    for starts in persons_by_end.values_mut() {
        starts.sort_unstable();
    }
    let mut spans = BTreeSet::new();
    for (start, end) in locations {
        let Some(organization_ends) = organizations_by_start.get(&start) else {
            continue;
        };
        let Some(person_starts) = persons_by_end.get(&end) else {
            continue;
        };
        // The condition is existential, so the latest person start and any
        // organization ending before the location are enough.
        let latest_person_start = person_starts.last().copied().unwrap_or(0);
        if organization_ends.iter().any(|organization_end| {
            *organization_end < end && latest_person_start >= *organization_end
        }) {
            spans.insert((start, end));
        }
    }
    spans
}

pub(crate) fn appositional_fragment_spans(candidates: &[Candidate]) -> BTreeSet<(usize, usize)> {
    appositional_location_spans(candidates.iter().map(|candidate| {
        (
            candidate.entity_type.as_deref().unwrap_or(""),
            candidate.start,
            candidate.end,
        )
    }))
}

pub(crate) fn appositional_entity_spans(entities: &[VisualEntity]) -> BTreeSet<(usize, usize)> {
    appositional_location_spans(
        entities
            .iter()
            .map(|entity| (entity.r#type.as_str(), entity.start, entity.end)),
    )
}

/// A curated outlet ("ANSA", "la Repubblica") can be emitted twice for the
/// same span: the gazetteer name scan has no proper-noun evidence and types it
/// as a generic ORG, while the single-token scan has that evidence and emits
/// MEDIA_OUTLET. Both survived because identity keys include the type, which
/// produced two identities for one mention and a manifest whose order depended
/// on hash iteration. The outlet type is the specific one: keep it.
pub(crate) fn collapse_media_outlet_duplicates(candidates: &mut Vec<Candidate>) {
    let outlets: BTreeSet<(usize, usize)> = candidates
        .iter()
        .filter(|candidate| candidate.entity_type.as_deref() == Some("MEDIA_OUTLET"))
        .map(|candidate| (candidate.start, candidate.end))
        .collect();
    if outlets.is_empty() {
        return;
    }
    // The specific type wins on an exact span: the tokenizer also yields a
    // slightly different surface for the same bytes, or an ORG from the
    // gazetteer, and keeping both would count one source twice.
    candidates.retain(|candidate| {
        candidate.entity_type.as_deref() == Some("MEDIA_OUTLET")
            || !outlets.contains(&(candidate.start, candidate.end))
    });
}

pub(crate) fn collapse_media_outlet_entities(entities: Vec<VisualEntity>) -> Vec<VisualEntity> {
    let outlets: BTreeSet<(usize, usize)> = entities
        .iter()
        .filter(|entity| entity.r#type == "MEDIA_OUTLET")
        .map(|entity| (entity.start, entity.end))
        .collect();
    if outlets.is_empty() {
        return entities;
    }
    entities
        .into_iter()
        .filter(|entity| {
            entity.r#type == "MEDIA_OUTLET" || !outlets.contains(&(entity.start, entity.end))
        })
        .collect()
}

pub(crate) fn is_ner_entity_type(kind: &str) -> bool {
    matches!(
        kind,
        "PERSON"
            | "ORG"
            | "ORGANIZATION"
            | "LOCATION"
            | "WORK"
            | "AWARD"
            | "EVENT"
            | "FACILITY"
            | "PRODUCT"
            | "BRAND"
    )
}

/// A civic or institutional head followed by an appositional personal name is
/// two entities, even when capitalization made the tokenizer emit one run.
/// Both sides still need independent type evidence from the shared lexicon.
pub(crate) fn split_organization_person_appositions(
    candidates: &mut Vec<Candidate>,
    tokens: &[Token],
    source: &str,
    language: &str,
) {
    let mut remove = std::collections::HashSet::new();
    let mut additions = Vec::new();
    for (candidate_index, candidate) in candidates.iter().enumerate() {
        if candidate.text.split_whitespace().count() < 2 {
            continue;
        }
        let span_tokens: Vec<&Token> = tokens
            .iter()
            .filter(|token| token.start >= candidate.start && token.end <= candidate.end)
            .collect();
        for split in 1..span_tokens.len() {
            let prefix_end = span_tokens[split - 1].end;
            let suffix_start = span_tokens[split].start;
            let Some(prefix) = source.get(candidate.start..prefix_end) else {
                continue;
            };
            let Some(suffix) = source.get(suffix_start..candidate.end) else {
                continue;
            };
            let has_internal_name_particle =
                span_tokens[split..span_tokens.len() - 1]
                    .iter()
                    .any(|token| {
                        let base_language = semantic_core::text::base_language(language);
                        semantic_core::lexicon::lexicon()
                            .gazetteer
                            .name_particles
                            .get(base_language)
                            .is_some_and(|particles| {
                                particles
                                    .iter()
                                    .any(|particle| particle.eq_ignore_ascii_case(&token.text))
                            })
                    });
            if has_internal_name_particle {
                continue;
            }
            if values::classify_value_type(prefix, true, true, true, language) == "ORG"
                && values::classify_value_type(suffix, true, true, true, language) == "PERSON"
            {
                additions.push(Candidate {
                    text: prefix.to_string(),
                    start: candidate.start,
                    end: prefix_end,
                    entity_type: Some("ORG".to_string()),
                });
                additions.push(Candidate {
                    text: suffix.to_string(),
                    start: suffix_start,
                    end: candidate.end,
                    entity_type: Some("PERSON".to_string()),
                });
                remove.insert(candidate_index);
                break;
            }
        }
    }
    let mut index = 0;
    candidates.retain(|_| {
        let keep = !remove.contains(&index);
        index += 1;
        keep
    });
    candidates.extend(additions);
}

pub(crate) fn is_generational_name_suffix(text: &str) -> bool {
    matches!(
        text.trim_end_matches('.').to_lowercase().as_str(),
        "jr" | "sr" | "ii" | "iii" | "iv"
    )
}

/// Splits a German possessive compound into the person it names.
///
/// German marks possession on the name ("Merkels Amtszeit", "Merkels
/// Nachfolger"), and the run then looks like a two-token person. The genitive
/// token is the mention of the person the script already introduced, and the
/// noun after it is not part of the name.
pub(crate) fn split_german_genitive_persons(
    entities: Vec<VisualEntity>,
    tokens: &[Token],
    context: &ScriptContext,
    language: &str,
) -> Vec<VisualEntity> {
    if !semantic_core::lexicon::lexicon()
        .language_profiles
        .capitalized_nouns(language)
    {
        return entities;
    }
    let mut out = Vec::with_capacity(entities.len());
    for entity in entities {
        if entity.r#type == "PERSON" && entity.text.split_whitespace().count() >= 2 {
            if let Some(first) = tokens
                .iter()
                .find(|token| token.start >= entity.start && token.end <= entity.end)
            {
                let lower = first.text.to_lowercase();
                if context.person_surnames.contains_key(&lower) {
                    out.push(VisualEntity {
                        text: first.text.clone(),
                        start: first.start,
                        end: first.end,
                        ..entity
                    });
                    continue;
                }
            }
        }
        out.push(entity);
    }
    out
}

/// Demotes a two-token PERSON whose tokens are not a personal name.
///
/// The capitalized-run fallback turns any two title-case tokens into a person,
/// and that invents people out of a description: "Grande Prêmio" (adjective
/// plus noun), "América Latina" (name plus adjective), "Merkels Amtszeit" and
/// "L’Anfiteatro Flavio" (elided article plus noun). The token tags decide it.
pub(crate) fn demote_compound_persons(
    entities: Vec<VisualEntity>,
    tokens: &[Token],
    language: &str,
) -> Vec<VisualEntity> {
    let lexicon = semantic_core::lexicon::lexicon();
    let capitalized_nouns = lexicon.language_profiles.capitalized_nouns(language);
    let pack = semantic_core::language_packs::get(language);
    entities
        .into_iter()
        .map(|mut entity| {
            if entity.r#type != "PERSON" {
                return entity;
            }
            // Curated knowledge outranks the person heuristic: "América Latina"
            // is a curated region, whatever capitalization suggested.
            if let Some(kind) = values::curated_typed_entity(&entity.text) {
                if kind != "PERSON" {
                    entity.r#type = kind;
                }
                return entity;
            }
            let lower = entity.text.to_lowercase();
            // "L’Anfiteatro Flavio": the article is glued to the noun, so the
            // tokenizer can report one leading token and the run still looks
            // like a name. The elided article is the counter-evidence, and the
            // curated type of the bare name wins over a generic concept.
            if let Some((leading, rest)) = lower.split_once(['\'', '\u{2019}']) {
                let article = pack.is_some_and(|pack| pack.is_function_word(leading))
                    || matches!(leading, "l" | "d" | "qu" | "un");
                // A surname such as "D’Amato" keeps its capital after the
                // apostrophe; a real article is followed by a lowercase noun.
                let noun_follows = entity
                    .text
                    .split_once(['\'', '\u{2019}'])
                    .and_then(|(_, after)| after.chars().next())
                    .is_some_and(char::is_lowercase);
                if !leading.is_empty() && article && !rest.is_empty() {
                    // The article can hide a curated name ("L’Anfiteatro
                    // Flavio" is the Colosseum); otherwise a lowercase noun
                    // after the article settles it, and a capital keeps the
                    // mention as the surname it is ("D’Amato").
                    if let Some(kind) = values::curated_typed_entity(rest) {
                        entity.r#type = kind;
                        return entity;
                    }
                    if noun_follows {
                        entity.r#type = "VISUAL_CONCEPT".to_string();
                        return entity;
                    }
                }
            }
            let span: Vec<&Token> = tokens
                .iter()
                .filter(|token| token.start >= entity.start && token.end <= entity.end)
                .collect();
            let span_ids: BTreeSet<i32> = span.iter().filter_map(|token| token.id).collect();
            let attached_as_adjective = span.iter().any(|token| {
                let Some(head_id) = token.head else {
                    return false;
                };
                let Some(head) = tokens
                    .iter()
                    .find(|candidate| candidate.id == Some(head_id))
                else {
                    return false;
                };
                let direct_modifier = token.dependency.as_deref() == Some("amod")
                    && !span_ids.contains(&head_id)
                    && head.upos.as_deref() == Some("NOUN");
                let compound_modifier = token.dependency.as_deref() == Some("compound")
                    && head.upos.as_deref() == Some("ADJ")
                    && head.dependency.as_deref() == Some("amod")
                    && head.head.is_some_and(|outer_id| {
                        !span_ids.contains(&outer_id)
                            && tokens.iter().any(|outer| {
                                outer.id == Some(outer_id) && outer.upos.as_deref() == Some("NOUN")
                            })
                    });
                direct_modifier || compound_modifier
            });
            // A curated given name still opens a person when POS tags conflict.
            let curated_given_name_opener =
                entity.text.split_whitespace().next().is_some_and(|first| {
                    semantic_core::lexicon::is_curated_given_name(language, first)
                });
            if attached_as_adjective && !curated_given_name_opener {
                entity.r#type = "VISUAL_CONCEPT".to_string();
                return entity;
            }
            if entity.text.split_whitespace().count() < 2 {
                return entity;
            }
            if span.len() < 2 {
                return entity;
            }
            let first = span[0];
            // A name does not open with a determiner. Adjectives are allowed:
            // taggers label real given names ADJ in several languages.
            let opens_with_modifier = first.upos.as_deref() == Some("DET");
            let span_ids: BTreeSet<i32> = span.iter().filter_map(|token| token.id).collect();
            let modifies_external_noun = span.iter().any(|token| {
                token.upos.as_deref() == Some("ADJ")
                    && token.dependency.as_deref() == Some("amod")
                    && token.head.is_some_and(|head| !span_ids.contains(&head))
                    && tokens.iter().any(|outer| {
                        outer.id == token.head && outer.upos.as_deref() == Some("NOUN")
                    })
            });
            // In German every noun is capitalized, so the two-token fallback
            // needs the tagger to call every token a proper noun.
            let not_every_token_proper = capitalized_nouns
                && span
                    .iter()
                    .any(|token| token.upos.as_deref().is_some_and(|upos| upos != "PROPN"));
            if !curated_given_name_opener
                && (opens_with_modifier || not_every_token_proper || modifies_external_noun)
            {
                entity.r#type = "VISUAL_CONCEPT".to_string();
            }
            entity
        })
        .collect()
}

/// Drops two kinds of fragment, both derived from the script's own names:
/// a one-token place whose surface is a token of a person name stated
/// elsewhere, and a mention fully contained in a longer PERSON mention of the
/// same scene. The longer, better-typed mention owns the identity.
pub(crate) fn drop_name_fragments(
    entities: Vec<VisualEntity>,
    context: &ScriptContext,
    source_text: &str,
) -> Vec<VisualEntity> {
    let person_spans: Vec<(usize, usize)> = entities
        .iter()
        .filter(|entity| entity.r#type == "PERSON")
        .map(|entity| (entity.start, entity.end))
        .collect();
    let location_spans: Vec<(usize, usize)> = entities
        .iter()
        .filter(|entity| entity.r#type == "LOCATION")
        .map(|entity| (entity.start, entity.end))
        .collect();
    // ORG and ORGANIZATION are one contract type with two spellings, so a
    // nested span is a fragment of the longer name in both readings
    // ("Comune" inside "Comune di Torino").
    let organization_spans: Vec<(usize, usize)> = entities
        .iter()
        .filter(|entity| matches!(entity.r#type.as_str(), "ORG" | "ORGANIZATION"))
        .map(|entity| (entity.start, entity.end))
        .collect();
    let curated_structure_spans: Vec<(usize, usize)> = entities
        .iter()
        .filter(|entity| matches!(entity.r#type.as_str(), "FACILITY" | "STRUCTURE"))
        .map(|entity| (entity.start, entity.end))
        .collect();
    let curated_compounds: Vec<(usize, usize)> = entities
        .iter()
        .filter(|entity| {
            entity.text.split_whitespace().count() > 1
                && values::curated_typed_entity(&entity.text).is_some()
        })
        .map(|entity| (entity.start, entity.end))
        .collect();
    // A multi-token work, event, product or facility owns its bytes: a single
    // token inside it ("L’Anfiteatro" in "L’Anfiteatro Flavio") is a fragment.
    let named_work_spans: Vec<(usize, usize)> = entities
        .iter()
        .filter(|entity| {
            entity.text.split_whitespace().count() > 1
                && matches!(
                    entity.r#type.as_str(),
                    "WORK" | "EVENT" | "PRODUCT" | "FACILITY" | "STRUCTURE" | "AWARD"
                )
        })
        .map(|entity| (entity.start, entity.end))
        .collect();
    entities
        .into_iter()
        .filter(|entity| {
            if curated_compounds.iter().any(|(owner_start, owner_end)| {
                (*owner_start, *owner_end) != (entity.start, entity.end)
                    && entity.start >= *owner_start
                    && entity.end <= *owner_end
                    && !typed_compound_links_location(*owner_start, *owner_end, entity, source_text)
            }) {
                return false;
            }
            // A concept fully inside a personal or organizational name is a
            // name fragment, not B-roll vocabulary: the Dutch particle leaves
            // "Sanne" / "de" / "Vries" outside the title-case run that formed
            // "Sanne de Vries", and each fragment used to become a visual
            // concept of its own. The longer typed mention owns the span.
            if matches!(entity.r#type.as_str(), "VISUAL_CONCEPT" | "OBJECT") {
                let inside = person_spans.iter().chain(organization_spans.iter()).any(
                    |(owner_start, owner_end)| {
                        (*owner_start, *owner_end) != (entity.start, entity.end)
                            && entity.start >= *owner_start
                            && entity.end <= *owner_end
                    },
                );
                return !inside;
            }
            // A one-token fragment inside a longer named work or event is part
            // of that name ("L’Anfiteatro" and "Flavio" inside the Colosseum
            // mention), never an entity of its own.
            if !matches!(entity.r#type.as_str(), "NUMBER" | "DATE")
                && !entity.text.contains(char::is_whitespace)
                && named_work_spans.iter().any(|(owner_start, owner_end)| {
                    (*owner_start, *owner_end) != (entity.start, entity.end)
                        && entity.start >= *owner_start
                        && entity.end <= *owner_end
                })
            {
                return false;
            }
            if !matches!(
                entity.r#type.as_str(),
                "LOCATION" | "PERSON" | "ORG" | "ORGANIZATION"
            ) {
                return true;
            }
            if entity.r#type == "LOCATION"
                && !entity.text.contains(char::is_whitespace)
                && context
                    .person_name_tokens
                    .contains(&entity.text.to_lowercase())
            {
                return false;
            }
            if entity.r#type == "LOCATION"
                && location_spans.iter().any(|(start, end)| {
                    (*start, *end) != (entity.start, entity.end)
                        && entity.start >= *start
                        && entity.end <= *end
                })
            {
                return false;
            }
            if matches!(entity.r#type.as_str(), "ORG" | "ORGANIZATION")
                && organization_spans.iter().any(|(start, end)| {
                    (*start, *end) != (entity.start, entity.end)
                        && entity.start >= *start
                        && entity.end <= *end
                })
            {
                return false;
            }
            if entity.r#type == "PERSON"
                && curated_structure_spans.iter().any(|(start, end)| {
                    (*start, *end) != (entity.start, entity.end)
                        && entity.start >= *start
                        && entity.end <= *end
                })
            {
                return false;
            }
            if entity.r#type == "PERSON"
                && organization_spans.iter().any(|(start, end)| {
                    (*start, *end) != (entity.start, entity.end)
                        && entity.start >= *start
                        && entity.end <= *end
                })
            {
                return false;
            }
            !person_spans.iter().any(|(start, end)| {
                (*start, *end) != (entity.start, entity.end)
                    && entity.start >= *start
                    && entity.end <= *end
            })
        })
        .collect()
}

pub(crate) fn typed_compound_links_location(
    owner_start: usize,
    _owner_end: usize,
    entity: &VisualEntity,
    source_text: &str,
) -> bool {
    if entity.r#type != "LOCATION" || entity.start <= owner_start {
        return false;
    }
    let Some(prefix) = source_text.get(owner_start..entity.start) else {
        return false;
    };
    let prefix = prefix.trim_end().to_lowercase();
    semantic_core::lexicon::lexicon()
        .facility
        .bare_location_prepositions
        .iter()
        .any(|cue| prefix.ends_with(cue))
}

/// entities (NUMBER/PERCENT/MONEY). Without this, a low cap ranks every value
/// below the identities and the chart loses its numbers entirely. The share is
/// a third of the cap (at least one slot); numeric entities beyond the cap
/// replace the lowest-ranked non-numeric entities only when fewer numerics
/// made the cut. Surviving entities keep their original rank order.
pub(crate) fn reserve_numeric_slots(ranked: Vec<VisualEntity>, top_n: usize) -> Vec<VisualEntity> {
    if ranked.len() <= top_n {
        return ranked;
    }
    let is_numeric = |e: &VisualEntity| {
        matches!(
            e.r#type.as_str(),
            "NUMBER" | "PERCENT" | "MONEY" | "MEASUREMENT"
        )
    };
    let reserve = (top_n / 3).max(1).min(top_n);
    let kept_numeric = ranked[..top_n].iter().filter(|e| is_numeric(e)).count();
    let spare: Vec<usize> = (top_n..ranked.len())
        .filter(|&i| is_numeric(&ranked[i]))
        .collect();
    let needed = reserve.saturating_sub(kept_numeric).min(spare.len());
    let mut keep = vec![true; top_n];
    let mut evicted = 0;
    for pos in (0..top_n).rev() {
        if evicted == needed {
            break;
        }
        if !is_numeric(&ranked[pos]) {
            keep[pos] = false;
            evicted += 1;
        }
    }
    let mut selected: Vec<usize> = (0..top_n)
        .filter(|&pos| keep[pos])
        .chain(spare.into_iter().take(needed))
        .collect();
    selected.sort_unstable();
    let mut slots: Vec<Option<VisualEntity>> = ranked.into_iter().map(Some).collect();
    selected
        .into_iter()
        .filter_map(|index| slots[index].take())
        .collect()
}
