use super::*;

/// Span set for the "organization + appositive person closing a location"
/// pattern, computed with indexes instead of the former location × organization
/// × person triple scan (O(n³) on dense scenes).
pub(super) fn appositional_location_spans<'a>(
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

pub(super) fn appositional_fragment_spans(candidates: &[Candidate]) -> BTreeSet<(usize, usize)> {
    appositional_location_spans(candidates.iter().map(|candidate| {
        (
            candidate.entity_type.as_deref().unwrap_or(""),
            candidate.start,
            candidate.end,
        )
    }))
}

pub(super) fn appositional_entity_spans(entities: &[VisualEntity]) -> BTreeSet<(usize, usize)> {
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
pub(super) fn collapse_media_outlet_duplicates(candidates: &mut Vec<Candidate>) {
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

pub(super) fn collapse_media_outlet_entities(entities: Vec<VisualEntity>) -> Vec<VisualEntity> {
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

pub(super) fn is_ner_entity_type(kind: &str) -> bool {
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
pub(super) fn split_organization_person_appositions(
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

pub(super) fn extraction_identity_key(entity: &VisualEntity, context: &ScriptContext) -> String {
    if entity.r#type == "PERSON" && entity.text.split_whitespace().count() == 1 {
        let lower = entity.text.to_lowercase();
        if let Some(canonical) = context
            .person_surnames
            .get(&lower)
            .or_else(|| context.person_given_names.get(&lower))
        {
            return format!("PERSON:{}", canonical.to_lowercase());
        }
    }
    entity_identity_key(entity)
}

/// Relabels a bare given name or surname as PERSON when the script itself tied
/// that token to a full personal name in another scene. The evidence is the
/// script's own name, never a global alias list: "Ilary" after "Ilary Blasi"
/// is that person, while a capitalized common noun is left alone.
pub(super) fn promote_person_alias_entities(
    entities: Vec<VisualEntity>,
    context: &ScriptContext,
    tokens: &[Token],
    language: &str,
) -> Vec<VisualEntity> {
    let capitalized_nouns = semantic_core::lexicon::lexicon()
        .language_profiles
        .capitalized_nouns(language);
    entities
        .into_iter()
        .map(|mut entity| {
            if !matches!(
                entity.r#type.as_str(),
                "VISUAL_CONCEPT" | "LOCATION" | "ORG" | "ORGANIZATION"
            ) {
                return entity;
            }
            // A multi-token surface explicitly tied to a script-stated person
            // by a name cue is a person mention even if statistical NER labels
            // the alias as an organization.
            if context
                .person_aliases
                .contains_key(&entity.text.to_lowercase())
            {
                entity.r#type = "PERSON".to_string();
                return entity;
            }
            // Some statistical NER models return a whole narrative noun
            // phrase as a location ("L'arrivo di Santiago"). If its only
            // proper noun is a source token, narrow the candidate to that
            // exact UTF-8 slice before alias or contextual classification.
            let mut trimmed_narrative_wrapper = false;
            if entity.r#type == "LOCATION" {
                let in_span: Vec<&Token> = tokens
                    .iter()
                    .filter(|token| token.start >= entity.start && token.end <= entity.end)
                    .collect();
                let proper: Vec<&Token> = in_span
                    .iter()
                    .copied()
                    .filter(|token| token.upos.as_deref() == Some("PROPN"))
                    .collect();
                let span_ids: BTreeSet<i32> = in_span.iter().filter_map(|token| token.id).collect();
                let location_head_terms = semantic_core::lexicon::lexicon()
                    .language_profiles
                    .location_head_terms(language);
                let geographic_head = in_span.iter().any(|token| {
                    token.head.is_none_or(|head| !span_ids.contains(&head))
                        && location_head_terms.iter().any(|term| {
                            token
                                .lemma
                                .as_deref()
                                .unwrap_or(&token.text)
                                .eq_ignore_ascii_case(term)
                        })
                });
                // A multi-word name whose first token the tagger did not mark
                // PROPN (hyphenated compounds such as "Friuli-Venezia") is
                // not a narrative wrapper: a wrapper needs a lowercase word
                // around the proper noun ("L'arrivo di Santiago").
                if super::super::location::trim_narrative_wrapper(
                    &in_span,
                    proper.len(),
                    geographic_head,
                ) {
                    let token = proper[0];
                    entity.start = token.start;
                    entity.end = token.end;
                    entity.text = token.text.clone();
                    entity.evidence = token.text.clone();
                    trimmed_narrative_wrapper = true;
                }
                if entity.text.split_whitespace().count() == 1 {
                    let mut candidate = Candidate {
                        text: entity.text.clone(),
                        start: entity.start,
                        end: entity.end,
                        entity_type: Some("LOCATION".to_string()),
                    };
                    mark_contextual_persons(std::slice::from_mut(&mut candidate), tokens, language);
                    if candidate.entity_type.as_deref() == Some("PERSON") {
                        entity.r#type = "PERSON".to_string();
                    }
                }
                if trimmed_narrative_wrapper && entity.r#type == "LOCATION" {
                    // The source span was an event phrase, not a place name.
                    // Keep the corrected token mention available for later
                    // alias evidence, but prevent it from reaching place cards.
                    entity.r#type = "VISUAL_CONCEPT".to_string();
                }
            }
            if entity.text.split_whitespace().count() != 1 {
                return entity;
            }
            let lower = entity.text.to_lowercase();
            // Only the LEADING token is promoted. The trailing token of a
            // two-word run is too often a common noun ("Historische
            // Fahrzeuge" -> "fahrzeuge") and would invent a person.
            // A bare surname the script already tied to one full name
            // ("Armstrong" after "Neil Armstrong") is that person too.
            // German capitalizes every noun, so a script run can seed a common
            // noun as a pseudo given name ("Marken", "Fahrzeuge"). There the
            // promotion needs the curated given-name list as well.
            if entity.r#type == "VISUAL_CONCEPT"
                && capitalized_nouns
                && !tokens.iter().any(|token| {
                    token.start == entity.start && token.upos.as_deref() == Some("PROPN")
                })
            {
                return entity;
            }
            let known = context.person_given_names.contains_key(&lower)
                || context.person_surnames.contains_key(&lower);
            if !known {
                return entity;
            }
            if values::curated_typed_entity(&entity.text).is_some_and(|kind| kind != "PERSON") {
                return entity;
            }
            // German capitalizes every noun, so a GeoNames homograph
            // ("Marken", "Fahrzeuge") is no evidence of a person there.
            if entity.r#type == "LOCATION" && capitalized_nouns {
                return entity;
            }
            // A curated place seed is explicit knowledge and outranks a
            // same-spelled surname. Only the GeoNames homograph ("Armstrong"
            // is also a town in Iowa) yields to the script's own name evidence.
            if entity.r#type == "LOCATION"
                && semantic_core::lexicon::lexicon()
                    .gazetteer
                    .locations
                    .iter()
                    .any(|name| name.eq_ignore_ascii_case(&entity.text))
            {
                return entity;
            }
            entity.r#type = "PERSON".to_string();
            entity
        })
        .collect()
}

/// Promotes a one-token proper noun that is the `nsubj` of a personal verb.
///
/// A mononym such as "Shakira nació en Barranquilla" carries no second token
/// and no gazetteer entry, so the capitalized-run rules cannot see a person.
/// Subject position of a lexical verb is the evidence: copulas and auxiliaries
/// are excluded, and every curated type (place, brand, organization, work)
/// keeps its curated type.
pub(super) fn mark_contextual_persons(
    candidates: &mut [Candidate],
    tokens: &[Token],
    language: &str,
) {
    let lexicon = semantic_core::lexicon::lexicon();
    let personal_verbs = lexicon.language_profiles.person_subject_verbs(language);
    let relation_terms = lexicon.language_profiles.person_relation_terms(language);
    let association_verbs = lexicon.language_profiles.person_association_verbs(language);
    let association_prepositions = lexicon
        .language_profiles
        .person_association_prepositions(language);
    for candidate in candidates.iter_mut() {
        if !matches!(
            candidate.entity_type.as_deref(),
            None | Some("VISUAL_CONCEPT") | Some("LOCATION") | Some("WORK")
        ) {
            continue;
        }
        let span: Vec<&Token> = tokens
            .iter()
            .filter(|token| token.start >= candidate.start && token.end <= candidate.end)
            .collect();
        if candidate.entity_type.as_deref() == Some("WORK")
            && span.len() >= 2
            && span.iter().all(|token| starts_uppercase(&token.text))
            && has_person_association_cue(
                &span,
                tokens,
                association_verbs,
                association_prepositions,
            )
        {
            candidate.entity_type = Some("PERSON".to_string());
            continue;
        }
        let [token] = span.as_slice() else {
            continue;
        };
        if token.upos.as_deref() != Some("PROPN") {
            continue;
        }
        // German capitalizes every noun, so relation and subject evidence is
        // only accepted for a syntactically proper-name token as well.
        let lower = token.text.to_lowercase();
        if semantic_core::language_packs::get(language)
            .is_some_and(|pack| pack.is_function_word(&lower))
        {
            continue;
        }
        if values::curated_typed_entity(&token.text).is_some() {
            continue;
        }
        // An office is an organization, never a person: "La Procura ha
        // aperto" has a personal verb but a curated institutional head.
        if values::institution_cue_kind(&token.text, language).is_some() {
            continue;
        }
        if has_elided_article(&token.text) {
            continue;
        }
        let letters: Vec<char> = token.text.chars().filter(|ch| ch.is_alphabetic()).collect();
        if (2..=5).contains(&letters.len()) && letters.iter().all(|ch| ch.is_uppercase()) {
            continue;
        }
        let personal_subject = token.head.is_some()
            && token
                .dependency
                .as_deref()
                .is_some_and(|dep| dep.starts_with("nsubj"))
            && tokens.iter().any(|verb| {
                verb.id == token.head
                    && verb.sentence_id == token.sentence_id
                    && verb.upos.as_deref() == Some("VERB")
                    && personal_verbs.iter().any(|lemma| {
                        verb.lemma
                            .as_deref()
                            .is_some_and(|actual| actual.eq_ignore_ascii_case(lemma))
                    })
            });
        let relation_attached = tokens.iter().any(|relation| {
            relation.sentence_id == token.sentence_id
                && relation_terms.iter().any(|term| {
                    relation
                        .lemma
                        .as_deref()
                        .unwrap_or(&relation.text)
                        .eq_ignore_ascii_case(term)
                })
                && (relation.head == token.id || token.head == relation.id)
        });
        if personal_subject || relation_attached {
            candidate.entity_type = Some("PERSON".to_string());
        }
    }
}

fn has_person_association_cue(
    mention: &[&Token],
    tokens: &[Token],
    verbs: &[String],
    prepositions: &[String],
) -> bool {
    let Some(first) = mention.first() else {
        return false;
    };
    let before: Vec<&Token> = tokens
        .iter()
        .filter(|token| {
            token.sentence_id == first.sentence_id
                && token.end <= first.start
                && first.start.saturating_sub(token.end) <= 64
        })
        .collect();
    let prep_index = before.iter().rposition(|token| {
        prepositions
            .iter()
            .any(|prep| token.text.eq_ignore_ascii_case(prep))
    });
    let Some(prep_index) = prep_index else {
        return false;
    };
    before[..prep_index].iter().rev().take(6).any(|token| {
        token.upos.as_deref() == Some("VERB")
            && verbs.iter().any(|verb| {
                token
                    .lemma
                    .as_deref()
                    .unwrap_or(&token.text)
                    .eq_ignore_ascii_case(verb)
            })
    })
}

/// Emits the person mentions the script itself introduced.
///
/// A bare surname, given name, nickname or possessive of a name the script
/// already stated is that person: "Rodríguez", "Belén", "Money", "Floyd’s".
/// The entity is a verbatim slice of the source, and it exists only when the
/// script gave the name first, so no common word becomes a person.
pub(super) fn context_person_mentions(
    entities: Vec<VisualEntity>,
    tokens: &[Token],
    context: &ScriptContext,
    language: &str,
) -> Vec<VisualEntity> {
    if context.person_names.is_empty() {
        return entities;
    }
    let known = |key: &str| {
        context.person_given_names.contains_key(key)
            || context.person_surnames.contains_key(key)
            || context.person_aliases.contains_key(key)
            || context.person_names.contains(key)
            // The first and last token of a stated name are mentions of that
            // person even when the alias map refused them: a surname that is
            // also a town ("Buster Douglas") and a given name that is also a
            // town ("Belén") never enter the map.
            || context.person_names.iter().any(|name| {
                name.split_whitespace()
                    .next()
                    .is_some_and(|first| first == key)
                    || name
                        .split_whitespace()
                        .last()
                        .is_some_and(|last| last == key)
            })
    };
    let grounded_alias = |key: &str| {
        context.person_given_names.contains_key(key)
            || context.person_surnames.contains_key(key)
            || context.person_aliases.contains_key(key)
            || context.person_names.iter().any(|name| {
                name.split_whitespace()
                    .next()
                    .is_some_and(|first| first == key)
                    || name
                        .split_whitespace()
                        .last()
                        .is_some_and(|last| last == key)
            })
    };
    let mut out = entities;
    out.retain(|entity| {
        entity.r#type != "PERSON"
            || !super::super::stopwords::is_stop_word(&entity.text, language)
            || context
                .person_aliases
                .contains_key(&entity.text.to_lowercase())
    });
    // Multi-token aliases are uncommon, but surname particles form a real
    // name component ("De Martino", "Le Pen"). Match their exact token span
    // before the single-token alias pass so the canonical identity registry
    // receives the whole grounded surface.
    let mut full_person_surfaces = context
        .person_aliases
        .keys()
        .cloned()
        .collect::<BTreeSet<_>>();
    full_person_surfaces.extend(context.person_names.iter().cloned());
    for alias in &full_person_surfaces {
        let alias_tokens: Vec<String> = alias.split_whitespace().map(str::to_lowercase).collect();
        if alias_tokens.len() < 2 || alias_tokens.len() > tokens.len() {
            continue;
        }
        for start in 0..=tokens.len().saturating_sub(alias_tokens.len()) {
            let span = &tokens[start..start + alias_tokens.len()];
            if span
                .iter()
                .zip(&alias_tokens)
                .any(|(token, expected)| token.text.to_lowercase() != *expected)
                || !span[0].text.chars().next().is_some_and(char::is_uppercase)
            {
                continue;
            }
            // `person_names` also contains capitalized runs that may be
            // nested inside a team, place or title. Synthesize a full name
            // from these runs only when the model independently emitted every
            // token as PERSON. Explicit alias relationships remain grounded
            // by their dedicated cue map and do not need model fragments.
            if context.person_names.contains(alias)
                && !context.person_aliases.contains_key(alias)
                && (values::curated_typed_entity(alias).is_some_and(|kind| kind != "PERSON")
                    || semantic_core::lexicon::lexicon().is_place(alias, language)
                    || !span.iter().all(|token| {
                        out.iter().any(|entity| {
                            entity.r#type == "PERSON"
                                && entity.start == token.start
                                && entity.end == token.end
                        })
                    }))
            {
                continue;
            }
            let begin = span[0].start;
            let end = span.last().map(|token| token.end).unwrap_or(begin);
            // A model can split a grounded full name into adjacent one-token
            // PERSON mentions ("Lil" + "Durk"). Keep the exact script name
            // as one mention and discard only fully contained fragments;
            // overlapping names with their own wider span remain untouched.
            out.retain(|entity| {
                !(entity.start >= begin && entity.end <= end && entity.start < entity.end)
            });
            let text = span
                .iter()
                .map(|token| token.text.as_str())
                .collect::<Vec<_>>()
                .join(" ");
            out.push(crate::extractor::ranking::score_entity(VisualEntity {
                text: text.clone(),
                r#type: "PERSON".to_string(),
                score: 0.0,
                start: begin,
                end,
                evidence: text,
            }));
        }
    }
    for token in tokens {
        if token
            .text
            .chars()
            .filter(|character| character.is_alphabetic())
            .count()
            < 2
        {
            continue;
        }
        // A tagger that calls a known surname a common noun ("Holyfield") is
        // still naming the person the script introduced. In German, where every
        // noun is capitalized, only the PROPN tag counts.
        let capitalized_nouns = semantic_core::lexicon::lexicon()
            .language_profiles
            .capitalized_nouns(language);
        let key_before_case = token.text.to_lowercase();
        if capitalized_nouns {
            // In German every noun is capitalised, so the tag alone proves
            // nothing. Only the genitive the script stated is a mention:
            // "Merkels Amtszeit" names Merkel in "Merkels".
            let genitive = key_before_case.ends_with('s')
                && (context.person_aliases.contains_key(&key_before_case)
                    || context.person_surnames.contains_key(&key_before_case)
                    // The run that stated the name may not have yielded a
                    // surname map entry ("Der Rückblick auf Angela Merkel"),
                    // but the stem is still one of the name's tokens.
                    || key_before_case
                        .strip_suffix('s')
                        .is_some_and(|stem| {
                            stem.len() >= 3 && context.person_name_tokens.contains(stem)
                        }));
            if !genitive {
                continue;
            }
        }
        // A mention that opens with an elided article is a common phrase
        // ("L’ambiente", "L’Anfiteatro Flavio"), never a person.
        if has_elided_article(&token.text) {
            continue;
        }
        // Outside German the capital plus the script's own name evidence is
        // enough; a tagger calls real surnames NOUN or X often enough that the
        // tag cannot veto a name the script already stated. The German genitive
        // above is its own evidence.

        if !token.text.chars().next().is_some_and(char::is_uppercase) {
            continue;
        }
        // An English possessive is not part of the name: "Floyd’s" mentions
        // Floyd, and the span stops before the suffix.
        let surface = token
            .text
            .strip_suffix("’s")
            .or_else(|| token.text.strip_suffix("'s"))
            .filter(|rest| rest.chars().count() >= 2)
            .unwrap_or(&token.text);
        let key = surface.to_lowercase();
        // Capitalized articles at sentence start can be the first token of a
        // title run ("The Eras Tour") rather than a person fragment. A stop
        // word may still occur inside a complete explicitly stated alias, but
        // its isolated token is never person evidence.
        if super::super::stopwords::is_stop_word(&key, language) {
            continue;
        }
        // A German genitive names the person whose name is its stem
        // ("Merkels" → "Merkel").
        let genitive_stem_known = capitalized_nouns
            && key.ends_with('s')
            && (known(&key[..key.len() - 1])
                // The run that stated the name can be longer than a name
                // ("Der Rückblick auf Angela Merkel"): the stem is still one
                // of its tokens.
                || (key.len() > 4 && context.person_name_tokens.contains(&key[..key.len() - 1])));
        if !known(&key) && !genitive_stem_known {
            continue;
        }
        let end = token.start + surface.len();
        let exact_non_person = out.iter().any(|entity| {
            entity.start == token.start && entity.end == end && entity.r#type != "PERSON"
        });
        // A typed name already covers the mention ("L’Anfiteatro Flavio" is a
        // WORK). A concept phrase that swallowed the token ("Merkels
        // Amtszeit") does not: the mention is the person.
        if out.iter().any(|entity| {
            !matches!(entity.r#type.as_str(), "VISUAL_CONCEPT" | "OBJECT")
                && entity.start <= token.start
                && end <= entity.end
                && !(exact_non_person
                    && entity.start == token.start
                    && entity.end == end
                    && grounded_alias(&key))
        }) {
            continue;
        }
        if exact_non_person && grounded_alias(&key) {
            out.retain(|entity| !(entity.start == token.start && entity.end == end));
        }
        let text = surface.to_string();
        let mut entity = VisualEntity {
            text: text.clone(),
            r#type: "PERSON".to_string(),
            score: 0.0,
            start: token.start,
            end,
            evidence: text,
        };
        entity = crate::extractor::ranking::score_entity(entity);
        out.push(entity);
    }
    out
}

/// True when the surface opens with an elided article ("l’ambiente",
/// "d’accordo"). Such a surface is a common phrase, not a name.
fn has_elided_article(text: &str) -> bool {
    let lower = text.to_lowercase();
    let Some((leading, rest)) = lower.split_once(['\'', '’']) else {
        return false;
    };
    !rest.is_empty()
        && matches!(
            leading,
            "l" | "d"
                | "qu"
                | "un"
                | "all"
                | "dell"
                | "nell"
                | "sull"
                | "j"
                | "t"
                | "m"
                | "s"
                | "c"
                | "n"
        )
}

pub(super) fn is_canonical_person_surface(entity: &VisualEntity, context: &ScriptContext) -> bool {
    entity.r#type == "PERSON"
        && !context
            .person_surnames
            .contains_key(&entity.text.to_lowercase())
        && !context
            .person_given_names
            .contains_key(&entity.text.to_lowercase())
}

/// Resolve an ambiguous proper-noun complement as an organization when a
/// language lexicon supplies a work/affiliation verb and UDPipe links the
/// name to that verb as an object or oblique argument.
pub(super) fn mark_contextual_organizations(
    candidates: &mut [Candidate],
    tokens: &[Token],
    language: &str,
) {
    let base = semantic_core::text::base_language(language);
    let lexicon = &semantic_core::lexicon::lexicon().gazetteer;
    let Some(verbs) = lexicon.organization_context_verbs.get(base) else {
        return;
    };
    for candidate in candidates.iter_mut() {
        if candidate.entity_type.as_deref() == Some(semantic_core::entity_type_terms::MEDIA_OUTLET)
        {
            continue;
        }
        let proper_tokens: Vec<&Token> = tokens
            .iter()
            .filter(|token| {
                token.start >= candidate.start
                    && token.end <= candidate.end
                    && token.upos.as_deref() == Some("PROPN")
            })
            .collect();
        let supported = proper_tokens.iter().any(|name| {
            let Some(head) = name.head else {
                return false;
            };
            matches!(
                name.dependency.as_deref(),
                Some("obj" | "iobj" | "obl" | "nmod")
            ) && tokens.iter().any(|verb| {
                verb.id == Some(head)
                    && verb.sentence_id == name.sentence_id
                    && verb.lemma.as_deref().is_some_and(|lemma| {
                        verbs.iter().any(|known| known.eq_ignore_ascii_case(lemma))
                    })
            })
        });
        if supported {
            candidate.entity_type = Some("ORG".to_string());
        }
    }
}

/// Type a two-token subject as an organization when a dedicated
/// estimate/expect/claim verb takes it as `nsubj`. The sequence must be
/// contiguous, capitalized and not a curated given name, so "Daniel Frost"
/// and "María Ferrer" stay people. This is syntactic evidence, not a
/// per-company allowlist.
fn mark_organization_span(candidates: &mut Vec<Candidate>, start: usize, end: usize, text: &str) {
    let mut replaced = false;
    for candidate in candidates.iter_mut() {
        if candidate.start == start && candidate.end == end {
            candidate.entity_type = Some("ORG".to_string());
            replaced = true;
        }
    }
    if !replaced {
        candidates.push(Candidate {
            text: text.to_string(),
            start,
            end,
            entity_type: Some("ORG".to_string()),
        });
    }
}

pub(super) fn mark_subject_organizations(
    candidates: &mut Vec<Candidate>,
    tokens: &[Token],
    source_text: &str,
    language: &str,
) {
    let base = semantic_core::text::base_language(language);
    let lexicon = &semantic_core::lexicon::lexicon().gazetteer;
    let Some(verbs) = lexicon.organization_subject_verbs.get(base) else {
        return;
    };
    // A two-token subject sequence ("Agua Norte", "Energia Port") is a
    // company when the language's estimate/expect/claim verb takes it as
    // `nsubj`. The sequence must be contiguous, capitalized and not a curated
    // given name, so "Daniel Frost" and "María Ferrer" stay people. This is
    // syntactic evidence, not a per-company allowlist.
    for (index, name) in tokens.iter().enumerate() {
        if name.dependency.as_deref() != Some("nsubj") {
            continue;
        }
        let Some(head) = name.head else {
            continue;
        };
        let Some(verb) = tokens
            .iter()
            .find(|token| token.id == Some(head) && token.sentence_id == name.sentence_id)
        else {
            continue;
        };
        if !verb
            .lemma
            .as_deref()
            .is_some_and(|lemma| verbs.iter().any(|known| known.eq_ignore_ascii_case(lemma)))
        {
            continue;
        }
        let is_marker = lexicon
            .organization_markers
            .get(base)
            .is_some_and(|markers| {
                markers
                    .iter()
                    .any(|marker| marker.eq_ignore_ascii_case(&name.text))
            });
        // A generic company noun introduces the name but is not part of it:
        // "La empresa Agua Norte" -> "Agua Norte". It is evidence even when
        // the source keeps it lowercase ("La société Eau Nord").
        let is_generic_company = lexicon
            .generic_company_nouns
            .get(base)
            .is_some_and(|nouns| {
                nouns
                    .iter()
                    .any(|noun| noun.eq_ignore_ascii_case(&name.text))
            });
        if !is_marker
            && !is_generic_company
            && !matches!(name.upos.as_deref(), Some("PROPN"))
            && !name.text.chars().next().is_some_and(char::is_uppercase)
        {
            continue;
        }
        if semantic_core::lexicon::is_curated_given_name(language, &name.text) {
            continue;
        }
        if is_generic_company {
            let (Some(first), Some(second)) = (tokens.get(index + 1), tokens.get(index + 2)) else {
                continue;
            };
            if first.sentence_id != name.sentence_id
                || second.sentence_id != name.sentence_id
                || !first.text.chars().next().is_some_and(char::is_uppercase)
                || !second.text.chars().next().is_some_and(char::is_uppercase)
                || matches!(
                    first.upos.as_deref(),
                    Some("DET" | "VERB" | "AUX" | "ADP" | "CCONJ" | "SCONJ" | "PUNCT")
                )
                || matches!(
                    second.upos.as_deref(),
                    Some("DET" | "VERB" | "AUX" | "ADP" | "CCONJ" | "SCONJ" | "PUNCT")
                )
            {
                continue;
            }
            let Some(gap) = source_text.get(name.end..first.start) else {
                continue;
            };
            if !gap.chars().all(char::is_whitespace) {
                continue;
            }
            let Some(gap) = source_text.get(first.end..second.start) else {
                continue;
            };
            if !gap.chars().all(char::is_whitespace) {
                continue;
            }
            let Some(text) = source_text.get(first.start..second.end) else {
                continue;
            };
            mark_organization_span(candidates, first.start, second.end, text);
            continue;
        }
        let Some(next) = tokens.get(index + 1) else {
            continue;
        };
        if next.sentence_id != name.sentence_id
            || !next.text.chars().next().is_some_and(char::is_uppercase)
            || matches!(
                next.upos.as_deref(),
                Some("DET" | "VERB" | "AUX" | "CCONJ" | "SCONJ" | "PUNCT")
            )
        {
            continue;
        }
        let Some(gap) = source_text.get(name.end..next.start) else {
            continue;
        };
        if !gap.chars().all(char::is_whitespace) {
            continue;
        }
        let (start, end) = (name.start, next.end);
        let Some(text) = source_text.get(start..end) else {
            continue;
        };
        mark_organization_span(candidates, start, end, text);
    }
}

/// Generic visual concepts need a complete noun phrase: a compound, a proper
/// name or a plural collectivity. A bare singular common noun is too broad.
pub(super) fn structurally_specific_visual_concept(
    entity: &VisualEntity,
    tokens: &[Token],
) -> bool {
    if entity.r#type != "VISUAL_CONCEPT" {
        return true;
    }
    let span: Vec<&Token> = tokens
        .iter()
        .filter(|token| token.start >= entity.start && token.end <= entity.end)
        .collect();
    if span.iter().all(|token| token.upos.is_none()) {
        return entity.text.split_whitespace().count() >= 2;
    }
    let has_nominal_head = span
        .iter()
        .any(|token| matches!(token.upos.as_deref(), Some("NOUN" | "PROPN")));
    // A proper-name head, a compound phrase, a plural collectivity ("tifosi")
    // or a determiner-led noun with an adpositional modifier ("progettazione
    // dello Stadio") is specific; a bare singular common noun is too broad.
    if span.len() == 1 && span[0].upos.as_deref() != Some("PROPN") {
        return crate::extractor::phrases::is_plural_common_noun(span[0])
            || crate::extractor::phrases::is_modified_common_noun(span[0], tokens);
    }
    if span.first().is_some_and(|token| {
        matches!(token.upos.as_deref(), Some("DET" | "PRON"))
            || matches!(
                token.text.to_lowercase().as_str(),
                "mio" | "mia" | "miei" | "mie" | "my" | "his" | "her" | "our" | "your"
            )
    }) {
        return false;
    }
    let starts_as_noun_phrase = span
        .first()
        .is_some_and(|token| matches!(token.upos.as_deref(), Some("NOUN" | "PROPN" | "ADJ")));
    let ends_as_phrase = span.last().is_some_and(|token| {
        !matches!(
            token.upos.as_deref(),
            Some("ADV" | "ADP" | "AUX" | "CCONJ" | "DET" | "INTJ" | "PRON" | "SCONJ" | "VERB")
        )
    });
    has_nominal_head && starts_as_noun_phrase && ends_as_phrase
}

/// Collects the tokens of every multi-token capitalized run in the script.
/// Tokenization uses the same ICU rules as extraction, so no per-language
/// list is involved; a caseless script contributes nothing because
/// capitalization is not name evidence there.
pub fn script_person_tokens(source_texts: &[&str], language: &str) -> ScriptContext {
    let mut context = ScriptContext::default();
    let mut surnames: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut given_names: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    if !semantic_core::lexicon::lexicon()
        .language_profiles
        .is_cased(language)
    {
        return context;
    }
    for text in source_texts {
        let Ok(tokens) = tokenize_untyped(text, language) else {
            continue;
        };
        let mut run: Vec<&Token> = Vec::new();
        for (index, token) in tokens.iter().enumerate() {
            let name_like = token.text.chars().next().is_some_and(char::is_uppercase);
            // Generational suffixes are conventionally separated from the
            // surname by a period ("Floyd Mayweather Jr."). That period is
            // sentence punctuation to the generic run splitter, but here it
            // belongs to the name form and must not sever its surname link.
            if is_generational_name_suffix(&token.text)
                && run
                    .iter()
                    .filter(|part| !is_stop_token(part, language))
                    .count()
                    >= 2
            {
                run.push(token);
                continue;
            }
            let particle = !run.is_empty()
                && is_name_particle(&token.text, language)
                && tokens.get(index + 1).is_some_and(|next| {
                    starts_uppercase(&next.text)
                        && !is_stop_token(next, language)
                        && !text.as_bytes()[token.end..next.start]
                            .iter()
                            .any(|byte| is_phrase_breaking_byte(*byte))
                });
            if name_like || particle {
                // A sentence break ends the name: "Garlasco. La mattina" is
                // a place and a new sentence, never the place "Garlasco La".
                if let Some(previous) = run.last() {
                    if text.as_bytes()[previous.end..token.start]
                        .iter()
                        .any(|byte| is_phrase_breaking_byte(*byte))
                    {
                        flush_name_run(
                            &mut run,
                            &mut context,
                            &mut surnames,
                            &mut given_names,
                            language,
                        );
                        if particle {
                            // A particle cannot open a name run.
                            continue;
                        }
                    }
                }
                run.push(token);
                continue;
            }
            flush_name_run(
                &mut run,
                &mut context,
                &mut surnames,
                &mut given_names,
                language,
            );
        }
        flush_name_run(
            &mut run,
            &mut context,
            &mut surnames,
            &mut given_names,
            language,
        );
    }
    // Only a surname that resolves to exactly one full name is an alias; two
    // people sharing it stay two people.
    for (surname, names) in surnames {
        if names.len() == 1 {
            if let Some(name) = names.into_iter().next() {
                // German marks possession on the name itself ("Merkels
                // Amtszeit"), so the genitive form names the same person.
                if semantic_core::lexicon::lexicon()
                    .language_profiles
                    .capitalized_nouns(language)
                {
                    context
                        .person_surnames
                        .insert(format!("{surname}s"), name.clone());
                }
                context.person_surnames.insert(surname, name);
            }
        }
    }
    // The same rule for the leading token: "Ilary" is Ilary Blasi, and
    // "Francesco" is Francesco Totti. A given name shared by two people, a
    // place or a curated institution contributes nothing.
    for (given, names) in given_names {
        if names.len() == 1 {
            if let Some(name) = names.into_iter().next() {
                context.person_given_names.insert(given, name);
            }
        }
    }
    for name in &context.person_names {
        let parts: Vec<&str> = name.split_whitespace().collect();
        for index in 1..parts.len() {
            if is_name_particle(parts[index], language) && index + 1 < parts.len() {
                let alias = parts[index..].join(" ");
                match context.person_aliases.get(&alias) {
                    Some(existing) if existing != name => {}
                    _ => {
                        context.person_aliases.insert(alias, name.clone());
                    }
                }
            }
        }
    }
    // Explicit name statements may contain a public/stage name that the NER
    // model typed as an organization (for example, a two-token artist name).
    // Make those capitalized runs available only to the cue parser below;
    // without an explicit relationship cue they do not become people.
    let mut cue_names = context.person_names.clone();
    cue_names.extend(context.person_name_tokens.iter().cloned());
    for text in source_texts {
        cue_names.extend(capitalized_multiword_runs(text, language));
        if let Ok(tokens) = tokenize_untyped(text, language) {
            cue_names.extend(tokens.into_iter().filter_map(|token| {
                let letters: Vec<char> =
                    token.text.chars().filter(|ch| ch.is_alphabetic()).collect();
                (letters.len() >= 2 && letters.iter().all(|ch| ch.is_uppercase()))
                    .then(|| token.text.to_lowercase())
            }));
        }
    }
    for text in source_texts {
        collect_explicit_person_aliases(text, language, &cue_names, &mut context.person_aliases);
    }
    // Short aliases and alternate forms in an explicit relationship must
    // converge on the same canonical person. Without this step `King Von`
    // could map to `Dayvon Bennett` while a later `Von` stayed a third ID.
    let explicit_aliases = context.person_aliases.clone();
    let mut short_alias_targets: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for (alias, canonical) in explicit_aliases {
        if alias == canonical {
            continue;
        }
        for name in [&alias, &canonical] {
            if let Some(last) = name.split_whitespace().last() {
                if last.len() >= 2 {
                    short_alias_targets
                        .entry(last.to_string())
                        .or_default()
                        .insert(canonical.clone());
                }
            }
        }
    }
    for (alias, targets) in short_alias_targets {
        if targets.len() == 1 {
            if let Some(canonical) = targets.into_iter().next() {
                context.person_aliases.entry(alias).or_insert(canonical);
            }
        }
    }
    context
}

fn capitalized_multiword_runs(source: &str, language: &str) -> BTreeSet<String> {
    let Ok(tokens) = tokenize_untyped(source, language) else {
        return BTreeSet::new();
    };
    let mut names = BTreeSet::new();
    let mut run: Vec<String> = Vec::new();
    let mut previous_end: Option<usize> = None;
    let flush = |run: &mut Vec<String>, names: &mut BTreeSet<String>| {
        if run.len() >= 2 && !run.iter().any(|token| is_heading_surface(token)) {
            names.insert(run.join(" ").to_lowercase());
        }
        run.clear();
    };
    for token in tokens {
        if previous_end.is_some_and(|end| {
            source
                .get(end..token.start)
                .is_some_and(|gap| gap.bytes().any(super::is_phrase_breaking_byte))
        }) {
            flush(&mut run, &mut names);
        }
        let capitalized = token.text.chars().next().is_some_and(char::is_uppercase);
        if capitalized && !is_stop_token(&token, language) {
            run.push(token.text);
        } else {
            flush(&mut run, &mut names);
        }
        previous_end = Some(token.end);
    }
    flush(&mut run, &mut names);
    names
}

fn collect_explicit_person_aliases(
    source: &str,
    language: &str,
    names: &BTreeSet<String>,
    aliases: &mut BTreeMap<String, String>,
) {
    let Ok(tokens) = tokenize_untyped(source, language) else {
        return;
    };
    let lower: Vec<String> = tokens
        .iter()
        .map(|token| token.text.to_lowercase())
        .collect();
    let cues: &[(&[&str], bool)] = &[
        (&["known", "as"], false),
        (&["also", "known", "as"], false),
        (&["aka"], false),
        (&["called"], false),
        (&["born"], true),
        (&["né"], true),
        (&["née"], true),
        (&["nacido"], true),
        (&["nacida"], true),
        (&["nascido"], true),
        (&["nascida"], true),
        (&["real", "name", "is"], true),
        (&["whose", "real", "name", "is"], true),
        (&["whose", "name", "is"], true),
        (&["cuyo", "nombre", "es"], true),
        (&["cuya", "nombre", "es"], true),
        (&["vero", "nome", "è"], true),
        (&["detto"], false),
        (&["chiamato"], false),
    ];
    for (cue, cue_is_real_name) in cues {
        for index in 0..lower.len().saturating_sub(cue.len().saturating_sub(1)) {
            if !lower
                .get(index..index + cue.len())
                .is_some_and(|part| part.iter().map(String::as_str).eq(cue.iter().copied()))
            {
                continue;
            }
            let before = nearest_name_run(&lower, index, names, true);
            let after = nearest_name_run(&lower, index + cue.len(), names, false);
            let (Some(before), Some(after)) = (before, after) else {
                continue;
            };
            let (alias, canonical) = if *cue_is_real_name {
                (before, after)
            } else {
                (after, before)
            };
            if alias != canonical {
                aliases.insert(alias, canonical.clone());
                // The canonical side of an explicit name statement is also
                // definitive person evidence. This matters when the model
                // labels a short acronym (`RM`) as an organization.
                aliases.insert(canonical.clone(), canonical);
            }
        }
    }
    // German marks possession on the name itself ("Merkels Amtszeit"). The
    // genitive form names the person whose name contains the stem, when the
    // script states exactly one such person.
    for token in &tokens {
        let lower = token.text.to_lowercase();
        let Some(stem) = lower.strip_suffix('s') else {
            continue;
        };
        if stem.len() < 3 || !token.text.chars().next().is_some_and(char::is_uppercase) {
            continue;
        }
        let matches: Vec<&String> = names
            .iter()
            .filter(|name| name.split_whitespace().any(|part| part == stem))
            .collect();
        if matches.len() == 1 {
            aliases.insert(lower.clone(), matches[0].clone());
        }
    }
    // A nickname cue names the token right after it: "The nickname Money became
    // part of Floyd's public persona." The person is the nearest full name in
    // the text, or the only full name of the script.
    for (index, word) in lower.iter().enumerate() {
        if !matches!(
            word.as_str(),
            "nickname"
                | "nicknamed"
                | "soprannome"
                | "soprannominato"
                | "apodo"
                | "apodado"
                | "spitzname"
                | "surnom"
                | "alcunha"
                | "apelido"
        ) {
            continue;
        }
        let Some(alias_token) = tokens.get(index + 1) else {
            continue;
        };
        if !alias_token
            .text
            .chars()
            .next()
            .is_some_and(char::is_uppercase)
        {
            continue;
        }
        let canonical = nearest_name_run(&lower, index + 1, names, true)
            // Descriptive wording can intervene between a name and the
            // explicit nickname cue ("is a boxer also known by the nickname
            // Money"). Keep a modest clause-sized window for that cue.
            .or_else(|| nearest_name_run_within(&lower, index + 1, names, true, 16))
            .or_else(|| nearest_name_run(&lower, index + 1, names, false))
            .or_else(|| {
                let full_names: Vec<&String> = names
                    .iter()
                    .filter(|name| name.split_whitespace().count() >= 2)
                    .collect();
                if full_names.len() == 1 {
                    Some(full_names[0].clone())
                } else {
                    None
                }
            })
            // The same sentence can name the person only in the possessive:
            // "part of Floyd’s public persona".
            .or_else(|| {
                tokens.iter().enumerate().find_map(|(index, token)| {
                    // The tokenizer either keeps "Floyd’s" as one token or
                    // splits it into "Floyd" and the clitic "’s".
                    let clitic = tokens
                        .get(index + 1)
                        .is_some_and(|next| matches!(next.text.as_str(), "’s" | "'s"));
                    let surface = if clitic {
                        token.text.as_str()
                    } else {
                        token
                            .text
                            .strip_suffix("’s")
                            .or_else(|| token.text.strip_suffix("'s"))?
                    };
                    let key = surface.to_lowercase();
                    names
                        .iter()
                        .find(|name| {
                            name.split_whitespace().next() == Some(key.as_str())
                                || name.split_whitespace().last() == Some(key.as_str())
                        })
                        .cloned()
                })
            });
        if let Some(canonical) = canonical {
            let alias = alias_token.text.to_lowercase();
            if alias != canonical {
                aliases.insert(alias, canonical);
            }
        }
    }
}

fn nearest_name_run(
    tokens: &[String],
    boundary: usize,
    names: &BTreeSet<String>,
    before: bool,
) -> Option<String> {
    nearest_name_run_within(tokens, boundary, names, before, 6)
}

fn nearest_name_run_within(
    tokens: &[String],
    boundary: usize,
    names: &BTreeSet<String>,
    before: bool,
    max_gap: usize,
) -> Option<String> {
    let mut matches = Vec::new();
    for name in names {
        let parts: Vec<String> = name.split_whitespace().map(str::to_string).collect();
        if parts.is_empty() {
            continue;
        }
        for start in 0..=tokens.len().saturating_sub(parts.len()) {
            if tokens.get(start..start + parts.len()) != Some(parts.as_slice()) {
                continue;
            }
            let end = start + parts.len();
            let gap = if before {
                boundary.saturating_sub(end)
            } else {
                start.saturating_sub(boundary)
            };
            if gap <= max_gap && ((before && end <= boundary) || (!before && start >= boundary)) {
                matches.push((gap, parts.len(), start, name.clone()));
            }
        }
    }
    matches.sort_by_key(|(gap, length, start, _)| {
        (
            *gap,
            std::cmp::Reverse(*length),
            if before {
                std::cmp::Reverse(*start)
            } else {
                std::cmp::Reverse(usize::MAX - *start)
            },
        )
    });
    matches.first().map(|(_, _, _, name)| name.clone())
}
pub(super) fn flush_name_run(
    run: &mut Vec<&Token>,
    context: &mut ScriptContext,
    surnames: &mut BTreeMap<String, BTreeSet<String>>,
    given_names: &mut BTreeMap<String, BTreeSet<String>>,
    language: &str,
) {
    // Two *significant* tokens make a name. "Garlasco La" is a place followed
    // by an article, so it must not contribute "garlasco" as a person token.
    let significant = run
        .iter()
        .filter(|token| !is_stop_token(token, language))
        .count();
    let usable = significant >= 2 && !run.iter().any(|token| is_heading_surface(&token.text));
    if usable {
        // A leading known place is a city, not a person token: the run
        // "Пермь Мария Соколова" must not make "пермь" look like a name
        // fragment that can suppress the LOCATION candidate later. The same
        // holds for a curated institution head: "Staatsanwaltschaft Berlin"
        // is a court, not a person name, so seeding its tokens would make
        // "berlin" look like a name fragment and drop the LOCATION candidate
        // the nested-place mechanism just produced.
        let skip_leading_place = run.len() >= 3
            && is_known_place(&run[0].text, language)
            && !is_name_particle(&run[1].text, language);
        let significant_surface = run
            .iter()
            .filter(|token| !is_stop_token(token, language))
            .map(|token| token.text.as_str())
            .collect::<Vec<&str>>()
            .join(" ");
        // A run that names an institution or a facility can end in the place it
        // serves, and that place is a LOCATION of its own: "Staatsanwaltschaft
        // Berlin", "Landgericht München", "Pengadilan Surabaya", "Università
        // di Torino", "Stadio Aurora di Torino". A person run does not: in
        // "Elena Messina" the place-looking token is a surname. The head is the
        // first *substantive* token — the leading function word of "Lo Stadio
        // Aurora di Torino" is not the head, and reading it as one would hide
        // the facility cue and seed the city as a name fragment.
        let head_surface = run
            .iter()
            .find(|token| !is_stop_token(token, language))
            .map(|token| token.text.as_str())
            .unwrap_or("");
        let institution_run = values::institution_cue_kind(&significant_surface, language)
            .is_some()
            || opens_organization_name(head_surface, language);
        let facility_run = values::opens_facility_name(head_surface);
        // Alias evidence is seeded only after the run survives typed-name
        // checks. Otherwise "Trump Tower" contributes a competing pseudo-
        // surname `Trump`, making a later `Trump` ambiguous instead of an
        // alias of Donald Trump.
        if values::curated_typed_entity(&significant_surface).is_some_and(|kind| kind != "PERSON")
            || is_known_place(&significant_surface, language)
            || institution_run
            || facility_run
        {
            run.clear();
            return;
        }
        // German marks possession on the name, and a capitalised noun follows
        // it: "Merkels Amtszeit" is a person plus a common noun, not a name.
        // Seeding it as a name would make "Amtszeit" a person mention.
        let german_possessive = semantic_core::lexicon::lexicon()
            .language_profiles
            .capitalized_nouns(language)
            && run.len() == 2
            && run[1].upos.as_deref() == Some("NOUN")
            && run[0].text.to_lowercase().ends_with('s');
        if german_possessive {
            run.clear();
            return;
        }
        context.person_names.insert(
            run.iter()
                .map(|token| token.text.as_str())
                .collect::<Vec<_>>()
                .join(" ")
                .to_lowercase(),
        );
        // A facility noun also opens ordinary names: "Stadio Aurora" is a
        // facility whose second token is part of its name, not its city, so a
        // facility keeps its trailing place only when the language's genitive
        // marker binds it ("di Torino"). An institution needs no marker: a
        // court or prosecutor's office is *of* the city it names.
        let genitive_markers = &semantic_core::lexicon::lexicon()
            .facility
            .bare_location_prepositions;
        let last_significant = run
            .iter()
            .rposition(|token| !is_stop_token(token, language));
        for (position, token) in run.iter().enumerate().skip(usize::from(skip_leading_place)) {
            if is_stop_token(token, language) {
                continue;
            }
            let follows_genitive = position > 0
                && genitive_markers
                    .iter()
                    .any(|marker| run[position - 1].text.to_lowercase() == *marker);
            let trailing_place = (position == last_significant.unwrap_or(usize::MAX))
                && (institution_run || (facility_run && follows_genitive))
                && is_known_place(&token.text, language);
            if trailing_place {
                continue;
            }
            context.person_name_tokens.insert(token.text.to_lowercase());
        }
        // A surname is only claimed from an unambiguous two-word name that is
        // neither a place nor a curated institution. "Chiara Poggi" yields
        // "poggi"; "Corte d'Assise" and "Hall of Fame" yield nothing.
        let significant_tokens: Vec<&&Token> = run
            .iter()
            .filter(|token| !is_stop_token(token, language))
            .collect();
        // Only a true name contributes a surname alias: two tokens, or three
        // when the middle one is a nobiliary particle ("Stefano De Martino").
        // Counting substantive tokens alone let a sentence-initial common noun
        // plus a particle ("Immagini di Trump") compete with "Donald Trump".
        let particle_name = run.len() == 3
            && significant_tokens.len() == 3
            && is_name_particle(&run[1].text, language);
        let generational_suffix = run.len() == 3
            && significant_tokens.len() == 3
            && is_generational_name_suffix(&run[2].text);
        if (run.len() == 2 || particle_name || generational_suffix)
            && significant_tokens.len() == run.len()
        {
            let first = significant_tokens[0].text.as_str();
            let last = significant_tokens[if particle_name { 2 } else { 1 }]
                .text
                .as_str();
            let surface = run
                .iter()
                .map(|token| token.text.as_str())
                .collect::<Vec<&str>>()
                .join(" ");
            if !is_known_place(first, language)
                && !is_known_place(last, language)
                && values::institution_cue_kind(&surface, language).is_none()
            {
                surnames
                    .entry(last.to_lowercase())
                    .or_default()
                    .insert(surface.clone());
                // The leading token of an unambiguous two-word name is the
                // same person, but only when the tagger calls it a proper
                // noun: German capitalizes every noun, so "Historische
                // Fahrzeuge" must not make "fahrzeuge" a person alias.
                given_names
                    .entry(first.to_lowercase())
                    .or_default()
                    .insert(surface);
            }
        }
    }
    run.clear();
}

fn is_generational_name_suffix(text: &str) -> bool {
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
pub(super) fn split_german_genitive_persons(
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
pub(super) fn demote_compound_persons(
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
pub(super) fn drop_name_fragments(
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

pub(super) fn typed_compound_links_location(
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
pub(super) fn reserve_numeric_slots(ranked: Vec<VisualEntity>, top_n: usize) -> Vec<VisualEntity> {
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

#[cfg(test)]
mod organization_and_facility_regressions {
    use super::*;

    fn subject_type(language: &str, text: &str, span: &str) -> String {
        let tokens = tokenize(text, language).expect("tokenize");
        let start = text.find(span).expect("span");
        let mut candidates = vec![Candidate {
            text: span.to_string(),
            start,
            end: start + span.len(),
            entity_type: Some("PERSON".to_string()),
        }];
        mark_subject_organizations(&mut candidates, &tokens, text, language);
        candidates
            .iter()
            .find(|candidate| candidate.start == start && candidate.end == start + span.len())
            .and_then(|candidate| candidate.entity_type.clone())
            .expect("candidate type")
    }

    #[test]
    fn facility_heads_accept_preposed_and_postposed_names() {
        for (language, span) in [
            ("en", "Central Stadium"),
            ("en", "Harbour Stadium"),
            ("pl", "Stadion Północny"),
            ("ru", "Стадион Северный"),
        ] {
            assert_eq!(
                values::classify_value_type(span, true, true, true, language),
                "FACILITY",
                "{language}: {span}"
            );
        }
    }

    #[test]
    fn estimate_verbs_type_company_subjects() {
        let cases = [
            (
                "nl",
                "Water Noord raamde een besparing van 29%, terwijl Energie Haven 14% verwachtte.",
                "Water Noord",
            ),
            (
                "id",
                "Perusahaan Air Utara memperkirakan penghematan 30%, sedangkan Energi Pelabuhan memperkirakan 15%.",
                "Air Utara",
            ),
            (
                "id",
                "Perusahaan Air Utara memperkirakan penghematan 30%, sedangkan Energi Pelabuhan memperkirakan 15%.",
                "Energi Pelabuhan",
            ),
            (
                "pl",
                "Biuro Halny oczekiwało oszczędności 27%, natomiast biuro Wiślan podało 42%.",
                "biuro Wiślan",
            ),
            (
                "ru",
                "Бюро Волга ожидало экономию в 25%, а бюро Заря заявляло 41%.",
                "бюро Заря",
            ),
        ];
        for (language, text, span) in cases {
            assert_eq!(
                subject_type(language, text, span),
                "ORG",
                "{language}: {span}"
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn parsed_token(
        text: &str,
        lemma: &str,
        upos: &str,
        dependency: &str,
        id: i32,
        head: i32,
        start: usize,
        end: usize,
    ) -> Token {
        Token {
            text: text.to_string(),
            start,
            end,
            upos: Some(upos.to_string()),
            lemma: Some(lemma.to_string()),
            features: None,
            dependency: Some(dependency.to_string()),
            id: Some(id),
            head: Some(head),
            sentence_id: Some(1),
        }
    }

    #[test]
    fn demonym_adjective_attached_to_a_noun_is_not_a_person_name() {
        let tokens = vec![
            parsed_token("South", "South", "PROPN", "compound", 1, 2, 0, 5),
            parsed_token("Korean", "Korean", "ADJ", "amod", 2, 4, 6, 12),
            parsed_token("music", "music", "NOUN", "root", 4, 0, 13, 18),
        ];
        let entity = VisualEntity {
            text: "South Korean".to_string(),
            r#type: "PERSON".to_string(),
            score: 0.8,
            start: 0,
            end: 12,
            evidence: "South Korean".to_string(),
        };
        let entities = demote_compound_persons(vec![entity], &tokens, "en");
        assert_eq!(entities[0].r#type, "VISUAL_CONCEPT");

        let fragments = vec![
            VisualEntity {
                text: "South".to_string(),
                r#type: "PERSON".to_string(),
                score: 0.8,
                start: 0,
                end: 5,
                evidence: "South".to_string(),
            },
            VisualEntity {
                text: "Korean".to_string(),
                r#type: "PERSON".to_string(),
                score: 0.8,
                start: 6,
                end: 12,
                evidence: "Korean".to_string(),
            },
        ];
        let demoted = demote_compound_persons(fragments, &tokens, "en");
        assert!(demoted
            .iter()
            .all(|fragment| fragment.r#type == "VISUAL_CONCEPT"));
    }

    #[test]
    fn ambiguous_gazetteer_subject_uses_biographical_verb_and_rejects_copula() {
        let tokens = vec![
            parsed_token("Santiago", "Santiago", "PROPN", "nsubj:pass", 1, 2, 0, 8),
            parsed_token("nació", "nacer", "VERB", "root", 2, 0, 9, 14),
        ];
        let mut candidates = vec![Candidate {
            text: "Santiago".into(),
            start: 0,
            end: 8,
            entity_type: Some("LOCATION".into()),
        }];
        mark_contextual_persons(&mut candidates, &tokens, "es");
        assert_eq!(candidates[0].entity_type.as_deref(), Some("PERSON"));

        let city_tokens = vec![
            parsed_token("Santiago", "Santiago", "PROPN", "nsubj", 1, 2, 0, 8),
            parsed_token("es", "ser", "AUX", "cop", 2, 3, 9, 11),
            parsed_token("capital", "capital", "NOUN", "root", 3, 0, 12, 19),
        ];
        candidates[0].entity_type = Some("LOCATION".into());
        mark_contextual_persons(&mut candidates, &city_tokens, "es");
        assert_eq!(candidates[0].entity_type.as_deref(), Some("LOCATION"));
    }

    #[test]
    fn family_relation_cue_does_not_type_another_place_in_the_sentence() {
        let tokens = vec![
            parsed_token("figlio", "figlio", "NOUN", "root", 1, 0, 0, 6),
            parsed_token("Santiago", "Santiago", "PROPN", "appos", 2, 1, 7, 15),
            parsed_token("viaggiò", "viaggiare", "VERB", "root", 3, 0, 16, 23),
            parsed_token("Milano", "Milano", "PROPN", "obl", 4, 3, 24, 30),
        ];
        let mut candidates = vec![
            Candidate {
                text: "Santiago".into(),
                start: 7,
                end: 15,
                entity_type: Some("LOCATION".into()),
            },
            Candidate {
                text: "Milano".into(),
                start: 24,
                end: 30,
                entity_type: Some("LOCATION".into()),
            },
        ];
        mark_contextual_persons(&mut candidates, &tokens, "it");
        assert_eq!(candidates[0].entity_type.as_deref(), Some("PERSON"));
        assert_eq!(candidates[1].entity_type.as_deref(), Some("LOCATION"));
    }

    #[test]
    fn narrative_location_span_is_narrowed_to_the_source_name_token() {
        let source = "L'arrivo di Santiago non cambiò il contesto.";
        let tokens = vec![
            parsed_token("arrivo", "arrivo", "NOUN", "nsubj", 1, 5, 2, 8),
            parsed_token("di", "di", "ADP", "case", 2, 3, 9, 11),
            parsed_token("Santiago", "Santiago", "PROPN", "nmod", 3, 1, 12, 20),
        ];
        let entity = VisualEntity {
            text: "L'arrivo di Santiago".into(),
            r#type: "LOCATION".into(),
            score: 0.9,
            start: 0,
            end: 20,
            evidence: "L'arrivo di Santiago".into(),
        };
        let promoted =
            promote_person_alias_entities(vec![entity], &ScriptContext::default(), &tokens, "it");
        assert_eq!(promoted.len(), 1);
        assert_eq!(promoted[0].text, "Santiago");
        assert_eq!(&source[promoted[0].start..promoted[0].end], "Santiago");
        assert_eq!(promoted[0].r#type, "VISUAL_CONCEPT");
    }

    #[test]
    fn geographic_class_phrase_is_not_mistaken_for_a_narrative_wrapper() {
        let source = "La città di Santiago è famosa.";
        let tokens = vec![
            parsed_token("città", "città", "NOUN", "nsubj", 2, 6, 3, 9),
            parsed_token("di", "di", "ADP", "case", 3, 4, 10, 12),
            parsed_token("Santiago", "Santiago", "PROPN", "nmod", 4, 2, 13, 21),
        ];
        let entity = VisualEntity {
            text: "città di Santiago".into(),
            r#type: "LOCATION".into(),
            score: 0.9,
            start: 3,
            end: 21,
            evidence: "città di Santiago".into(),
        };
        let promoted =
            promote_person_alias_entities(vec![entity], &ScriptContext::default(), &tokens, "it");
        assert_eq!(promoted[0].text, "città di Santiago");
        assert_eq!(promoted[0].r#type, "LOCATION");
        assert_eq!(
            &source[promoted[0].start..promoted[0].end],
            "città di Santiago"
        );
    }

    #[test]
    fn unique_script_surname_alias_overrides_an_organization_ner_label() {
        let source = "Bernard Arnault leads the group. Arnault developed it.";
        let context = script_person_tokens(&[source], "fr");
        let tokens = vec![parsed_token(
            "Arnault", "Arnault", "PROPN", "nsubj", 1, 2, 0, 7,
        )];
        let entity = VisualEntity {
            text: "Arnault".into(),
            r#type: "ORG".into(),
            score: 0.9,
            start: 0,
            end: 7,
            evidence: "Arnault".into(),
        };

        let promoted = promote_person_alias_entities(vec![entity], &context, &tokens, "fr");

        assert_eq!(promoted[0].r#type, "PERSON");
        assert_eq!(promoted[0].text, "Arnault");
        assert_eq!(
            context.person_surnames.get("arnault").map(String::as_str),
            Some("Bernard Arnault")
        );
    }

    #[test]
    fn explicit_birth_name_cues_join_script_stated_aliases() {
        let english = "King Von, born Dayvon Bennett, shaped the scene.";
        let context = script_person_tokens(&[english], "en");
        assert_eq!(
            context.person_aliases.get("king von").map(String::as_str),
            Some("dayvon bennett")
        );
        assert_eq!(
            context.person_aliases.get("von").map(String::as_str),
            Some("dayvon bennett")
        );

        let spanish = "Bad Bunny, cuyo nombre es Benito Antonio Martínez Ocasio, lanzó música.";
        let context = script_person_tokens(&[spanish], "es");
        assert_eq!(
            context.person_aliases.get("bad bunny").map(String::as_str),
            Some("benito antonio martínez ocasio")
        );

        let acronym = "RM is also known as Kim Namjoon.";
        let context = script_person_tokens(&[acronym], "en");
        assert_eq!(
            context
                .person_aliases
                .get("kim namjoon")
                .map(String::as_str),
            Some("rm")
        );
        assert_eq!(
            context.person_aliases.get("rm").map(String::as_str),
            Some("rm")
        );
        assert_eq!(
            context.person_aliases.get("namjoon").map(String::as_str),
            Some("rm")
        );

        let nickname = "Floyd Mayweather Jr. is a boxer also known by the nickname Money.";
        let context = script_person_tokens(&[nickname], "en");
        assert_eq!(
            context.person_aliases.get("money").map(String::as_str),
            Some("floyd mayweather jr")
        );
        assert_eq!(
            context
                .person_surnames
                .get("mayweather")
                .map(String::as_str),
            Some("Floyd Mayweather Jr")
        );
    }

    #[test]
    fn particle_surname_aliases_keep_the_whole_grounded_span() {
        let italian = "Stefano De Martino ha parlato.";
        let context = script_person_tokens(&[italian], "it");
        assert_eq!(
            context.person_aliases.get("de martino").map(String::as_str),
            Some("stefano de martino")
        );
        let french = "Marine Le Pen a parlé.";
        let context = script_person_tokens(&[french], "fr");
        assert_eq!(
            context.person_aliases.get("le pen").map(String::as_str),
            Some("marine le pen")
        );

        let tokens = tokenize_untyped("Le Pen a parlé.", "fr").unwrap();
        let mentions = context_person_mentions(Vec::new(), &tokens, &context, "fr");
        let people: Vec<&str> = mentions
            .iter()
            .filter(|entity| entity.r#type == "PERSON")
            .map(|entity| entity.text.as_str())
            .collect();
        assert_eq!(people, vec!["Le Pen"]);
    }

    #[test]
    fn adjacent_model_fragments_collapse_to_the_grounded_full_person_name() {
        let source = "Lil Durk worked with another artist.";
        let context = script_person_tokens(&[source], "en");
        let tokens = tokenize_untyped(source, "en").unwrap();
        let fragments = vec!["Lil", "Durk"]
            .into_iter()
            .zip(tokens.iter())
            .map(|(text, token)| VisualEntity {
                text: text.to_string(),
                r#type: "PERSON".to_string(),
                score: 0.8,
                start: token.start,
                end: token.end,
                evidence: text.to_string(),
            })
            .collect();
        let mentions = context_person_mentions(fragments, &tokens, &context, "en");
        let people: Vec<&str> = mentions
            .iter()
            .filter(|entity| entity.r#type == "PERSON")
            .map(|entity| entity.text.as_str())
            .collect();
        assert_eq!(people, vec!["Lil Durk"]);
    }

    #[test]
    fn isolated_title_article_is_not_a_person_alias() {
        let source = "The Eras Tour brought songs to the stage.";
        let context = script_person_tokens(&[source], "en");
        let tokens = tokenize_untyped(source, "en").unwrap();
        let first = &tokens[0];
        let existing = vec![VisualEntity {
            text: first.text.clone(),
            r#type: "PERSON".to_string(),
            score: 0.8,
            start: first.start,
            end: first.end,
            evidence: first.text.clone(),
        }];
        let mentions = context_person_mentions(existing, &tokens, &context, "en");
        assert!(!mentions
            .iter()
            .any(|entity| entity.text == "The" && entity.r#type == "PERSON"));
    }

    #[test]
    fn grounded_alias_retypes_only_an_exact_conflicting_span() {
        let source = "King Von worked with Von. Donald Trump visited Trump Tower.";
        let context = script_person_tokens(&[source], "en");
        let von_start = source.rfind("Von.").unwrap();
        let tower_start = source.find("Trump Tower").unwrap();
        let existing = vec![
            VisualEntity {
                text: "Von".into(),
                r#type: "WORK".into(),
                score: 0.9,
                start: von_start,
                end: von_start + 3,
                evidence: "Von".into(),
            },
            VisualEntity {
                text: "Trump Tower".into(),
                r#type: "FACILITY".into(),
                score: 0.9,
                start: tower_start,
                end: tower_start + "Trump Tower".len(),
                evidence: "Trump Tower".into(),
            },
        ];
        let tokens = tokenize_untyped(source, "en").unwrap();
        let mentions = context_person_mentions(existing, &tokens, &context, "en");
        assert!(mentions
            .iter()
            .any(|entity| entity.text == "Von" && entity.r#type == "PERSON"));
        assert!(!mentions.iter().any(|entity| {
            entity.text == "Trump" && entity.r#type == "PERSON" && entity.start == tower_start
        }));
        assert!(mentions
            .iter()
            .any(|entity| entity.text == "Trump Tower" && entity.r#type == "FACILITY"));
    }

    #[test]
    fn association_verb_and_preposition_correct_a_work_person_homonym() {
        let tokens = vec![
            parsed_token("worked", "work", "VERB", "root", 1, 0, 0, 6),
            parsed_token("with", "with", "ADP", "case", 2, 3, 7, 11),
            parsed_token("Lil", "Lil", "PROPN", "obl", 3, 1, 12, 15),
            parsed_token("Durk", "Durk", "PROPN", "compound", 4, 3, 16, 20),
        ];
        let mut candidates = vec![Candidate {
            text: "Lil Durk".into(),
            start: 12,
            end: 20,
            entity_type: Some("WORK".into()),
        }];

        mark_contextual_persons(&mut candidates, &tokens, "en");

        assert_eq!(candidates[0].entity_type.as_deref(), Some("PERSON"));
    }
}
