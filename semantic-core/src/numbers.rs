//! Canonical numeric-value parsing shared by every semantic extractor.
//!
//! Before this module, three code paths read numbers independently:
//! `visualner::analysis` (`numeric_facts`, `chart_points`) and
//! `pipelinegen_muscles::phrase_impact` (`extract_chart_values`). This module
//! is the single source of truth for turning a numeric *surface* into a typed
//! value. Every collector keeps its own span detection (which is
//! tokenizer-specific), but the parse and the typed projection live here so a
//! chart can never plot a value one parser accepted and another refused.

use serde::{Deserialize, Serialize};

/// The closed set of numeric kinds on the wire. Before BR-RES-06 this was a
/// `String` documented as "One of `NUMBER`, `PERCENT`, `MONEY`", so a new kind
/// compiled fine and produced an unhandled runtime branch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
pub enum NumericKind {
    #[serde(rename = "NUMBER")]
    Number,
    #[serde(rename = "PERCENT")]
    Percent,
    #[serde(rename = "MONEY")]
    Money,
    #[serde(rename = "FRACTION")]
    Fraction,
}

impl NumericKind {
    /// Parse the wire spelling. An unknown value is an explicit error, never a
    /// silent default.
    pub fn from_wire(value: &str) -> Result<Self, String> {
        match value {
            "NUMBER" => Ok(Self::Number),
            "PERCENT" => Ok(Self::Percent),
            "MONEY" => Ok(Self::Money),
            "FRACTION" => Ok(Self::Fraction),
            other => Err(format!("unknown numeric kind `{other}`")),
        }
    }

    pub fn as_wire(self) -> &'static str {
        match self {
            Self::Number => "NUMBER",
            Self::Percent => "PERCENT",
            Self::Money => "MONEY",
            Self::Fraction => "FRACTION",
        }
    }
}

/// How a number was written. `None` keeps the historical digit-only facts
/// byte-identical (the field is omitted).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum NumericForm {
    Digits,
    Words,
    Mixed,
}

impl NumericForm {
    pub fn as_wire(self) -> &'static str {
        match self {
            Self::Digits => "digits",
            Self::Words => "words",
            Self::Mixed => "mixed",
        }
    }
}

/// One grounded numeric-value fact. `value` is parsed only when the surface
/// is unambiguous for the scene language (`25%`, `$1,200`, `12,5% euro`); a
/// scaled quantity such as `2 million` carries no raw value instead of a
/// guessed one. VisualNER also emits spelled quantities ("sedici anni",
/// "cinque consulenze") with the value resolved by the locale's ICU RBNF
/// rules; the surface stays the exact source slice. The killer rule is
/// inherited: surface == evidence == source slice at `[start_byte, end_byte)`.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct NumericFact {
    /// Exact source form (e.g. "25%").
    pub surface: String,
    #[serde(rename = "type")]
    pub kind: NumericKind,
    /// Parsed numeric value when unambiguous; `None` otherwise.
    pub value: Option<f64>,
    pub start_byte: usize,
    pub end_byte: usize,
    pub evidence: String,
    /// Omitted for the existing digit-only facts so their serialization is
    /// unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub form: Option<NumericForm>,
}

