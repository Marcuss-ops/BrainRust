use super::names::candidate_from_tokens;
use super::tokenizer::Token;
use super::values::{classify_value_type, Candidate};

use semantic_core::lexicon::lexicon;

/// Mark a source-grounded proper-name candidate as a place when its local
/// syntax supplies geographic context. The extractor has no gazetteer, so it
/// does not guess from capitalization alone; cues such as "em Fortaleza" and
/// "no bairro Aldeota" provide the evidence for this classification. The cue
/// vocabularies live in the shared lexicon (`location_cues.json`).
pub(super) fn mark_contextual_locations(
    candidates: &mut Vec<Candidate>,
    tokens: &[Token],
    source_text: &str,
    language: &str,
) {
    let bytes = source_text.as_bytes();
    let mut contextual = Vec::new();
    // A capitalized initial is name evidence only in a cased script. In Han,
    // Japanese, Arabic or Thai there is no uppercase, so the cue alone must
    // be able to ground the following word ("在 北京"); stopwords and month
    // names still keep common words out.
    let cased = lexicon().language_profiles.is_cased(language);
    let name_evidence = |text: &str| {
        if cased {
            starts_uppercase(text)
        } else {
            !super::stopwords::is_stop_word(text, language) && !is_month_name(text)
        }
    };
    for index in 0..tokens.len() {
        if !name_evidence(&tokens[index].text)
            || is_attributive_modifier(tokens, index)
            || is_month_name(&tokens[index].text)
            || is_acronym(&tokens[index].text)
            || !(has_location_context(tokens, bytes, index)
                || has_postposed_location_context(tokens, index, language))
        {
            continue;
        }
        let mut end = index + 1;
        while end < tokens.len() && name_evidence(&tokens[end].text) {
            if bytes[tokens[end - 1].end..tokens[end].start]
                .iter()
                .any(|byte| is_phrase_breaking_byte(*byte))
            {
                break;
            }
            end += 1;
        }
        let mut place = street_place(tokens, source_text, bytes, index, end);
        if classify_value_type(&place.text, true, true, true, language) == "ORG"
            || is_generic_location_noun(&place.text)
            || !is_place_name(&tokens[index], &place.text, language, cased)
            || ambiguous_location_cue(tokens, index) && !lexicon().is_place(&place.text, language)
        {
            continue;
        }
        place.entity_type = Some("LOCATION".to_string());
        contextual.push(place);
    }

    for candidate in candidates.iter_mut() {
        if !matches!(candidate.entity_type.as_deref(), None | Some("PERSON"))
            || !name_evidence(&candidate.text)
            || is_acronym(&candidate.text)
            || classify_value_type(&candidate.text, true, true, true, language) == "ORG"
        {
            continue;
        }
        let Some(token_index) = tokens
            .iter()
            .position(|token| token.start == candidate.start)
        else {
            continue;
        };
        if is_attributive_modifier(tokens, token_index) {
            continue;
        }
        if !is_place_name(&tokens[token_index], &candidate.text, language, cased) {
            continue;
        }
        if ambiguous_location_cue(tokens, token_index)
            && !lexicon().is_place(&candidate.text, language)
        {
            continue;
        }
        if (has_location_context(tokens, bytes, token_index)
            || has_postposed_location_context(tokens, token_index, language))
            && !is_month_name(&candidate.text)
            && !is_generic_location_noun(&candidate.text)
        {
            candidate.entity_type = Some("LOCATION".to_string());
            if token_index > 0
                && lexicon()
                    .location_cues
                    .street_address_cues
                    .iter()
                    .any(|cue| cue.eq_ignore_ascii_case(&tokens[token_index - 1].text))
            {
                let end_token = tokens.partition_point(|token| token.end <= candidate.end);
                let address =
                    candidate_from_tokens(tokens, source_text, token_index - 1, end_token);
                candidate.text = address.text;
                candidate.start = address.start;
                candidate.end = address.end;
            }
        }
    }
    for place in contextual {
        if !candidates
            .iter()
            .any(|candidate| candidate.start == place.start && candidate.end == place.end)
        {
            candidates.push(place);
        }
    }
}

