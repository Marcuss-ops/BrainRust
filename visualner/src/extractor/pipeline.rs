//! Extraction entry points: `extract`, `extract_with_context`,
//! `script_person_tokens` and the script-wide name context.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::types::{ExtractOptions, VisualEntity};

use self::person_context::context_person_mentions;
use super::location::{is_phrase_breaking_byte, mark_contextual_locations, starts_uppercase};
use super::names::{is_heading_surface, is_known_place, is_name_particle, opens_organization_name};
use super::phrases::{
    delimited_work_candidates_for_model, keeps_as_visual_candidate, noun_phrase_candidates,
    object_lexicon_candidates, type_object_head_nouns, type_relation_introduced_people,
    work_title_candidates,
};
use super::pos::is_stop_token;
use super::ranking::{entity_identity_key, named_entity_rank, score_entity};
use super::tokenizer::{tokenize, tokenize_untyped, Token};
use super::validation::validate_evidence;
use super::values::{self, value_candidates, Candidate};

/// One extraction pass returns entities, spelled-number candidates and the
/// analyzed tokens retained for downstream event grounding.
pub(crate) type SpelloutExtraction = (
    Vec<VisualEntity>,
    Vec<crate::spellout::WordNumberCandidate>,
    Vec<crate::types::AnalyzedToken>,
);

pub fn extract(source_text: &str, options: &ExtractOptions) -> Result<Vec<VisualEntity>, String> {
    extract_with_context(source_text, options, &ScriptContext::default())
}

/// Script-wide evidence that is only available after every scene is tokenized:
/// the tokens of the person names the script actually states. A one-token place
/// candidate that matches one of them ("Chiara", "Poggi" next to "Chiara
/// Poggi") is a name fragment, not a place. The set is derived from the text,
/// never from a word list.
#[derive(Debug, Default, Clone)]
pub struct ScriptContext {
    pub person_name_tokens: BTreeSet<String>,
    /// Full multi-token personal names explicitly present in the script.
    /// This allows an unambiguous one-token stage name or surname to point to
    /// its full identity without relying on a global alias dictionary.
    pub person_names: BTreeSet<String>,
    /// Alias -> full name, populated only from explicit alias/name statements
    /// in the transcript ("known as", "real name is", and equivalents).
    pub person_aliases: BTreeMap<String, String>,
    /// Surname -> full name for the two-word person names the script states
    /// ("Alberto Stasi" -> "stasi" -> "Alberto Stasi"). A later bare "Stasi"
    /// is that person, not a visual concept and not a second identity. Only
    /// unambiguous two-token runs qualify: a longer run ("Hall of Fame"), an
    /// institution ("Corte d'Assise") or a surname shared by two people
    /// contributes nothing, so a common phrase never becomes a person.
    pub person_surnames: BTreeMap<String, String>,
    /// Given name -> full name for the two-word person names the script states
    /// ("Ilary Blasi" -> "ilary" -> "Ilary Blasi"). A later bare given name is
    /// that person, not a visual concept. Only unambiguous runs qualify: a
    /// shared given name, a place or a curated institution contributes nothing.
    pub person_given_names: BTreeMap<String, String>,
}

/// `extract` with script-wide context. The engine builds the context once per
/// script and passes the same value to every scene.
pub fn extract_with_context(
    source_text: &str,
    options: &ExtractOptions,
    context: &ScriptContext,
) -> Result<Vec<VisualEntity>, String> {
    Ok(extract_with_context_and_spellout(source_text, options, context)?.0)
}

/// Same extraction as [`extract_with_context`], but also returns the spelled
/// number candidates it already computed. The scene analysis needs them for
/// dates and charts; recomputing the ICU RBNF scan would double the cost of
/// every scene for the exact same spans.
pub(crate) fn extract_with_context_and_spellout(
    source_text: &str,
    options: &ExtractOptions,
    context: &ScriptContext,
) -> Result<SpelloutExtraction, String> {
    extract_with_context_and_spellout_mode(source_text, options, context, false)
}

pub(crate) fn extract_with_context_and_spellout_preserving_mentions(
    source_text: &str,
    options: &ExtractOptions,
    context: &ScriptContext,
) -> Result<SpelloutExtraction, String> {
    extract_with_context_and_spellout_mode(source_text, options, context, true)
}

/// Inputs shared by every extraction stage. One borrow-only struct keeps the
/// stage functions at a single argument instead of threading the same five
/// references through each call.
struct ExtractionStage<'a> {
    source_text: &'a str,
    language: &'a str,
    tokens: &'a [Token],
    token_lower: &'a [String],
}

/// The typed candidate pool plus the spans and NER state later stages need.
struct CandidatePool {
    candidates: Vec<Candidate>,
    work_spans: Vec<(usize, usize)>,
    model_active: bool,
    model_candidates: Vec<Candidate>,
}

