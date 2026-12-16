//! Delimited and cued work-title candidates.

use super::super::location::starts_uppercase;
use super::super::tokenizer::Token;
use super::super::values::Candidate;

/// Delimited editorial titles are strong WORK evidence. Extract the text
/// inside italics/guillemets before ordinary noun phrases can split title
/// words into people, places, or visual concepts.
pub(crate) fn work_title_candidates(
    tokens: &[Token],
    source: &str,
    language: &str,
) -> Vec<Candidate> {
    let heads = semantic_core::lexicon::lexicon()
        .language_profiles
        .work_head_terms(language);
    let release_verbs = semantic_core::lexicon::lexicon()
        .language_profiles
        .work_release_verbs(language);
    if heads.is_empty() && release_verbs.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for index in 0..tokens.len() {
        let head = &tokens[index];
        let head_lemma = head.lemma.as_deref().unwrap_or(&head.text);
        let is_work_head = heads.iter().any(|cue| {
            cue.eq_ignore_ascii_case(head_lemma) || cue.eq_ignore_ascii_case(&head.text)
        });
        if is_work_head {
            if let Some(candidate) = title_after_work_head(tokens, source, index, language) {
                out.push(candidate);
            }
        }

        // A trailing work head can itself close a title, as in "The Eras
        // Tour". Require at least two contiguous title-case tokens before it
        // so an ordinary lowercase phrase like "the world tour" is not
        // invented as a named work.
        if is_work_head && starts_uppercase(&head.text) && index >= 2 {
            let mut start = index;
            let mut title_words = 0;
            while start > 0 && title_words < 5 {
                let previous = &tokens[start - 1];
                if previous.sentence_id != head.sentence_id
                    || !starts_uppercase(&previous.text)
                    || source[previous.end..tokens[start].start]
                        .chars()
                        .any(|ch| matches!(ch, '.' | '!' | '?' | ';' | ':' | '\n'))
                {
                    break;
                }
                start -= 1;
                title_words += 1;
            }
            if title_words >= 2 {
                if let Some(text) = source.get(tokens[start].start..head.end) {
                    out.push(Candidate {
                        text: text.to_string(),
                        start: tokens[start].start,
                        end: head.end,
                        entity_type: Some("WORK".to_string()),
                    });
                }
            }
        }
    }
    out.extend(released_object_titles(tokens, source, language));
    out.extend(italian_cue_titles(tokens, source, language));
    out
}

/// Italian release-style titles such as "Inchiesta su Gesù": the cue head
/// plus "su" and the following title-case run form one WORK span, so a model
/// LOCATION on the inner name is suppressed by the nested-in-work filter.
fn italian_cue_titles(tokens: &[Token], source: &str, language: &str) -> Vec<Candidate> {
    const CUE_HEADS: &[&str] = &["inchiesta", "libro", "saggio", "viaggio"];
    if !semantic_core::text::base_language(language).eq_ignore_ascii_case("it") {
        return Vec::new();
    }
    let mut out = Vec::new();
    for index in 0..tokens.len().saturating_sub(2) {
        let head = &tokens[index];
        if !starts_uppercase(&head.text)
            || !CUE_HEADS
                .iter()
                .any(|cue| head.text.eq_ignore_ascii_case(cue))
            || !tokens[index + 1].text.eq_ignore_ascii_case("su")
        {
            continue;
        }
        let Some(last) = title_run_end(tokens, source, index + 2, language) else {
            continue;
        };
        let Some(text) = source.get(head.start..tokens[last].end) else {
            continue;
        };
        out.push(Candidate {
            text: text.to_string(),
            start: head.start,
            end: tokens[last].end,
            entity_type: Some("WORK".to_string()),
        });
    }
    out
}

fn title_run_end(tokens: &[Token], source: &str, start: usize, language: &str) -> Option<usize> {
    let mut last = None;
    let mut cursor = start;
    while cursor < tokens.len() {
        let token = &tokens[cursor];
        let gap = &source[tokens[cursor - 1].end..token.start];
        if gap
            .chars()
            .any(|ch| matches!(ch, '.' | '!' | '?' | ';' | ':' | '\n'))
            || (!starts_uppercase(&token.text) && !is_title_connector(&token.text, language))
        {
            break;
        }
        last = Some(cursor);
        cursor += 1;
    }
    last
}