/// True when the token is a street-type cue ("via", "viale").
pub(super) fn is_street_address_cue(token: &Token) -> bool {
    lexicon()
        .location_cues
        .street_address_cues
        .iter()
        .any(|cue| cue.eq_ignore_ascii_case(&token.text))
}

/// A narrative wrapper around a single proper noun ("L'arrivo di Santiago") is
/// not a place; a street cue ("via Pascoli") belongs to the place surface.
pub(super) fn trim_narrative_wrapper(
    in_span: &[&Token],
    proper_count: usize,
    geographic_head: bool,
) -> bool {
    proper_count == 1
        && in_span.len() > 1
        && !geographic_head
        && !in_span.first().copied().is_some_and(is_street_address_cue)
        && in_span
            .iter()
            .any(|token| token.text.chars().next().is_some_and(char::is_lowercase))
}

/// Keep a street-type cue attached to the toponym ("via Pascoli") instead of
/// emitting the bare surname-shaped token.
fn street_place(
    tokens: &[Token],
    source: &str,
    bytes: &[u8],
    index: usize,
    end: usize,
) -> Candidate {
    let starts_with_cue = index > 0
        && !bytes[tokens[index - 1].end..tokens[index].start]
            .iter()
            .any(|byte| is_phrase_breaking_byte(*byte))
        && is_street_address_cue(&tokens[index - 1]);
    candidate_from_tokens(tokens, source, index - usize::from(starts_with_cue), end)
}

/// Appositions can introduce the geographic cue after the name: "Paris, the
/// capital of France". Require an indexed place name plus a language-specific
/// location head within the same sentence; capitalization alone is not enough.
fn has_postposed_location_context(tokens: &[Token], token_index: usize, language: &str) -> bool {
    let Some(place) = tokens.get(token_index) else {
        return false;
    };
    if !lexicon().is_place(&place.text, language) {
        return false;
    }
    let heads = lexicon().language_profiles.location_head_terms(language);
    tokens
        .iter()
        .skip(token_index + 1)
        .take(6)
        .take_while(|token| token.sentence_id == place.sentence_id)
        .any(|token| {
            heads.iter().any(|head| {
                token
                    .lemma
                    .as_deref()
                    .unwrap_or(&token.text)
                    .eq_ignore_ascii_case(head)
            })
        })
}

/// An adjective attached to a following noun is part of that noun phrase,
/// even when capitalization and a nearby preposition resemble a place cue
/// (for example, an ordinal adjective inside a historical period name).
fn is_attributive_modifier(tokens: &[Token], index: usize) -> bool {
    let token = &tokens[index];
    if !matches!(token.dependency.as_deref(), Some("amod" | "det")) {
        return false;
    }
    let Some(head) = token.head else {
        return false;
    };
    tokens.iter().any(|candidate| {
        candidate.id == Some(head)
            && candidate.start > token.start
            && matches!(candidate.upos.as_deref(), Some("NOUN" | "PROPN"))
    })
}

/// Some prepositions mark either a location or a human recipient. When one
/// precedes a capitalized span, require independent geographic evidence to
/// avoid typing names such as "a Elena Conti" as LOCATION.
fn ambiguous_location_cue(tokens: &[Token], token_index: usize) -> bool {
    let Some(previous) = token_index.checked_sub(1).map(|index| &tokens[index]) else {
        return false;
    };
    lexicon()
        .location_cues
        .ambiguous_context_prepositions
        .iter()
        .any(|cue| cue.eq_ignore_ascii_case(&previous.text))
}