/// Candidate generation and typing: tokenizer phrases, GLiNER spans, work
/// titles, object/values and the contextual type passes. This is the first
/// half of the former single 338-line function.
fn build_candidate_pool(stage: &ExtractionStage<'_>) -> Result<CandidatePool, String> {
    let ExtractionStage {
        source_text,
        language,
        tokens,
        token_lower,
    } = *stage;
    let mut candidates = noun_phrase_candidates(tokens, token_lower, source_text, language);
    let (model_active, mut model_candidates) = super::ner::candidates(source_text, language)?;
    // A verified lexical type is evidence the generic NER label must not erase.
    // Keep this data-driven: a curated WORK/ORG/LOCATION can correct a model
    // PERSON label without adding an entity-specific branch here.
    prefer_curated_model_types(&mut model_candidates);
    mark_contextual_works(&mut model_candidates, tokens, language);
    add_nested_curated_places(&mut model_candidates, tokens, language);
    for model_candidate in &model_candidates {
        candidates.retain(|candidate| {
            let nested =
                candidate.start >= model_candidate.start && candidate.end <= model_candidate.end;
            let conflicting_type =
                candidate.entity_type.as_deref() != model_candidate.entity_type.as_deref();
            !(nested
                && conflicting_type
                && !candidate.entity_type.as_deref().is_some_and(|kind| {
                    values::curated_typed_entity(&candidate.text).as_deref() == Some(kind)
                }))
        });
    }
    let mut work_candidates =
        delimited_work_candidates_for_model(source_text, model_active, &model_candidates);
    work_candidates.extend(work_title_candidates(tokens, source_text, language));
    // A dependency-grounded publication/release cue is stronger than a
    // conflicting model type on the exact same span. Remove only that exact
    // model row; nested people in a longer title are discarded by the work
    // span containment pass below.
    model_candidates.retain(|model| {
        !work_candidates.iter().any(|work| {
            model.start == work.start
                && model.end == work.end
                && model.entity_type.as_deref() != Some("WORK")
        })
    });
    candidates.extend(model_candidates.iter().cloned());
    let mut work_spans: Vec<(usize, usize)> = work_candidates
        .iter()
        .map(|work| (work.start, work.end))
        .collect();
    candidates.extend(work_candidates.iter().cloned());
    if model_active {
        candidates.retain(|candidate| {
            let Some(kind) = candidate.entity_type.as_deref() else {
                return true;
            };
            if !is_ner_entity_type(kind) {
                return true;
            }
            model_candidates.iter().any(|model| {
                model.start == candidate.start
                    && model.end == candidate.end
                    && model.entity_type.as_deref() == Some(kind)
            }) || (kind == "WORK"
                && work_candidates
                    .iter()
                    .any(|work| work.start == candidate.start && work.end == candidate.end))
                || values::curated_typed_entity(&candidate.text).as_deref() == Some(kind)
        });
    }
    work_spans.extend(candidates.iter().filter_map(|candidate| {
        (candidate.entity_type.as_deref() == Some("WORK"))
            .then_some((candidate.start, candidate.end))
    }));
    for object in object_lexicon_candidates(tokens, token_lower, source_text, language) {
        if let Some(existing) = candidates
            .iter_mut()
            .find(|candidate| candidate.start == object.start && candidate.end == object.end)
        {
            existing.entity_type = Some("OBJECT".to_string());
        } else {
            candidates.push(object);
        }
    }
    type_object_head_nouns(&mut candidates, tokens, language);
    candidates.extend(value_candidates(source_text, language));
    // A curated outlet domain is one whole token the noun-phrase pass cannot
    // see (the tokenizer splits at the dot). It joins after the model filters,
    // because it is explicit lexical knowledge, not an NER proposal.
    candidates.extend(values::media_outlet_domain_candidates(
        source_text,
        language,
    ));
    // Collapse the outlet twin BEFORE the contextual typing pass: the pass
    // may upgrade the surviving span to ORG when the sentence has a verb that
    // takes an organization as its object, and that evidence must win over the
    // default outlet type.
    collapse_media_outlet_duplicates(&mut candidates);
    if !model_active {
        type_relation_introduced_people(&mut candidates, tokens, source_text, language);
        mark_contextual_organizations(&mut candidates, tokens, language);
        mark_subject_organizations(&mut candidates, tokens, source_text, language);
        split_organization_person_appositions(&mut candidates, tokens, source_text, language);
        // A proper-name run can claim a facility before the facility classifier
        // sees it ("Стадион Северный" is two `nsubj` tokens). Promote the run
        // when the curated facility head plus a capitalized companion is
        // stronger evidence than the person fallback.
        for candidate in &mut candidates {
            if candidate.entity_type.as_deref() == Some("PERSON")
                && values::classify_value_type(&candidate.text, true, true, true, language)
                    == "FACILITY"
            {
                candidate.entity_type = Some("FACILITY".to_string());
            }
        }
    }
    // Contextual evidence is a correction pass for ambiguous source mentions,
    // including model-labelled locations. It therefore runs independently of
    // whether the optional NER model produced the initial candidate set.
    mark_contextual_persons(&mut candidates, tokens, language);
    // Positive local geographic syntax can correct an ambiguous model PERSON
    // label (e.g. a city name followed by a capital/country cue). Exact places
    // still keep their own spans, so a person with the same name remains
    // distinct in another scene.
    mark_contextual_locations(&mut candidates, tokens, source_text, language);
    let organization_spans: Vec<(usize, usize)> = candidates
        .iter()
        .filter(|candidate| {
            matches!(
                candidate.entity_type.as_deref(),
                Some("ORG" | "ORGANIZATION")
            ) || matches!(
                values::classify_value_type(&candidate.text, true, true, true, language).as_str(),
                "ORG" | "ORGANIZATION"
            )
        })
        .map(|candidate| (candidate.start, candidate.end))
        .collect();
    candidates.retain(|candidate| {
        let nested_in_work = work_spans.iter().any(|(start, end)| {
            candidate.start >= *start
                && candidate.end <= *end
                && (candidate.start, candidate.end) != (*start, *end)
        });
        let nested_in_organization = candidate.entity_type.as_deref() == Some("LOCATION")
            && organization_spans.iter().any(|(org_start, org_end)| {
                let linked_word = word_before(tokens, candidate.start)
                    .map(str::to_lowercase)
                    .unwrap_or_default();
                let base_language = semantic_core::text::base_language(language);
                let articulated_link = semantic_core::lexicon::lexicon()
                    .gazetteer
                    .name_particles
                    .get(base_language)
                    .is_some_and(|particles| particles.contains(&linked_word));
                *org_start < candidate.start && *org_end >= candidate.end && articulated_link
            });
        !nested_in_work && !nested_in_organization
    });
    // Explicitly typed names outrank contextual guesses on the same surface.
    // This prevents one mention from registering once as a facility and again
    // as a nearby location just because a relation cue appeared in its sentence.
    if !model_active {
        for candidate in &mut candidates {
            if candidate.entity_type.is_some() {
                continue;
            }
            if let Some(kind) = values::curated_typed_entity(&candidate.text) {
                let organization =
                    values::classify_value_type(&candidate.text, true, true, true, language)
                        == "ORG";
                candidate.entity_type = Some(if kind == "LOCATION" && organization {
                    "ORG".to_string()
                } else {
                    kind
                });
            }
        }
    }
    let appositional_location_fragments = appositional_fragment_spans(&candidates);
    candidates.retain(|candidate| {
        !appositional_location_fragments.contains(&(candidate.start, candidate.end))
    });
    Ok(CandidatePool {
        candidates,
        work_spans,
        model_active,
        model_candidates,
    })
}