/// Delimited styling is weaker evidence than a model typing on the same span
/// ("settimanale *L'Espresso*" stays ORG).
pub(crate) fn delimited_work_candidates_for_model(
    source: &str,
    model_active: bool,
    model_candidates: &[Candidate],
) -> Vec<Candidate> {
    delimited_work_candidates(source)
        .into_iter()
        .filter(|work| {
            !model_active
                || !model_candidates.iter().any(|model| {
                    model.start == work.start
                        && model.end == work.end
                        && model.entity_type.as_deref() != Some("WORK")
                })
        })
        .collect()
}

fn released_object_titles(tokens: &[Token], source: &str, language: &str) -> Vec<Candidate> {
    let release_verbs = semantic_core::lexicon::lexicon()
        .language_profiles
        .work_release_verbs(language);
    if release_verbs.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for verb in tokens.iter().filter(|token| {
        token.upos.as_deref() == Some("VERB")
            && token.lemma.as_deref().is_some_and(|lemma| {
                release_verbs
                    .iter()
                    .any(|known| known.eq_ignore_ascii_case(lemma))
            })
    }) {
        let Some(verb_id) = verb.id else {
            continue;
        };
        for (object_index, object) in tokens.iter().enumerate().filter(|(_, token)| {
            token.head == Some(verb_id)
                && matches!(token.dependency.as_deref(), Some("obj" | "dobj" | "iobj"))
                && token.sentence_id == verb.sentence_id
        }) {
            let Some(object_id) = object.id else {
                continue;
            };
            let indices: Vec<usize> = tokens
                .iter()
                .enumerate()
                .filter_map(|(index, token)| {
                    (index == object_index || descends_from(token, object_id, tokens))
                        .then_some(index)
                })
                .collect();
            let (Some(first_index), Some(last_index)) =
                (indices.first().copied(), indices.last().copied())
            else {
                continue;
            };
            // The released object itself must be a title, not a common noun
            // whose prepositional modifier happens to contain a capitalized
            // place ("ha pubblicato un comunicato congiunto dall'Italia").
            if !(object.upos.as_deref() == Some("PROPN") || starts_uppercase(&object.text)) {
                continue;
            }
            let span = &tokens[first_index..=last_index];
            if span
                .iter()
                .any(|token| token.sentence_id != object.sentence_id)
                || source[tokens[first_index].start..tokens[last_index].end]
                    .chars()
                    .any(|ch| matches!(ch, '.' | '!' | '?' | ';' | ':' | '\n'))
            {
                continue;
            }
            let work_heads = semantic_core::lexicon::lexicon()
                .language_profiles
                .work_head_terms(language);
            let has_media_head = span.iter().any(|token| {
                let lemma = token.lemma.as_deref().unwrap_or(&token.text);
                work_heads.iter().any(|head| {
                    head.eq_ignore_ascii_case(lemma) || head.eq_ignore_ascii_case(&token.text)
                })
            });
            // When UDPipe attaches a generic media noun as a modifier of the
            // title head ("the song Seven"), the object head is the title
            // surface. Do not absorb its article/media cue into the title.
            let (start, end) = if has_media_head
                && (starts_uppercase(&object.text) || object.upos.as_deref() == Some("PROPN"))
            {
                (object.start, object.end)
            } else {
                (tokens[first_index].start, tokens[last_index].end)
            };
            let Some(text) = source.get(start..end) else {
                continue;
            };
            out.push(Candidate {
                text: text.to_string(),
                start,
                end,
                entity_type: Some("WORK".to_string()),
            });
        }
    }
    out
}