/// Parses a numeric surface such as `25%`, `$1,200`, `1.200 euro`, `12,5%`,
/// `3.5` or `25 percent`, using the separator convention in
/// `language_profiles.json`: `thousands_separator` and `decimal_separator` of
/// the language, falling back to the `default` entry. Returns `None` for
/// scale words (`million`) and for any grouping that does not match the
/// convention, so a chart never plots a guessed value.
pub fn parse_unambiguous_value(text: &str, language: &str) -> Option<f64> {
    let mut rest = text.trim().to_lowercase();
    let mut negative = false;
    for prefix in [
        "meno ",
        "minus ",
        "negative ",
        "negatif ",
        "negativo ",
        "negativa ",
        "menos ",
        "moins ",
        "-",
    ] {
        if let Some(stripped) = rest.strip_prefix(prefix) {
            negative = true;
            rest = stripped.trim_start().to_string();
            break;
        }
    }
    let mut suffixes: Vec<&str> = crate::lexicon::lexicon()
        .scale_words
        .percentage_words
        .iter()
        .map(String::as_str)
        .chain(["dollars", "euros", "euro", "pounds", "yen"])
        .collect();
    suffixes.sort_by_key(|suffix| std::cmp::Reverse(suffix.len()));
    for suffix in suffixes {
        if let Some(stripped) = rest.strip_suffix(suffix) {
            rest = stripped.trim_end().to_string();
            break;
        }
    }
    let rest =
        rest.trim_matches(|c: char| matches!(c, '%' | '$' | '£' | '€' | '¥') || c.is_whitespace());
    if rest.is_empty()
        || !rest
            .chars()
            .all(|c| c.is_ascii_digit() || c == '.' || c == ',')
    {
        return None;
    }
    let profiles = &crate::lexicon::lexicon().language_profiles;
    let thousands = profiles.thousands_separator(language);
    let decimal = profiles.decimal_separator(language);
    let (int_part, frac_part) = match rest.matches(decimal).count() {
        0 => (rest, None),
        1 => {
            let (int_part, frac) = rest.split_once(decimal)?;
            (int_part, Some(frac))
        }
        _ => return None,
    };
    if matches!(frac_part, Some(frac) if frac.is_empty() || frac.contains(thousands)) {
        return None;
    }
    // A lone decimal-comma followed by exactly three digits ("1,200" in an
    // Italian sentence) reads as 1.2 by convention, but is the usual way an
    // English thousands group is written, so it is refused rather than guessed.
    if decimal == ',' && !rest.contains(thousands) && frac_part.is_some_and(|frac| frac.len() == 3)
    {
        return None;
    }
    let int_digits = if int_part.contains(thousands) {
        let groups: Vec<&str> = int_part.split(thousands).collect();
        let (first, rest_groups) = groups.split_first()?;
        let valid =
            (1..=3).contains(&first.len()) && rest_groups.iter().all(|group| group.len() == 3);
        if !valid {
            return None;
        }
        groups.concat()
    } else {
        int_part.to_string()
    };
    if int_digits.is_empty() {
        return None;
    }
    let number = match frac_part {
        Some(frac) => format!("{int_digits}.{frac}"),
        None => int_digits,
    };
    let value = number.parse::<f64>().ok()?;
    Some(if negative { -value } else { value })
}

/// Parses a chartable scaled quantity such as `20 milioni` or `1.2 billion`.
/// The scale is applied only when a recognized scale token is present; this
/// leaves [`parse_unambiguous_value`] conservative for general numeric facts.
pub fn parse_scaled_value(text: &str, language: &str) -> Option<f64> {
    if let Some(value) = parse_unambiguous_value(text, language) {
        return Some(value);
    }
    let lower = text.to_lowercase();
    let factor = lower
        .split(|ch: char| !ch.is_alphanumeric())
        .find_map(scale_factor)?;
    let number_end = lower
        .char_indices()
        .take_while(|(_, ch)| ch.is_ascii_digit() || matches!(ch, '.' | ','))
        .last()
        .map(|(index, ch)| index + ch.len_utf8())?;
    let number = parse_unambiguous_value(&lower[..number_end], language)?;
    Some(number * factor)
}

/// Multiplier for a recognized scale word (`milioni`, `millions`, `miliardi`,
/// `mille`). Exposed so every numeric collector applies the same table instead
/// of re-declaring language knowledge. Returns `None` for ordinary words.
pub fn scale_word_factor(word: &str) -> Option<f64> {
    scale_factor(&word.to_lowercase())
}

fn scale_factor(word: &str) -> Option<f64> {
    let factor = if matches!(
        word,
        "thousand"
            | "mille"
            | "mil"
            | "tausend"
            | "duizend"
            | "mila"
            | "ribu"
            | "tysiac"
            | "tysiące"
    ) {
        1_000.0
    } else if matches!(word, "juta")
        || word.starts_with("million")
        || word.starts_with("milion")
        || word.starts_with("milhão")
        || word.starts_with("milhao")
        || word.starts_with("milhoes")
        || word.starts_with("milhões")
        || word.starts_with("millón")
        || word.starts_with("millon")
        || word.starts_with("miljoen")
        || word.starts_with("milyon")
        || word.starts_with("миллион")
    {
        1_000_000.0
    } else if word.starts_with("billion")
        || word.starts_with("milliard")
        || word.starts_with("miliard")
        || word.starts_with("миллиард")
        || word == "miliar"
        || word == "milyar"
    {
        1_000_000_000.0
    } else if word.starts_with("trillion") || word.starts_with("triliun") {
        1_000_000_000_000.0
    } else {
        return None;
    };
    Some(factor)
}