/// Grounding validation, scoring and the apposition/fragment filters. This is
/// the second half of the former single function.
fn validate_and_score(
    stage: &ExtractionStage<'_>,
    candidates: Vec<Candidate>,
    spelled_candidates: &[crate::spellout::WordNumberCandidate],
    model_active: bool,
    model_candidates: &[Candidate],
    work_spans: &[(usize, usize)],
    context: &ScriptContext,
) -> Vec<VisualEntity> {
    let ExtractionStage {
        source_text,
        language,
        tokens,
        ..
    } = *stage;
    let spelled_ranges: Vec<(usize, usize, String)> = spelled_candidates
        .iter()
        .map(|number| (number.start, number.end, number.entity_type.to_string()))
        .collect();
    let mut candidates = candidates;
    candidates.extend(spelled_candidates.iter().map(|number| {
        let text = source_text[number.start..number.end].to_string();
        Candidate {
            text,
            start: number.start,
            end: number.end,
            entity_type: Some(number.entity_type.to_string()),
        }
    }));
    let scored: Vec<VisualEntity> = candidates
        .into_iter()
        // The spelled-number projection owns its span: a bare token candidate
        // over the same bytes ("duemilasette") would otherwise shadow the
        // typed DATE with a generic VISUAL_CONCEPT.
        .filter(|candidate| {
            // When a title is also a spelled number ("Seven"), the contextual
            // work span owns the exact bytes and only its WORK candidate may
            // remain. Keeping both types would make downstream image binding
            // see an ambiguous identity.
            if work_spans.contains(&(candidate.start, candidate.end))
                && candidate.entity_type.as_deref() != Some("WORK")
            {
                return false;
            }
            !spelled_ranges.iter().any(|(start, end, kind)| {
                candidate.start < *end
                    && *start < candidate.end
                    && candidate.entity_type.as_deref() != Some(kind.as_str())
                    // A numeric title such as "Seven" may also be emitted
                    // by the number spellout lane. A dependency-grounded
                    // WORK span (for example the object of "released") owns
                    // the exact bytes and must survive that lexical collision.
                    && !(candidate.entity_type.as_deref() == Some("WORK")
                        && work_spans.contains(&(candidate.start, candidate.end)))
            })
        })
        // A bare number followed by a scale word ("2" in "2 Millionen") is
        // part of a scaled quantity; the value span carries it, so the bare
        // number must not become an entity that charts as 2.0.
        .filter(|candidate| {
            let bare = candidate
                .text
                .chars()
                .all(|c| c.is_ascii_digit() || matches!(c, '.' | ','));
            !(bare && values::scale_word_follows(source_text, candidate.end))
        })
        .filter(|candidate| !is_heading_surface(&candidate.text))
        .filter(|candidate| keeps_as_visual_candidate(candidate, tokens, language))
        .filter_map(|c| validate_evidence(c, source_text, tokens, language))
        .filter(|entity| model_keeps(entity, model_active, model_candidates, work_spans, language))
        .filter(|entity| !is_era_marker_person(entity, source_text))
        .filter(|entity| structurally_specific_visual_concept(entity, tokens))
        .map(score_entity)
        .collect();
    let scored = add_nested_places_to_typed_events(scored, tokens, language);
    // The untyped twin of an outlet is only classified during evidence
    // validation, so the candidate-level collapse cannot see it yet. Collapse
    // again on the validated entities: one span, one type.
    let scored = collapse_media_outlet_entities(scored);
    let appositional_location_fusions = appositional_entity_spans(&scored);
    let scored: Vec<VisualEntity> = scored
        .into_iter()
        .filter(|entity| !appositional_location_fusions.contains(&(entity.start, entity.end)))
        .collect();
    // Curated knowledge outranks a value reading: "Apollo 11" and "Fórmula 1"
    // are named missions and competitions, not bare numbers, and the value
    // lane sees only the digit run.
    let scored: Vec<VisualEntity> = scored
        .into_iter()
        .map(|mut entity| {
            if !matches!(entity.r#type.as_str(), "NUMBER" | "DATE") {
                return entity;
            }
            if let Some(kind) = values::curated_typed_entity(&entity.text) {
                entity.r#type = kind;
            }
            entity
        })
        .collect();
    // The German possessive split runs before the demotion: "Merkels Amtszeit"
    // is a person plus a noun, and the demotion would see only the noun.
    let scored = split_german_genitive_persons(scored, tokens, context, language);
    let scored = demote_compound_persons(scored, tokens, language);
    // A bare given name or surname the script already tied to a full name is
    // that person, not a visual concept. The promotion runs before the
    // fragment filter: that filter drops a one-token place that is a token of
    // a person name ("Douglas"), which is exactly the mention to keep.
    let scored = promote_person_alias_entities(scored, context, tokens, language);
    let entities = drop_name_fragments(scored, context, source_text);
    context_person_mentions(entities, tokens, context, language)
}

