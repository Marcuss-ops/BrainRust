//! Numeric date shapes: ISO (`YYYY-MM-DD`, `YYYY/MM/DD`), the bare
//! four-digit year and order-ambiguous `DD/MM/YYYY` forms.

use super::era::era_after;
use super::scan::{
    digits_at, language_is_day_first, month_names, next_after_separator_valid, separated_digits,
};
use super::Era::Ce;
use super::RawFact;

pub(super) fn collect_numeric_facts(source: &str, language: &str) -> Vec<RawFact> {
    let bytes = source.as_bytes();
    let mut out = Vec::new();
    let mut cursor = 0;
    while cursor < bytes.len() {
        let index = match bytes[cursor..]
            .iter()
            .position(u8::is_ascii_digit)
            .map(|position| cursor + position)
        {
            Some(index) => index,
            None => break,
        };
        if let Some(end) = try_iso_or_yyyy(source, index, language, &mut out) {
            cursor = end;
            continue;
        }
        if let Some(end) = try_order_numeric(source, index, language, &mut out) {
            cursor = end;
            continue;
        }
        cursor = index + 1;
    }
    out
}

/// `YYYY-MM[-DD]`, `YYYY/MM[/DD]`, and (without a delimiter) the bare
/// four-digit year. Delimited forms with impossible months or days are still
/// reported, unresolved, so the source surface survives.
fn try_iso_or_yyyy(
    source: &str,
    index: usize,
    language: &str,
    out: &mut Vec<RawFact>,
) -> Option<usize> {
    let bytes = source.as_bytes();
    let year_len = digits_at(bytes, index).filter(|&count| count == 4)?;
    let year: i32 = source[index..index + year_len].parse().ok()?;
    let after_year = index + year_len;
    let delimiter = bytes.get(after_year).copied().filter(|&byte| {
        matches!(byte, b'-' | b'/') && next_after_separator_valid(bytes, after_year)
    });
    let Some(delimiter) = delimiter else {
        if (1000..=2099).contains(&year) {
            let explicit_era = era_after(source, after_year);
            if explicit_era.is_some()
                || has_temporal_year_context(source, index, after_year, language)
            {
                out.push(RawFact::bare(
                    index,
                    after_year,
                    year,
                    explicit_era.unwrap_or(Ce),
                ));
            }
            return Some(after_year);
        }
        return None;
    };
    let mut cursor = after_year + 1;
    let month_len = digits_at(bytes, cursor).filter(|&count| (1..=2).contains(&count))?;
    let month: u8 = source[cursor..cursor + month_len].parse().ok()?;
    cursor += month_len;
    let day = match bytes
        .get(cursor)
        .copied()
        .filter(|&byte| byte == delimiter && next_after_separator_valid(bytes, cursor))
    {
        Some(_) => {
            cursor += 1;
            let day_len = digits_at(bytes, cursor).filter(|&count| (1..=2).contains(&count))?;
            let day: u8 = source[cursor..cursor + day_len].parse().ok()?;
            cursor += day_len;
            Some(day)
        }
        None => None,
    };
    let era = era_after(source, cursor).unwrap_or(Ce);
    out.push(RawFact {
        start: index,
        end: cursor,
        year,
        era,
        month: Some(month),
        day,
        ambiguous: false,
        unresolved: false,
    });
    Some(cursor)
}

/// A four-digit year is explicit without a preceding preposition when a
/// month name follows it ("1998 marzo"), a CJK year unit follows it
/// ("2023年"), Turkish attaches a case suffix ("2020'de"), or the year
/// closes its sentence ("... protestierte 2023."). Model years and product
/// identifiers keep an open tail ("a 2016 Dodge Charger").
fn explicit_year_context(following: &str, after: &str) -> bool {
    if month_names()
        .iter()
        .any(|(month, _)| month.eq_ignore_ascii_case(following))
    {
        return true;
    }
    let trimmed = after.trim_start();
    if ["年", "年度", "年间"]
        .iter()
        .any(|suffix| trimmed.starts_with(suffix))
    {
        return true;
    }
    matches!(following, "'de" | "'da" | "'te" | "'ta" | "yılında" | "yıl")
        || after.starts_with('\n')
        || trimmed.is_empty()
        || matches!(trimmed.chars().next(), Some('.' | '!' | '?'))
}