/// A geographic cue takes a proper name ("presso la Procura di Pavia" names
/// Pavia, not the Procura). Three kinds of evidence decide:
///
/// * the POS tag — a NOUN is never a place;
/// * the lemma — in a multi-word surface a common noun promoted to PROPN by
///   its position keeps a lowercase lemma ("Udienza" -> "udienza"), while a
///   toponym keeps its capital ("Great Smoky" -> "Great Smoky"). A
///   single-token surface is not judged by its lemma: UDPipe lowercases the
///   lemma of many real place names ("Lazio"), so the tag and the
///   institutional vocabulary are the only evidence there;
/// * the shared legal pack — an institution or role cue head ("Corte",
///   "Procura", "Cassazione") names an office, not a point on a map.
///
/// Without a model every tag and lemma is `None` and only the institutional
/// vocabulary and the capitalization guard apply, so the model-free path keeps
/// its behavior.
pub(super) fn is_place_name(token: &Token, surface: &str, language: &str, cased: bool) -> bool {
    // A common noun after a geographic cue is not a toponym: "seit 1958 in
    // Betrieb" is not a place, and German capitalizes every noun so the cue
    // plus a capital is not name evidence there. A known place keeps its type
    // even when the tagger calls it a common noun (Turkish city names), and
    // without a model every tag is `None`, so this guard only fires on model
    // evidence.
    if token.upos.as_deref() == Some("NOUN") && !lexicon().is_place(surface, language) {
        return false;
    }
    // An exact, capitalized GeoNames match remains useful even when UDPipe
    // calls a name a common noun (for example Turkish city names). The shared
    // place lookup applies its own orthographic guard, while institution
    // heads are excluded below.
    if cased && surface.contains(char::is_whitespace) {
        if let Some(lemma) = token.lemma.as_deref() {
            if lemma.chars().next().is_some_and(char::is_lowercase) {
                return false;
            }
        }
    }
    !is_institution_name(surface, language)
}

/// True when the surface names a curated institution or role ("Corte di
/// Cassazione", "Suprema Corte", "Procura di Pavia", "GUP"). One owner:
/// the institution-cue classifier in `values`, so a new court is a data
/// entry and a surface cannot be an office for one caller and a person for
/// another.
fn is_institution_name(text: &str, language: &str) -> bool {
    super::values::institution_cue_kind(text, language).is_some()
}

/// Short all-caps surfaces are acronyms (DNA, GUP, ANSA), never place names
/// reached through a geographic cue such as "del" or "in".
///
/// The 2..=5 bound is this extractor's policy, not a shared definition:
/// `semantic_core::entity_linker` accepts any all-caps surface of two or more
/// letters. The scanning loop is the same shape in both places, but the policy
/// stays local, so the two call sites cannot silently drift into one rule.
/// Neither allocates: the classification reads characters as they come.
fn is_acronym(text: &str) -> bool {
    let mut letters = 0usize;
    for character in text.chars().filter(|character| character.is_alphabetic()) {
        letters += 1;
        if letters > 5 || !character.is_uppercase() {
            return false;
        }
    }
    letters >= 2
}

/// True when the token before `tokens[token_index]` is a geographic cue and
/// the two tokens are adjacent ("em Fortaleza"), or the cue chain is
/// genitive + container noun ("cidade de", "city of").
pub(super) fn has_location_context(tokens: &[Token], bytes: &[u8], token_index: usize) -> bool {
    let Some(previous) = token_index.checked_sub(1).map(|index| &tokens[index]) else {
        return false;
    };
    if bytes[previous.end..tokens[token_index].start]
        .iter()
        .any(|byte| is_phrase_breaking_byte(*byte))
    {
        return false;
    }
    let cues = &lexicon().location_cues;
    let previous = previous.text.to_lowercase();
    cues.context_prepositions.iter().any(|cue| cue == &previous)
        || (cues
            .genitive_prepositions
            .iter()
            .any(|cue| cue == &previous)
            && token_index >= 2
            && cues
                .container_nouns
                .iter()
                .any(|cue| cue == &tokens[token_index - 2].text.to_lowercase()))
}

pub(super) fn is_month_name(text: &str) -> bool {
    let lower = text.to_lowercase();
    lexicon()
        .month_typing_names
        .iter()
        .any(|month| month == &lower)
}

pub(super) fn is_generic_location_noun(text: &str) -> bool {
    let lower = text.to_lowercase();
    lexicon()
        .location_cues
        .generic_location_nouns
        .iter()
        .any(|noun| noun == &lower)
}

