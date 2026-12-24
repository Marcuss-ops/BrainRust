use super::*;

/// Promotes a one-token proper noun that is the `nsubj` of a personal verb.
///
/// A mononym such as "Shakira nació en Barranquilla" carries no second token
/// and no gazetteer entry, so the capitalized-run rules cannot see a person.
/// Subject position of a lexical verb is the evidence: copulas and auxiliaries
/// are excluded, and every curated type (place, brand, organization, work)
/// keeps its curated type.
pub(crate) fn mark_contextual_persons(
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

pub(crate) fn has_person_association_cue(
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

/// `known`: the key is a name/alias/surname of the script context, or the
/// first/last token of a stated name. The first and last token of a stated
/// name are mentions of that person even when the alias map refused them: a
/// surname that is also a town ("Buster Douglas") and a given name that is
/// also a town ("Belén") never enter the map.
fn is_known_person_key(key: &str, context: &ScriptContext) -> bool {
    context.person_given_names.contains_key(key)
        || context.person_surnames.contains_key(key)
        || context.person_aliases.contains_key(key)
        || context.person_names.contains(key)
        || is_name_token_key(key, context)
}

/// `grounded_alias`: like `known` but without the direct `person_names` hit.
fn is_grounded_alias_key(key: &str, context: &ScriptContext) -> bool {
    context.person_given_names.contains_key(key)
        || context.person_surnames.contains_key(key)
        || context.person_aliases.contains_key(key)
        || is_name_token_key(key, context)
}

fn is_name_token_key(key: &str, context: &ScriptContext) -> bool {
    context.person_names.iter().any(|name| {
        name.split_whitespace()
            .next()
            .is_some_and(|first| first == key)
            || name
                .split_whitespace()
                .last()
                .is_some_and(|last| last == key)
    })
}

/// Removes PERSON entities that are stopwords without an explicit alias.
fn retain_non_stopword_persons(
    out: &mut Vec<VisualEntity>,
    context: &ScriptContext,
    language: &str,
) {
    out.retain(|entity| {
        entity.r#type != "PERSON"
            || !crate::extractor::stopwords::is_stop_word(&entity.text, language)
            || context
                .person_aliases
                .contains_key(&entity.text.to_lowercase())
    });
}

/// Synthesizes the mentions of the multi-token aliases whose exact token span
/// appears in the text and prunes fully contained model fragments.
fn synthesize_multi_token_alias_mentions(
    out: &mut Vec<VisualEntity>,
    tokens: &[Token],
    context: &ScriptContext,
    language: &str,
) {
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
            // as one mention and discard only fully contained fragments.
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
}

/// A German genitive names the person whose name is its stem
/// ("Merkels" → "Merkel").
fn german_genitive_stem_is_known(key: &str, context: &ScriptContext) -> bool {
    key.ends_with('s')
        && (is_known_person_key(&key[..key.len() - 1], context)
            || (key.len() > 4 && context.person_name_tokens.contains(&key[..key.len() - 1])))
}

/// Scans the single tokens and synthesizes the mentions: English possessive,
/// German genitive, elided article, stopword and already-typed entity rules.
fn synthesize_single_token_mentions(
    out: &mut Vec<VisualEntity>,
    tokens: &[Token],
    context: &ScriptContext,
    language: &str,
) {
    let capitalized_nouns = semantic_core::lexicon::lexicon()
        .language_profiles
        .capitalized_nouns(language);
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
                    || key_before_case.strip_suffix('s').is_some_and(|stem| {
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
        if crate::extractor::stopwords::is_stop_word(&key, language) {
            continue;
        }
        let genitive_stem_known = capitalized_nouns && german_genitive_stem_is_known(&key, context);
        if !is_known_person_key(&key, context) && !genitive_stem_known {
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
                    && is_grounded_alias_key(&key, context))
        }) {
            continue;
        }
        if exact_non_person && is_grounded_alias_key(&key, context) {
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
}

/// Emits the person mentions the script itself introduced.
///
/// A bare surname, given name, nickname or possessive of a name the script
/// already stated is that person: "Rodríguez", "Belén", "Money", "Floyd’s".
/// The entity is a verbatim slice of the source, and it exists only when the
/// script gave the name first, so no common word becomes a person.
pub(crate) fn context_person_mentions(
    entities: Vec<VisualEntity>,
    tokens: &[Token],
    context: &ScriptContext,
    language: &str,
) -> Vec<VisualEntity> {
    if context.person_names.is_empty() {
        return entities;
    }
    let mut out = entities;
    retain_non_stopword_persons(&mut out, context, language);
    synthesize_multi_token_alias_mentions(&mut out, tokens, context, language);
    synthesize_single_token_mentions(&mut out, tokens, context, language);
    out
}

/// True when the surface opens with an elided article ("l’ambiente",
/// "d’accordo"). Such a surface is a common phrase, not a name.
pub(crate) fn has_elided_article(text: &str) -> bool {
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

pub(crate) fn is_canonical_person_surface(entity: &VisualEntity, context: &ScriptContext) -> bool {
    entity.r#type == "PERSON"
        && !context
            .person_surnames
            .contains_key(&entity.text.to_lowercase())
        && !context
            .person_given_names
            .contains_key(&entity.text.to_lowercase())
}