/// A four-digit number is a year only when nearby language marks it as time.
/// This avoids turning model years ("a 2016 Dodge") and product numbers
/// ("bottles of 1942") into dates while retaining common narrated forms such
/// as "in 1998", "nel 1998", "born 1998", and "1998 was the turning point".
fn has_temporal_year_context(source: &str, start: usize, end: usize, _language: &str) -> bool {
    let Some(before) = source.get(..start) else {
        return false;
    };
    let Some(after) = source.get(end..) else {
        return false;
    };
    let before_words: Vec<String> = before
        .split(|character: char| !character.is_alphanumeric() && character != '\'')
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect();
    let after_words: Vec<String> = after
        .split(|character: char| !character.is_alphanumeric() && character != '\'')
        .filter(|word| !word.is_empty())
        .take(2)
        .map(str::to_lowercase)
        .collect();
    let previous = before_words.last().map(String::as_str).unwrap_or_default();
    let following = after_words.first().map(String::as_str).unwrap_or_default();

    // A year before a month, a CJK year unit, a Turkish case suffix or a
    // sentence-final year is explicit without a preceding preposition.
    if explicit_year_context(following, after) {
        return true;
    }

    let common_before = [
        "in",
        "on",
        "during",
        "since",
        "from",
        "by",
        "until",
        "through",
        "between",
        "after",
        "before",
        "born",
        "year",
        "aged",
        "age",
        "nel",
        "al",
        "allo",
        "alla",
        "all",
        "ai",
        "alle",
        "del",
        "dello",
        "della",
        "dell",
        "nello",
        "nella",
        "nell",
        "dal",
        "dallo",
        "dalla",
        "dall",
        "durante",
        "anno",
        "anni",
        "en",
        "desde",
        "depuis",
        "durant",
        "im",
        "am",
        "jahr",
        "jahre",
        "jahres",
        "seit",
        "von",
        "em",
        "no",
        "na",
        "nos",
        "nas",
        "ano",
        "pada",
        "sejak",
        "tahun",
        "w",
        "we",
        "od",
        "roku",
        "podczas",
        "в",
        "во",
        "с",
        "после",
        "году",
        "год",
        "bij",
        "vanaf",
        "sinds",
        "geboren",
    ];
    if common_before.contains(&previous) {
        return true;
    }

    // Relative clauses can introduce their own explicit year anchor, e.g.
    // "three years after the 2010 arrest" / "tre anni dopo il 2010".
    if matches!(previous, "the" | "a" | "an" | "il" | "lo" | "la" | "l'")
        && before_words.iter().rev().skip(1).take(3).any(|word| {
            matches!(
                word.as_str(),
                "after" | "before" | "dopo" | "prima" | "tras" | "avant"
            )
        })
    {
        return true;
    }

    let temporal_verbs = [
        "was",
        "is",
        "saw",
        "marked",
        "began",
        "started",
        "ended",
        "launched",
        "released",
        "occurred",
        "happened",
        "born",
        "died",
        "won",
        "avvenne",
        "finì",
        "iniziò",
        "cominciò",
        "nacque",
        "terminò",
        "vide",
        "segnò",
        "lanzado",
        "nasceu",
        "ocorreu",
        "rozpoczął",
        "начался",
    ];
    temporal_verbs.contains(&following)
}

/// `DD/MM/YYYY`, `MM/DD/YYYY`, `DD-MM-YYYY`. The order is resolved by
/// impossible months first ("13/04/2020" is unambiguously day-first), by
/// language convention otherwise ("03/04/2020" is flagged ambiguous).
/// Two-digit years are rejected: two number-words do not name a decade.
fn try_order_numeric(
    source: &str,
    index: usize,
    language: &str,
    out: &mut Vec<RawFact>,
) -> Option<usize> {
    let bytes = source.as_bytes();
    let a_len = digits_at(bytes, index).filter(|&count| (1..=2).contains(&count))?;
    let a: u8 = source[index..index + a_len].parse().ok()?;
    let mut cursor = index + a_len;
    if !separated_digits(bytes, cursor) {
        return None;
    }
    cursor += 1;
    let b_len = digits_at(bytes, cursor).filter(|&count| (1..=2).contains(&count))?;
    let b: u8 = source[cursor..cursor + b_len].parse().ok()?;
    cursor += b_len;
    if !separated_digits(bytes, cursor) {
        return None;
    }
    cursor += 1;
    let year_len = digits_at(bytes, cursor).filter(|&count| count == 4)?;
    let year: i32 = source[cursor..cursor + year_len].parse().ok()?;
    let end = cursor + year_len;
    let era = era_after(source, end).unwrap_or(Ce);
    let (month, day, ambiguous) = match (a > 12, b > 12) {
        (true, true) => {
            // Both parts would be impossible months; report the textual
            // order, unresolved.
            out.push(RawFact {
                start: index,
                end,
                year,
                era,
                month: Some(a),
                day: Some(b),
                ambiguous: false,
                unresolved: true,
            });
            return Some(end);
        }
        (true, false) => (b, a, false),
        (false, true) => (a, b, false),
        (false, false) => {
            // Both calendar-legal: the language convention decides, and the
            // fact is flagged ambiguous.
            if language_is_day_first(language) {
                (b, a, true)
            } else {
                (a, b, true)
            }
        }
    };
    out.push(RawFact::dated(
        index,
        end,
        year,
        Some(era),
        month,
        Some(day),
        ambiguous,
    ));
    Some(end)
}
