use super::*;

/// Resolve an ambiguous proper-noun complement as an organization when a
/// language lexicon supplies a work/affiliation verb and UDPipe links the
/// name to that verb as an object or oblique argument.
pub(crate) fn mark_contextual_organizations(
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
pub(crate) fn mark_organization_span(
    candidates: &mut Vec<Candidate>,
    start: usize,
    end: usize,
    text: &str,
) {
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

pub(crate) fn mark_subject_organizations(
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
pub(crate) fn structurally_specific_visual_concept(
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
