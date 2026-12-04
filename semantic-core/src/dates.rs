//! TemporalFacts: every source-grounded DATE occurrence, independent of the
//! visual top-N budget.
//!
//! The visual extractor keeps its certified top-N behaviour (`entity_count`
//! is an editorial budget for visual entities). A scene whose voiceover
//! mentions five dates must not lose facts before PipelineGen can group them
//! into a timeline, so this projection reuses the same source-evidence rule
//! and emits **all** date occurrences regardless of that budget:
//!
//! ```text
//! VisualNER
//!  ├── Entità visive classificate (budget attuale)      ← extract/analyze
//!  ├── TemporalFacts (tutte le date ammesse)            ← temporal_facts
//!  └── ...
//! ```
//!
//! Normalization is intentionally separate from the `DATE` classification of
//! the top-N extractor. Not every surface the extractor calls a date is a
//! validated calendar date; here each fact carries:
//!
//!  - `precision` — what the narration states: `day` (year+month+day),
//!    `month` (year+month), `year` (year only), or `unresolved` (presentable
//!    source form that could not be validated as a calendar date);
//!  - `normalized_date` — the ISO form **only** when the calendar position is
//!    fully determined; for a spoken year it is `YYYY`, never a fabricated
//!    day or month. A spoken year stays a single label;
//!  - `ambiguous` — true for order-ambiguous numeric forms such as
//!    `03/04/2020`, where the language convention picks the layout but the
//!    source itself does not.
//!
//! The killer rule is inherited from the extractor: NO EVIDENCE → NO FACT.
//! Every fact's `surface` equals the verbatim substring of the source text
//! at exactly `start_byte..end_byte`. Byte offsets are UTF-8.
//!
//! The recognizers are deliberately zero-dependency and deterministic: no
//! third-party date parser, no locale database, so two runs of the same
//! input produce byte-identical facts.

use serde::{Deserialize, Serialize};

/// Stated year+month+day.
pub const PRECISION_DAY: &str = "day";
/// Stated year+month.
pub const PRECISION_MONTH: &str = "month";
/// Stated year only.
pub const PRECISION_YEAR: &str = "year";
/// Presentable source form that could not be validated as a calendar date.
pub const PRECISION_UNRESOLVED: &str = "unresolved";

/// Stated calendar precision on the wire.
///
/// The four values are a closed set (BR-RES-06): an unknown value fails
/// deserialization instead of becoming an unhandled runtime branch in every
/// consumer. `serde(rename_all = "lowercase")` keeps the wire bytes identical
/// to the former `String` field.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum DatePrecision {
    Day,
    Month,
    Year,
    Unresolved,
}

impl DatePrecision {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Day => PRECISION_DAY,
            Self::Month => PRECISION_MONTH,
            Self::Year => PRECISION_YEAR,
            Self::Unresolved => PRECISION_UNRESOLVED,
        }
    }
}

impl std::fmt::Display for DatePrecision {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl PartialEq<&str> for DatePrecision {
    fn eq(&self, other: &&str) -> bool {
        self.as_str() == *other
    }
}

/// One grounded date fact. The wire shape follows the integration contract:
/// `surface`/`type`/`normalized_date`/`precision`/`start_byte`/`end_byte`/
/// `evidence`.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct TemporalFact {
    /// The exact source form (e.g. `"15 marzo 2008"`), preserving case.
    pub surface: String,
    /// Always `"DATE"`: presentation kinds (timeline, multi-image, chart)
    /// are decided by PipelineGen, not by this linguistic recognizer.
    #[serde(rename = "type")]
    pub kind: String,
    /// Normalized ISO form (`YYYY-MM-DD`, `YYYY-MM` or `YYYY`) when the
    /// stated calendar position is fully resolved. `None` for unresolved
    /// facts and for BCE dates (whose proleptic ISO sign convention is out
    /// of this contract's scope); the era is carried in [`TemporalFact::era`].
    #[serde(rename = "normalized_date")]
    pub normalized: Option<String>,
    /// Stated calendar precision (`day`, `month`, `year`, `unresolved`).
    pub precision: DatePrecision,
    /// Inclusive UTF-8 byte offset where the fact's evidence begins.
    pub start_byte: usize,
    /// Exclusive UTF-8 byte offset where the fact's evidence ends.
    pub end_byte: usize,
    /// Verbatim source excerpt at `[start_byte, end_byte)`.
    pub evidence: String,
    /// `"BCE"` when the narration states a before-Christ era (e.g.
    /// `476 a.C.`); absent otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub era: Option<String>,
    /// True when a numeric form is order-ambiguous in the source (e.g.
    /// `03/04/2020`); the normalized value follows the language convention.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ambiguous: bool,
    /// Additive relative payload (`tre anni dopo`, `ieri`). Absolute facts do
    /// not carry it, so existing manifests stay byte-identical.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relative: Option<RelativeDate>,
    /// True when the date was inferred from a relative expression rather than
    /// stated by the source. Chronology may order derived facts, but a
    /// consumer can still display stated dates only.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub derived: bool,
}