/// Two numeric facts are *comparable* (safe to place in one chart) only when
/// both carry an unambiguous value and the same kind (PERCENT with PERCENT,
/// MONEY with MONEY). A date is never comparable to a percentage, and a
/// scaled quantity without a parse is never comparable at all. This is the
/// gate a chart resolver must pass before proposing `bar_comparison`.
pub fn values_are_comparable(a: &NumericFact, b: &NumericFact) -> bool {
    a.kind == b.kind && a.value.is_some() && b.value.is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn separators_come_from_the_language_profile() {
        // Grouping and decimals per language, read from data.
        assert_eq!(parse_unambiguous_value("1,200.50", "en"), Some(1200.5));
        assert_eq!(parse_unambiguous_value("1.200,50", "it"), Some(1200.5));
        assert_eq!(parse_unambiguous_value("1.200,50", "de"), Some(1200.5));
        assert_eq!(parse_unambiguous_value("25%", "it"), Some(25.0));
        // A language without its own entry falls back to the default entry.
        assert_eq!(parse_unambiguous_value("1.200,50", "xx"), Some(1200.5));
        // The refused ambiguous form stays refused: "1,200" in Italian would
        // be 1.2 by convention and 1,200 by English grouping, so it is None.
        assert_eq!(parse_unambiguous_value("1,200", "it"), None);
    }

    #[test]
    fn chart_scale_words_are_normalized_without_changing_raw_fact_parsing() {
        assert_eq!(parse_unambiguous_value("20 milioni", "it"), None);
        assert_eq!(parse_scaled_value("20 milioni", "it"), Some(20_000_000.0));
        assert_eq!(
            parse_scaled_value("1.2 billion", "en"),
            Some(1_200_000_000.0)
        );
    }

    #[test]
    fn signed_values_parse_without_weakening_unsigned_rules() {
        assert_eq!(parse_unambiguous_value("meno 20", "it"), Some(-20.0));
        assert_eq!(parse_unambiguous_value("-20", "it"), Some(-20.0));
        assert_eq!(parse_unambiguous_value("minus 1,200", "en"), Some(-1200.0));
        assert_eq!(parse_unambiguous_value("20", "it"), Some(20.0));
    }

    /// BR-RES-06: an implicit enum became a real one, so an unknown wire value
    /// now fails at the boundary instead of reaching a `match` with no arm.
    #[test]
    fn unknown_numeric_kind_is_an_explicit_error() {
        let error = NumericKind::from_wire("BOGUS").expect_err("BOGUS must not parse");
        assert!(error.contains("BOGUS"), "{error}");
        let wire = serde_json::json!({
            "surface": "1", "type": "BOGUS", "value": 1,
            "start_byte": 0, "end_byte": 1, "evidence": "1"
        });
        assert!(
            serde_json::from_value::<NumericFact>(wire).is_err(),
            "deserialization must reject an unknown kind"
        );
    }

    /// The typed fields keep the wire byte-identical: same spellings, same
    /// omission of `form` when it is absent.
    #[test]
    fn numeric_fact_wire_shape_is_unchanged() {
        let fact = NumericFact {
            surface: "25%".to_string(),
            kind: NumericKind::Percent,
            value: Some(25.0),
            start_byte: 0,
            end_byte: 3,
            evidence: "25%".to_string(),
            form: Some(NumericForm::Digits),
        };
        let value = serde_json::to_value(&fact).expect("serializes");
        assert_eq!(value["type"], "PERCENT");
        assert_eq!(value["form"], "digits");
        let back: NumericFact = serde_json::from_value(value).expect("round trips");
        assert_eq!(back.kind, NumericKind::Percent);
        assert_eq!(back.form, Some(NumericForm::Digits));

        let mut digit_only = fact;
        digit_only.form = None;
        let value = serde_json::to_value(&digit_only).expect("serializes");
        assert!(
            value.get("form").is_none(),
            "an absent form must stay omitted: {value}"
        );
    }

    #[test]
    fn scale_word_factor_is_shared_and_language_neutral() {
        assert_eq!(scale_word_factor("milioni"), Some(1_000_000.0));
        assert_eq!(scale_word_factor("millón"), Some(1_000_000.0));
        assert_eq!(scale_word_factor("Millionen"), Some(1_000_000.0));
        assert_eq!(scale_word_factor("miliardi"), Some(1_000_000_000.0));
        assert_eq!(scale_word_factor("mille"), Some(1_000.0));
        assert_eq!(scale_word_factor("persone"), None);
    }
}