/// Keeps a typed candidate when the model confirms it, or when the candidate
/// is a curated place the model may miss: gazetteer knowledge is grounding,
/// not a heuristic guess.
fn model_keeps(
    entity: &VisualEntity,
    model_active: bool,
    model_candidates: &[Candidate],
    work_spans: &[(usize, usize)],
    language: &str,
) -> bool {
    if !model_active || !is_ner_entity_type(&entity.r#type) {
        return true;
    }
    model_candidates.iter().any(|model| {
        model.start == entity.start
            && model.end == entity.end
            && model.entity_type.as_deref() == Some(entity.r#type.as_str())
    }) || (entity.r#type == "WORK" && work_spans.contains(&(entity.start, entity.end)))
        || values::curated_typed_entity(&entity.text).as_deref() == Some(entity.r#type.as_str())
        || (entity.r#type == "LOCATION"
            && semantic_core::lexicon::lexicon().is_place(&entity.text, language))
}

fn prefer_curated_model_types(candidates: &mut [Candidate]) {
    for candidate in candidates {
        if let Some(kind) = values::curated_typed_entity(&candidate.text) {
            candidate.entity_type = Some(kind);
        }
    }
}

/// Correct a model's PERSON label when its exact mention is syntactically
/// attached to a generic publication/media head. The head is language data;
/// the entity surface is never looked up in a list of known show names.
fn mark_contextual_works(candidates: &mut [Candidate], tokens: &[Token], language: &str) {
    let heads = semantic_core::lexicon::lexicon()
        .language_profiles
        .work_head_terms(language);
    if heads.is_empty() {
        return;
    }
    for candidate in candidates.iter_mut() {
        if !matches!(candidate.entity_type.as_deref(), None | Some("PERSON")) {
            continue;
        }
        let mention: Vec<&Token> = tokens
            .iter()
            .filter(|token| token.start >= candidate.start && token.end <= candidate.end)
            .collect();
        let Some(first) = mention.first() else {
            continue;
        };
        if mention
            .iter()
            .any(|token| token.sentence_id != first.sentence_id)
        {
            continue;
        }
        let linked_head = tokens.iter().any(|head| {
            head.sentence_id == first.sentence_id
                && heads.iter().any(|term| {
                    head.lemma
                        .as_deref()
                        .unwrap_or(&head.text)
                        .eq_ignore_ascii_case(term)
                })
                && mention.iter().any(|token| {
                    token.id.is_some_and(|id| head.head == Some(id))
                        || head.id.is_some_and(|id| token.head == Some(id))
                })
        });
        if linked_head {
            // The candidate was already grounded by NER. Keeping its exact
            // offsets preserves UTF-8 source provenance and avoids absorbing
            // a preceding narrative wrapper into the title.
            candidate.entity_type = Some("WORK".to_string());
        }
    }
}

/// A broad event title can contain a place that the NER model did not emit as
/// its own span. Preserve that nested place when the gazetteer confirms the
/// exact PROPN token; the enclosing EVENT/AWARD label does not own the place.
fn add_nested_curated_places(candidates: &mut Vec<Candidate>, tokens: &[Token], language: &str) {
    let parents: Vec<(usize, usize)> = candidates
        .iter()
        .filter(|candidate| matches!(candidate.entity_type.as_deref(), Some("EVENT" | "AWARD")))
        .map(|candidate| (candidate.start, candidate.end))
        .collect();
    for token in tokens {
        let proper_name = token.upos.as_deref() == Some("PROPN")
            || (starts_uppercase(&token.text)
                && !matches!(
                    token.upos.as_deref(),
                    Some("ADP" | "AUX" | "CCONJ" | "DET" | "PART" | "PRON" | "SCONJ" | "VERB")
                ));
        if !proper_name
            || !semantic_core::lexicon::lexicon().is_place(&token.text, language)
            || !(parents
                .iter()
                .any(|(start, end)| token.start >= *start && token.end <= *end)
                || event_title_location_modifier(token, tokens, language))
            || candidates.iter().any(|candidate| {
                candidate.start == token.start
                    && candidate.end == token.end
                    && candidate.entity_type.as_deref() == Some("LOCATION")
            })
        {
            continue;
        }
        candidates.push(Candidate {
            text: token.text.clone(),
            start: token.start,
            end: token.end,
            entity_type: Some("LOCATION".into()),
        });
    }
}

fn event_title_location_modifier(place: &Token, tokens: &[Token], language: &str) -> bool {
    let Some(place_index) = tokens.iter().position(|token| token.start == place.start) else {
        return false;
    };
    let Some(connector_index) = place_index.checked_sub(1) else {
        return false;
    };
    let connector = &tokens[connector_index].text;
    if !semantic_core::language_packs::get(language)
        .is_some_and(|pack| pack.is_function_word(&connector.to_lowercase()))
    {
        return false;
    }
    tokens[..connector_index]
        .iter()
        .rev()
        .take(3)
        .any(|token| semantic_core::lexicon::lexicon().is_event_head(&token.text))
}

fn add_nested_places_to_typed_events(
    mut entities: Vec<VisualEntity>,
    tokens: &[Token],
    language: &str,
) -> Vec<VisualEntity> {
    let parents: Vec<(usize, usize)> = entities
        .iter()
        .filter(|entity| matches!(entity.r#type.as_str(), "EVENT" | "AWARD"))
        .map(|entity| (entity.start, entity.end))
        .collect();
    for token in tokens {
        let proper_name = token.upos.as_deref() == Some("PROPN")
            || (starts_uppercase(&token.text)
                && !matches!(
                    token.upos.as_deref(),
                    Some("ADP" | "AUX" | "CCONJ" | "DET" | "PART" | "PRON" | "SCONJ" | "VERB")
                ));
        if !proper_name
            || !semantic_core::lexicon::lexicon().is_place(&token.text, language)
            || !parents
                .iter()
                .any(|(start, end)| token.start >= *start && token.end <= *end)
            || entities
                .iter()
                .any(|entity| entity.start == token.start && entity.end == token.end)
        {
            continue;
        }
        entities.push(score_entity(VisualEntity {
            text: token.text.clone(),
            r#type: "LOCATION".into(),
            score: 0.0,
            start: token.start,
            end: token.end,
            evidence: token.text.clone(),
        }));
    }
    entities
}

/// Suppress a PERSON reading only when the exact mention is part of a data
/// driven era marker and a year immediately precedes the marker.
fn is_era_marker_person(entity: &VisualEntity, source: &str) -> bool {
    if entity.r#type != "PERSON" {
        return false;
    }
    semantic_core::lexicon::lexicon()
        .orthography
        .era_markers
        .iter()
        .any(|era| {
            let marker = era.marker.as_str();
            source.char_indices().any(|(start, _)| {
                let Some(end) = start.checked_add(marker.len()) else {
                    return false;
                };
                let Some(found) = source.get(start..end) else {
                    return false;
                };
                if !found.eq_ignore_ascii_case(marker) || entity.start < start || entity.end > end {
                    return false;
                }
                let prefix = source.get(..start).unwrap_or("").trim_end();
                let digits = prefix
                    .chars()
                    .rev()
                    .take_while(char::is_ascii_digit)
                    .count();
                digits > 0
                    && digits <= 4
                    && prefix
                        .chars()
                        .rev()
                        .nth(digits)
                        .is_none_or(|ch| !ch.is_ascii_digit())
            })
        })
}

#[cfg(test)]
mod curated_model_type_tests {
    use super::{
        add_nested_curated_places, add_nested_places_to_typed_events, is_era_marker_person,
        mark_contextual_works, prefer_curated_model_types, Candidate,
    };
    use crate::types::VisualEntity;

    #[test]
    fn curated_editorial_type_corrects_a_conflicting_ner_label() {
        let mut candidates = vec![Candidate {
            text: "Amici".into(),
            start: 20,
            end: 25,
            entity_type: Some("PERSON".into()),
        }];

        prefer_curated_model_types(&mut candidates);

        assert_eq!(candidates[0].entity_type.as_deref(), Some("WORK"));
    }

    #[test]
    fn syntactically_attached_generic_program_head_corrects_unknown_title_type() {
        // `Zeta Talent` is deliberately absent from the gazetteer. The
        // dependency from the title head to `programma` supplies the type.
        let source = "Ha condotto il programma Zeta Talent.";
        let start = source.find("Zeta Talent").unwrap();
        let mut candidates = vec![Candidate {
            text: "Zeta Talent".into(),
            start,
            end: start + "Zeta Talent".len(),
            entity_type: Some("PERSON".into()),
        }];
        let tokens = vec![
            token("programma", 15, 24, 4, Some(5), "NOUN", "obj"),
            token("Zeta", 25, 29, 5, Some(4), "PROPN", "nmod"),
            token("Talent", 30, 36, 6, Some(5), "PROPN", "flat:name"),
        ];

        mark_contextual_works(&mut candidates, &tokens, "it");

        assert_eq!(candidates[0].entity_type.as_deref(), Some("WORK"));
        assert_eq!(
            source.get(candidates[0].start..candidates[0].end),
            Some("Zeta Talent")
        );
    }

    #[test]
    fn unlinked_work_word_does_not_retype_a_person() {
        let mut candidates = vec![Candidate {
            text: "Maria".into(),
            start: 0,
            end: 5,
            entity_type: Some("PERSON".into()),
        }];
        let tokens = vec![
            token("Maria", 0, 5, 1, Some(2), "PROPN", "nsubj"),
            super::Token {
                sentence_id: Some(2),
                ..token("programma", 20, 30, 2, Some(0), "NOUN", "root")
            },
        ];

        mark_contextual_works(&mut candidates, &tokens, "it");

        assert_eq!(candidates[0].entity_type.as_deref(), Some("PERSON"));
    }

    #[test]
    fn generic_work_heads_are_language_data_across_supported_profiles() {
        for (language, cue) in [
            ("en", "show"),
            ("de", "Sendung"),
            ("es", "programa"),
            ("pt", "programa"),
            ("fr", "émission"),
        ] {
            let source = format!("{cue} Nova");
            let start = source.find("Nova").unwrap();
            let mut candidates = vec![Candidate {
                text: "Nova".into(),
                start,
                end: start + "Nova".len(),
                entity_type: Some("PERSON".into()),
            }];
            let tokens = vec![
                token(cue, 0, cue.len(), 1, Some(2), "NOUN", "compound"),
                token(
                    "Nova",
                    cue.len() + 1,
                    source.len(),
                    2,
                    Some(1),
                    "PROPN",
                    "nmod",
                ),
            ];

            mark_contextual_works(&mut candidates, &tokens, language);

            assert_eq!(
                candidates[0].entity_type.as_deref(),
                Some("WORK"),
                "language={language}, cue={cue}"
            );
        }
    }

    fn token(
        text: &str,
        start: usize,
        end: usize,
        id: i32,
        head: Option<i32>,
        upos: &str,
        dependency: &str,
    ) -> super::Token {
        super::Token {
            text: text.into(),
            start,
            end,
            upos: Some(upos.into()),
            lemma: Some(text.to_lowercase()),
            features: None,
            dependency: Some(dependency.into()),
            id: Some(id),
            head,
            sentence_id: Some(1),
        }
    }

    #[test]
    fn nested_place_in_award_title_keeps_its_exact_span() {
        let text = "Grande Prêmio de Mônaco";
        let start = text.rfind("Mônaco").unwrap();
        let tokens = vec![super::Token {
            text: "Mônaco".into(),
            start,
            end: text.len(),
            upos: Some("PROPN".into()),
            lemma: None,
            features: None,
            dependency: None,
            id: Some(1),
            head: Some(0),
            sentence_id: Some(1),
        }];
        let mut candidates = vec![Candidate {
            text: text.into(),
            start: 0,
            end: text.len(),
            entity_type: Some("AWARD".into()),
        }];
        add_nested_curated_places(&mut candidates, &tokens, "pt");
        let place = candidates
            .iter()
            .find(|candidate| candidate.text == "Mônaco");
        assert!(
            place.is_some(),
            "gazetteer-backed nested place was not retained"
        );
        let place = place.unwrap();
        assert_eq!(&text[place.start..place.end], "Mônaco");
        assert_eq!(place.entity_type.as_deref(), Some("LOCATION"));
        let resolved = add_nested_places_to_typed_events(
            vec![crate::types::VisualEntity {
                text: text.into(),
                r#type: "AWARD".into(),
                score: 0.5,
                start: 0,
                end: text.len(),
                evidence: text.into(),
            }],
            &tokens,
            "pt",
        );
        let place = resolved
            .iter()
            .find(|entity| entity.text == "Mônaco")
            .unwrap();
        assert_eq!(place.r#type, "LOCATION");
        assert_eq!(&text[place.start..place.end], "Mônaco");

        let spans = ["Grande", "Prêmio", "de", "Mônaco"];
        let tokens: Vec<_> = spans
            .iter()
            .map(|word| {
                let start = text.find(word).unwrap();
                super::Token {
                    text: (*word).into(),
                    start,
                    end: start + word.len(),
                    upos: Some(if *word == "Mônaco" { "PROPN" } else { "NOUN" }.into()),
                    lemma: None,
                    features: None,
                    dependency: None,
                    id: None,
                    head: None,
                    sentence_id: None,
                }
            })
            .collect();
        let mut candidates = Vec::new();
        add_nested_curated_places(&mut candidates, &tokens, "pt");
        assert!(candidates
            .iter()
            .any(|candidate| candidate.text == "Mônaco"));
    }

    #[test]
    fn era_marker_person_requires_a_preceding_year() {
        let with_year = "ano 80 dopo Cristo";
        let start = with_year.rfind("Cristo").unwrap();
        let entity = VisualEntity {
            text: "Cristo".into(),
            r#type: "PERSON".into(),
            score: 0.5,
            start,
            end: start + 6,
            evidence: "Cristo".into(),
        };
        assert!(is_era_marker_person(&entity, with_year));
        assert!(!is_era_marker_person(&entity, "Cristo racconta la storia"));
    }
}

/// Deterministic ranking, identity dedupe and the top-N selection (plus every
/// mention when the caller asked to preserve them).
fn rank_and_select(
    scored: Vec<VisualEntity>,
    options: &ExtractOptions,
    preserve_mentions: bool,
    context: &ScriptContext,
) -> Vec<VisualEntity> {
    let mut scored = scored;
    // Rank: highest score first; ties broken by earliest start offset so
    // the order is deterministic across 100/100 runs.
    scored.sort_by(|a, b| {
        named_entity_rank(a)
            .cmp(&named_entity_rank(b))
            .then(
                b.score
                    .partial_cmp(&a.score)
                    .unwrap_or(std::cmp::Ordering::Equal),
            )
            .then(a.start.cmp(&b.start))
            .then(a.text.cmp(&b.text))
            // Same span and surface can still differ by type (a curated name
            // and a contextual guess); without this the stable sort would
            // preserve an order that depends on the producer.
            .then_with(|| a.r#type.cmp(&b.r#type))
    });
    // A possessive mention is the same identity as its non-possessive form.
    // Deduplicate before applying top-N so "Michael Jordan" and
    // "Michael Jordan's" cannot consume two entity slots.
    //
    // The identity key is hashed into an index map: the previous scan
    // recomputed `entity_identity_key` (a `to_lowercase` + `format!`) for every
    // already-accepted candidate on every incoming entity, which is O(N²)
    // String allocations per extraction call.
    let mut unique: Vec<VisualEntity> = Vec::with_capacity(scored.len());
    let mut index_by_key: HashMap<String, usize> = HashMap::with_capacity(scored.len());
    let mut mention_spans: HashMap<String, Vec<VisualEntity>> = HashMap::new();
    let mut seen_spans: HashMap<String, BTreeSet<(usize, usize)>> = HashMap::new();
    for entity in scored {
        let key = extraction_identity_key(&entity, context);
        if seen_spans
            .entry(key.clone())
            .or_default()
            .insert((entity.start, entity.end))
        {
            mention_spans
                .entry(key.clone())
                .or_default()
                .push(entity.clone());
        }
        if let Some(&existing_idx) = index_by_key.get(&key) {
            // The representative controls ranking and query text. Keep all
            // distinct evidence spans separately for the semantic manifest.
            let existing = &mut unique[existing_idx];
            // A possessive mention is the same identity as its stem, but it is
            // not the person's surface in the manifest: prefer "Donald Trump"
            // when the first representative was "Donald Trump's".
            let prefer_non_possessive = existing
                .text
                .strip_suffix("'s")
                .or_else(|| existing.text.strip_suffix("’s"))
                .is_some_and(|stem| stem == entity.text);
            if prefer_non_possessive
                || (existing.r#type == "PERSON"
                    && !is_canonical_person_surface(existing, context)
                    && is_canonical_person_surface(&entity, context))
            {
                *existing = entity;
            }
            continue;
        }
        index_by_key.insert(key, unique.len());
        unique.push(entity);
    }
    let selected = reserve_numeric_slots(unique, options.top_n());
    if !preserve_mentions {
        return selected;
    }
    let selected_keys: BTreeSet<String> = selected
        .iter()
        .map(|entity| extraction_identity_key(entity, context))
        .collect();
    let mut mentions: Vec<VisualEntity> = mention_spans
        .into_iter()
        .filter(|(key, _)| selected_keys.contains(key))
        .flat_map(|(_, mentions)| mentions)
        .collect();
    // `mention_spans` is a HashMap, so this comparator is the only thing that
    // makes the preserved-mention order deterministic; a complete ordering
    // must include the type, or two same-span candidates flip per process.
    mentions.sort_by(|a, b| {
        named_entity_rank(a)
            .cmp(&named_entity_rank(b))
            .then(
                b.score
                    .partial_cmp(&a.score)
                    .unwrap_or(std::cmp::Ordering::Equal),
            )
            .then(a.start.cmp(&b.start))
            .then(a.text.cmp(&b.text))
            .then_with(|| a.r#type.cmp(&b.r#type))
    });
    mentions
}

fn extract_with_context_and_spellout_mode(
    source_text: &str,
    options: &ExtractOptions,
    context: &ScriptContext,
    preserve_mentions: bool,
) -> Result<SpelloutExtraction, String> {
    let language = options.language.trim();
    if language.is_empty() {
        return Err("VisualNER language is required".to_string());
    }
    let tokens = tokenize(source_text, language)?;
    let analyzed_tokens = tokens
        .iter()
        .map(|token| crate::types::AnalyzedToken {
            text: token.text.clone(),
            lemma: token.lemma.clone(),
            upos: token.upos.clone(),
            features: token.features.clone(),
            dependency: token.dependency.clone(),
            id: token.id,
            head: token.head,
            sentence_id: token.sentence_id,
            start: token.start,
            end: token.end,
        })
        .collect();
    // One case-folded copy per token, shared by the curated-name matcher and
    // the object lexicon instead of re-folding every token per probe.
    let token_lower: Vec<String> = tokens
        .iter()
        .map(|token| token.text.to_lowercase())
        .collect();
    let stage = ExtractionStage {
        source_text,
        language,
        tokens: &tokens,
        token_lower: &token_lower,
    };
    let pool = build_candidate_pool(&stage)?;
    let spelled_candidates = crate::spellout::candidates(source_text, language)?;
    let scored = validate_and_score(
        &stage,
        pool.candidates,
        &spelled_candidates,
        pool.model_active,
        &pool.model_candidates,
        &pool.work_spans,
        context,
    );
    let selected = rank_and_select(scored, options, preserve_mentions, context);
    Ok((selected, spelled_candidates, analyzed_tokens))
}

/// Word immediately before `offset`, read from the token list instead of
/// re-splitting the source prefix for every candidate.
fn word_before(tokens: &[Token], offset: usize) -> Option<&str> {
    tokens
        .iter()
        .rev()
        .find(|token| token.start < offset)
        .map(|token| token.text.as_str())
}

#[path = "pipeline/person_context/mod.rs"]
mod person_context;
pub use person_context::script_person_tokens;
use person_context::*;