fn descends_from(token: &Token, ancestor_id: i32, tokens: &[Token]) -> bool {
    let mut parent = token.head;
    for _ in 0..tokens.len() {
        let Some(parent_id) = parent else {
            return false;
        };
        if parent_id == ancestor_id {
            return true;
        }
        parent = tokens
            .iter()
            .find(|candidate| candidate.id == Some(parent_id))
            .and_then(|candidate| candidate.head);
    }
    false
}

fn title_after_work_head(
    tokens: &[Token],
    source: &str,
    head_index: usize,
    language: &str,
) -> Option<Candidate> {
    let title_start = head_index + 1;
    let first = tokens.get(title_start)?;
    if first.sentence_id != tokens[head_index].sentence_id
        || source[tokens[head_index].end..first.start]
            .chars()
            .any(|ch| matches!(ch, '.' | '!' | '?' | ';' | ':' | '\n'))
        || !(starts_uppercase(&first.text)
            || first.text.chars().all(|ch| ch.is_ascii_digit())
                && first.text.chars().any(|ch| ch.is_ascii_digit()))
    {
        return None;
    }
    let mut last = title_start;
    let mut title_words = 1usize;
    let mut cursor = title_start + 1;
    while cursor < tokens.len() && title_words < 8 {
        let previous = &tokens[cursor - 1];
        let token = &tokens[cursor];
        if token.sentence_id != first.sentence_id
            || source[previous.end..token.start]
                .chars()
                .any(|ch| matches!(ch, '.' | '!' | '?' | ';' | ':' | '\n'))
        {
            break;
        }
        // Title case and localized function-word connectors may continue the
        // work name. A lowercase verb or unrelated clause ends the span.
        let connector = is_title_connector(&token.text, language);
        if connector
            && !tokens.get(cursor + 1).is_some_and(|next| {
                next.sentence_id == first.sentence_id && starts_uppercase(&next.text)
            })
        {
            break;
        }
        if !starts_uppercase(&token.text) && !connector {
            break;
        }
        last = cursor;
        title_words += 1;
        cursor += 1;
    }
    let start = first.start;
    let end = tokens[last].end;
    let text = source.get(start..end)?;
    if text.trim().is_empty() {
        return None;
    }
    Some(Candidate {
        text: text.to_string(),
        start,
        end,
        entity_type: Some("WORK".to_string()),
    })
}

fn is_title_connector(token: &str, language: &str) -> bool {
    let base = semantic_core::text::base_language(language);
    let words: &[&str] = match base {
        "de" => &["der", "die", "das", "den", "dem", "des", "und", "von", "zu"],
        "es" => &["el", "la", "los", "las", "de", "del", "y", "en"],
        "fr" => &["le", "la", "les", "de", "du", "des", "et", "en"],
        "it" => &[
            "il", "lo", "la", "i", "gli", "le", "di", "del", "della", "e",
        ],
        "pt" => &["o", "a", "os", "as", "de", "do", "da", "e", "em"],
        _ => &["the", "of", "and", "a", "an", "in", "on", "to", "for"],
    };
    words.iter().any(|word| token.eq_ignore_ascii_case(word))
}

#[cfg(test)]
mod contextual_title_tests {
    use super::work_title_candidates;
    use crate::extractor::tokenizer::tokenize_untyped;

    #[test]
    fn language_work_heads_extract_titles_and_numeric_titles() {
        let english = "the album Fearless and album 1989 changed the sound";
        let tokens = tokenize_untyped(english, "en").unwrap();
        let works = work_title_candidates(&tokens, english, "en");
        assert!(works.iter().any(|work| work.text == "Fearless"));
        assert!(works.iter().any(|work| work.text == "1989"));
    }

    #[test]
    fn trailing_work_head_keeps_a_multiword_event_title_together() {
        let english = "The Eras Tour brought songs to the stage.";
        let tokens = tokenize_untyped(english, "en").unwrap();
        let works = work_title_candidates(&tokens, english, "en");
        assert!(works.iter().any(|work| work.text == "The Eras Tour"));
    }