pub(super) fn starts_uppercase(text: &str) -> bool {
    text.chars().next().map(char::is_uppercase).unwrap_or(false)
}

pub(super) fn is_uppercase_initial(text: &str) -> bool {
    text.len() == 1 && text.as_bytes()[0].is_ascii_uppercase()
}

pub(super) fn has_dotted_initial_prefix(tokens: &[Token], bytes: &[u8], name_index: usize) -> bool {
    if name_index == 0 {
        return false;
    }
    let mut cursor = name_index;
    let mut initials = 0;
    while cursor > 0 {
        let previous = cursor - 1;
        if !is_uppercase_initial(&tokens[previous].text)
            || !gap_has_period(&bytes[tokens[previous].end..tokens[cursor].start])
        {
            break;
        }
        initials += 1;
        cursor = previous;
    }
    initials > 0
}

pub(super) fn gap_has_period(gap: &[u8]) -> bool {
    gap.first() == Some(&b'.') && gap[1..].iter().all(u8::is_ascii_whitespace)
}

/// is_phrase_breaking_byte reports whether a byte in the gap between two
/// tokens should break a noun phrase. Horizontal whitespace (space, tab)
/// does NOT break; a newline DOES, because an all-caps heading followed by a
/// blank line and a capitalized sentence ("IL NOME CHE TORNA\n\nIn una
/// storia") is not one name. Any other non-word byte (comma, period,
/// semicolon, colon, dash outside a word, parens) also breaks. This keeps
/// "feta cheese" together while splitting "tomatoes, feta".
pub(super) fn is_phrase_breaking_byte(b: u8) -> bool {
    b == b'\n' || b == b'\r' || !b.is_ascii_whitespace()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn token(text: &str, upos: Option<&str>) -> Token {
        Token {
            text: text.to_string(),
            start: 0,
            end: text.len(),
            upos: upos.map(str::to_string),
            lemma: None,
            features: None,
            dependency: None,
            id: None,
            head: None,
            sentence_id: None,
        }
    }

    #[test]
    fn acronym_classification_keeps_the_extractor_policy() {
        assert!(!is_acronym("A"));
        assert!(is_acronym("GUP"));
        assert!(is_acronym("DNA"));
        assert!(!is_acronym("Ansa"));
        // Six letters exceed this extractor's 2..=5 policy: the surface is not
        // excluded as an acronym here. The shared linker applies a wider rule,
        // which is why the two are documented as distinct policies.
        assert!(!is_acronym("UNESCO"));
        assert!(!is_acronym("1234"));
    }

    #[test]
    fn a_tagged_common_noun_after_a_cue_is_not_a_place() {
        // German capitalizes every noun, so the cue plus a capital is not name
        // evidence: "seit 1958 in Betrieb" must not become a LOCATION, while
        // the city in "in Leipzig" stays one. A known place survives a NOUN
        // tag because the tagger mislabels some toponyms.
        assert!(!is_place_name(
            &token("Betrieb", Some("NOUN")),
            "Betrieb",
            "de",
            true
        ));
        assert!(is_place_name(
            &token("Leipzig", Some("PROPN")),
            "Leipzig",
            "de",
            true
        ));
        assert!(is_place_name(
            &token("Bremen", Some("NOUN")),
            "Bremen",
            "de",
            true
        ));
    }

    #[test]
    fn postposed_capital_cue_corrects_a_city_person_label() {
        let source = "Paris, the capital of France, has landmarks.";
        let tokens = super::super::tokenizer::tokenize(source, "en").unwrap();
        let start = source.find("Paris").unwrap();
        let mut candidates = vec![Candidate {
            text: "Paris".to_string(),
            start,
            end: start + "Paris".len(),
            entity_type: Some("PERSON".to_string()),
        }];

        mark_contextual_locations(&mut candidates, &tokens, source, "en");

        assert_eq!(candidates[0].entity_type.as_deref(), Some("LOCATION"));
    }
}