/// A relative temporal expression. `amount` is in `unit`; `direction` is
/// relative to the chosen anchor. The anchor is copied into the wire fact so a
/// reviewer can audit why the date was resolved (or why it stayed
/// unresolved).
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct RelativeDate {
    /// `offset`, `named` or `span`.
    pub kind: String,
    /// `before`, `after` or `same`.
    pub direction: String,
    pub amount: i64,
    /// `day`, `week`, `month`, `year`, `decade` or `century`.
    pub unit: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor: Option<RelativeAnchor>,
}

/// Where a relative expression was anchored. `Fact` points at the index of an
/// absolute fact in the same scene's `temporal_facts`; `Reference` means the
/// request's optional `reference_date`; `Unresolved` means no compatible
/// anchor was available and no date was guessed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RelativeAnchor {
    Fact { fact_index: usize },
    Reference,
    Unresolved,
}

/// Collects every date fact for `source_text` in textual order, sorted by
/// offset, without duplicate or nested spans. Never fails: an unparseable
/// fragment simply yields no fact, while parseable but calendar-impossible
/// forms are still reported as `unresolved` (the surface survives; no ISO
/// value is invented).
pub fn temporal_facts(source_text: &str, language: &str) -> Vec<TemporalFact> {
    temporal_facts_with_words(source_text, language, &[])
}

/// One number written in words, located by the locale's ICU spellout rules.
/// The date parser receives these spans instead of a per-language word table,
/// so every locale with CLDR RBNF rules can spell days and years.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpelledNumber {
    pub start: usize,
    pub end: usize,
    pub value: i64,
}

/// Same as [`temporal_facts`] with the caller's spelled-number spans.
pub fn temporal_facts_with_words(
    source_text: &str,
    language: &str,
    words: &[SpelledNumber],
) -> Vec<TemporalFact> {
    temporal_facts_with_words_and_reference(source_text, language, words, None)
}

/// Same as [`temporal_facts_with_words`], with the optional ISO reference date
/// used only by deictic relatives (`ieri`, `3 years ago`). Absent or invalid
/// references leave those facts unresolved; they never invent today's date.
pub fn temporal_facts_with_words_and_reference(
    source_text: &str,
    language: &str,
    words: &[SpelledNumber],
    reference_date: Option<&str>,
) -> Vec<TemporalFact> {
    let language = language.trim().to_lowercase();
    let mut raw: Vec<RawFact> = numeric::collect_numeric_facts(source_text, &language);
    raw.extend(month_word::collect_month_word_facts(
        source_text,
        &language,
        words,
    ));
    raw.extend(words::collect_spelled_year_facts(source_text, words));
    raw.extend(era::collect_era_years(source_text));
    let mut facts = resolve::resolve(source_text, raw);
    relative::extend(source_text, &language, words, reference_date, &mut facts);
    facts
}

//–––––––––––––––––––––––––––– RawFact model –––––––––––––––––––––––––––––––

/// Pre-validation data for one date-span candidate. `year` is the stated
/// positive year; the era is carried separately.
#[derive(Debug, Clone, PartialEq)]
struct RawFact {
    start: usize,
    end: usize,
    year: i32,
    era: Era,
    month: Option<u8>,
    day: Option<u8>,
    ambiguous: bool,
    /// Set by a recognizer whose form the calendar rejects; the fact is
    /// still emitted (with the source surface) but as `unresolved`.
    unresolved: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Era {
    Ce,
    Bce,
}

use Era::Ce;

impl RawFact {
    fn bare(start: usize, end: usize, year: i32, era: Era) -> Self {
        RawFact {
            start,
            end,
            year,
            era,
            month: None,
            day: None,
            ambiguous: false,
            unresolved: false,
        }
    }

    fn dated(
        start: usize,
        end: usize,
        year: i32,
        era: Option<Era>,
        month: u8,
        day: Option<u8>,
        ambiguous: bool,
    ) -> Self {
        RawFact {
            start,
            end,
            year,
            era: era.unwrap_or(Ce),
            month: Some(month),
            day,
            ambiguous,
            unresolved: false,
        }
    }
}

/// Gregorian leap-year rule shared by every date consumer. Keeping it here
/// (instead of one copy per parser) is what makes the gate and the engine
/// agree on February 29 across century boundaries.
pub fn is_leap_year(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

/// Days in `month` for `year`, or 0 when `month` is outside 1..=12.
pub fn days_in_month(month: u8, year: i32) -> u8 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap_year(year) => 29,
        2 => 28,
        _ => 0,
    }
}

mod era;
mod month_word;
mod numeric;
mod relative;
mod resolve;
mod scan;
mod words;

#[cfg(test)]
mod tests;