    #[test]
    fn title_candidates_do_not_cross_sentence_boundaries() {
        let english = "The album. Fearless changed the sound.";
        let tokens = tokenize_untyped(english, "en").unwrap();
        let works = work_title_candidates(&tokens, english, "en");
        assert!(!works.iter().any(|work| work.text.contains("Fearless")));
    }

    #[test]
    fn release_verb_object_is_a_work_only_with_a_grounded_title_span() {
        let source = "Rihanna released Umbrella with Jay-Z.";
        let tokens = vec![
            parsed_token("Rihanna", "PROPN", "nsubj", 1, 2, 0, 7),
            parsed_token("released", "VERB", "root", 2, 0, 8, 16),
            parsed_token("Umbrella", "PROPN", "obj", 3, 2, 17, 25),
            parsed_token("with", "ADP", "case", 4, 5, 26, 30),
            parsed_token("Jay-Z", "PROPN", "obl", 5, 2, 31, 36),
        ];
        let works = work_title_candidates(&tokens, source, "en");
        assert!(works
            .iter()
            .any(|work| work.text == "Umbrella" && work.entity_type.as_deref() == Some("WORK")));
        assert!(!works.iter().any(|work| work.text.contains("Jay-Z")));

        let parsed = crate::extractor::tokenizer::tokenize(
            "Jungkook released the song Seven in 2023.",
            "en",
        )
        .unwrap();
        let parsed_works =
            work_title_candidates(&parsed, "Jungkook released the song Seven in 2023.", "en");
        assert!(parsed_works.iter().any(|work| work.text == "Seven"));
        assert!(!parsed_works.iter().any(|work| work.text.contains("2023")));
    }

    fn parsed_token(
        text: &str,
        upos: &str,
        dependency: &str,
        id: i32,
        head: i32,
        start: usize,
        end: usize,
    ) -> crate::extractor::tokenizer::Token {
        crate::extractor::tokenizer::Token {
            text: text.to_string(),
            start,
            end,
            upos: Some(upos.to_string()),
            lemma: Some(
                match text {
                    "released" => "release",
                    _ => text,
                }
                .to_string(),
            ),
            features: None,
            dependency: Some(dependency.to_string()),
            id: Some(id),
            head: Some(head),
            sentence_id: Some(1),
        }
    }
}

pub(crate) fn delimited_work_candidates(source: &str) -> Vec<Candidate> {
    let mut spans = Vec::new();
    for (open, close) in [('*', '*'), ('«', '»'), ('“', '”')] {
        let mut opening = None;
        for (offset, ch) in source.char_indices() {
            if ch == open {
                if opening.is_none() {
                    opening = Some(offset + ch.len_utf8());
                } else if open == close {
                    if let Some(start) = opening.take() {
                        spans.push((start, offset));
                    }
                }
            } else if ch == close && open != close {
                if let Some(start) = opening.take() {
                    spans.push((start, offset));
                }
            }
        }
    }
    spans
        .into_iter()
        .filter_map(|(start, end)| {
            let delimited = source.get(start..end)?;
            let leading_bytes = delimited.len() - delimited.trim_start().len();
            let raw = delimited.trim();
            let text_start = start + leading_bytes;
            let text_end = text_start + raw.len();
            if raw.is_empty() || !raw.chars().next().is_some_and(char::is_uppercase) {
                return None;
            }
            Some(Candidate {
                text: raw.to_string(),
                start: text_start,
                end: text_end,
                entity_type: Some("WORK".to_string()),
            })
        })
        .collect()
}

#[cfg(test)]
mod editorial_title_tests {
    use super::delimited_work_candidates;

    #[test]
    fn italic_and_guillemet_delimiters_protect_work_titles() {
        let source = "*Quel treno da Vienna* e «La torre di Babele».";
        let works = delimited_work_candidates(source);
        assert_eq!(works.len(), 2, "{works:?}");
        for title in ["Quel treno da Vienna", "La torre di Babele"] {
            let start = source.find(title).unwrap();
            assert!(works.iter().any(|work| {
                work.text == title
                    && work.entity_type.as_deref() == Some("WORK")
                    && work.start == start
                    && work.end == start + title.len()
            }));
        }
    }
}
