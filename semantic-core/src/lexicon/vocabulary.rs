//! Typed surface vocabularies: visual objects, gazetteer places, scale
//! words, location cues and the generated CLDR month table.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Per-language visual-object vocabulary (typed OBJECT candidates).
#[derive(Debug, Clone, Default, Deserialize)]
pub struct ObjectVocabulary {
    pub terms: BTreeMap<String, Vec<String>>,
}

/// One place from the GeoNames index. `aliases` are the lowercased primary
/// name, ASCII name and alternate names (Latin, Greek or Cyrillic script) that
/// the index can type as a LOCATION.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Place {
    pub name: String,
    #[serde(default)]
    pub country: String,
    #[serde(default)]
    pub population: u64,
    #[serde(default)]
    pub aliases: Vec<String>,
}

/// The gazetteer that types single surfaces without context (brands, cities,
/// works, known people). `locations` is the hand-curated seed; `places` is the
/// real GeoNames index (cities500: populated places with population >= 5000,
/// plus capitals, CC BY 4.0). The typing mechanism is the same for both.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct EntityGazetteer {
    /// Surname particles per language ("de Vries", "van Dijk"): a lowercase
    /// connector that stays inside a person name when a capitalized token
    /// follows it.
    #[serde(default)]
    pub name_particles: BTreeMap<String, Vec<String>>,
    pub object_words: Vec<String>,
    /// Nouns that stay VISUAL_CONCEPT explicitly ("company").
    pub generic_visual_nouns: Vec<String>,
    pub company_suffixes: Vec<String>,
    /// Commercial head nouns that close an organization name even without a
    /// legal suffix: two capitalized tokens whose head is one of these
    /// ("Aurora Sport", "Lumen Energia") are an organization, never a person.
    #[serde(default)]
    pub company_head_words: Vec<String>,
    /// Event/competition/exhibition head nouns that close an event name even
    /// without an organization marker ("Black Expo", "Film Festival").
    #[serde(default)]
    pub event_head_words: Vec<String>,
    /// Language-specific institution heads/tails that type a capitalized
    /// multiword name as an organization (e.g. "Prism Laboratory").
    #[serde(default)]
    pub organization_markers: BTreeMap<String, Vec<String>>,
    /// Verb lemmas whose syntactic complements commonly denote organizations
    /// (join, leave, work with, or be elected to one). This is contextual type
    /// evidence for ambiguous proper nouns, not a list of organization names.
    #[serde(default)]
    pub organization_context_verbs: BTreeMap<String, Vec<String>>,
    /// Verb lemmas that take an organization as their `nsubj` (estimate,
    /// expect, claim). Kept separate from complement verbs so a person subject
    /// of "work" or "enter" is never promoted to an organization.
    #[serde(default)]
    pub organization_subject_verbs: BTreeMap<String, Vec<String>>,
    /// Generic company nouns that introduce a name ("La empresa Agua Norte",
    /// "Perusahaan Air Utara"). They are not part of the name itself.
    #[serde(default)]
    pub generic_company_nouns: BTreeMap<String, Vec<String>>,
    pub brands: Vec<String>,
    pub locations: Vec<String>,
    /// Explicit multiword names with a known semantic type. This outranks the
    /// capitalization-based PERSON fallback (for example, "Trump Tower" is a
    /// facility and "Federal Reserve" is an organization).
    #[serde(default)]
    pub typed_entities: BTreeMap<String, Vec<String>>,
    /// GeoNames places; empty when the index is disabled by an override.
    #[serde(default)]
    pub places: Vec<Place>,
    /// Common words per language that are also place aliases ("corte",
    /// "come", "casa"). They are excluded from gazetteer typing in that
    /// language so a common noun never becomes a LOCATION.
    #[serde(default)]
    pub place_ambiguities: BTreeMap<String, Vec<String>>,
    pub works: Vec<String>,
    pub persons: Vec<String>,
    pub product_names: Vec<String>,
    pub product_substrings: Vec<String>,
}

/// Type of a quantity inferred from its unit suffix. The closed subset of
/// kinds that `visualner` used to carry as bare strings; `as_wire` keeps the
/// wire value byte-identical to the historical ones.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
pub enum QuantityKind {
    #[serde(rename = "NUMBER")]
    Number,
    #[serde(rename = "PERCENT")]
    Percent,
    #[serde(rename = "MONEY")]
    Money,
    #[serde(rename = "TIME")]
    Time,
}

impl QuantityKind {
    pub fn as_wire(self) -> &'static str {
        match self {
            Self::Number => "NUMBER",
            Self::Percent => "PERCENT",
            Self::Money => "MONEY",
            Self::Time => "TIME",
        }
    }
}

/// One entry of the `suffix -> kind` table. The order of the table in
/// `scale_words.json` is the matching contract (most specific first).
#[derive(Debug, Clone, Deserialize)]
pub struct QuantitySuffix {
    pub suffix: String,
    pub kind: QuantityKind,
}

/// Scaled-quantity vocabulary: scale words ("2 Millionen"), the English
/// singular chain ("2 million"), measurement units and currencies.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct ScaleWords {
    pub words: Vec<String>,
    pub english_scale_words: Vec<String>,
    pub unit_words: Vec<String>,
    #[serde(default)]
    pub percentage_words: Vec<String>,
    pub currency_words: Vec<String>,
    /// Physical measurement units ("12 km", "20 °C"); lowercase, matched
    /// on a word boundary after a number.
    #[serde(default)]
    pub measurement_units: Vec<String>,
    /// Unit suffixes of spelled numbers ("per cent" -> PERCENT, "years" ->
    /// TIME). Single source of truth for both the digits and the words path.
    #[serde(default)]
    pub quantity_suffixes: Vec<QuantitySuffix>,
}

impl ScaleWords {
    /// Classifies the tail of a spelled number. Returns the matched suffix
    /// and its kind for the first entry with a non-alphanumeric boundary.
    pub fn quantity_suffix(&self, tail_lower: &str) -> Option<(&str, QuantityKind)> {
        self.quantity_suffixes.iter().find_map(|entry| {
            (tail_lower.starts_with(entry.suffix.as_str())
                && Self::has_word_boundary(tail_lower, entry.suffix.len()))
            .then_some((entry.suffix.as_str(), entry.kind))
        })
    }

    /// Shared word-boundary predicate: the character after `end` is not
    /// alphanumeric (or the string ended).
    pub fn has_word_boundary(text: &str, end: usize) -> bool {
        text.get(end..)
            .and_then(|tail| tail.chars().next())
            .is_none_or(|next| !next.is_alphanumeric())
    }

    /// Physical measurement unit after a number ("12 km", "20 °C").
    pub fn measurement_unit(&self, tail_lower: &str) -> Option<&str> {
        self.measurement_units
            .iter()
            .find(|unit| {
                tail_lower.starts_with(unit.as_str())
                    && Self::has_word_boundary(tail_lower, unit.len())
            })
            .map(String::as_str)
    }
}

/// Locale-scoped inflected surfaces for places whose canonical name is in the
/// gazetteer. `query_form` says which surface the contextual query uses:
/// `canonical` (Polish apposition) or `source` (Russian source case).
#[derive(Debug, Clone, Default, Deserialize)]
pub struct PlaceInflections {
    #[serde(default)]
    pub schema: String,
    #[serde(default)]
    pub languages: BTreeMap<String, PlaceInflectionLanguage>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct PlaceInflectionLanguage {
    #[serde(default)]
    pub query_form: String,
    /// Canonical place name -> inflected surfaces that resolve to it.
    #[serde(default)]
    pub places: BTreeMap<String, Vec<String>>,
    /// Common words with the same ending that must never become a place.
    #[serde(default)]
    pub blocklist: Vec<String>,
}

/// Four explicit ordinal markers per language. The middle list holds variants;
/// the inner list holds the words of one marker ("na końcu", "ten slotte").
pub type OrderedStepMarkers = Vec<Vec<Vec<String>>>;

#[derive(Debug, Clone, Default, Deserialize)]
pub struct OrderedSteps {
    #[serde(default)]
    pub schema: String,
    #[serde(default)]
    pub languages: BTreeMap<String, OrderedStepMarkers>,
}

/// Contextual geographic cues (no gazetteer: syntax only).
#[derive(Debug, Clone, Default, Deserialize)]
pub struct LocationCues {
    pub context_prepositions: Vec<String>,
    /// Street-type words that belong in a grounded address surface (for
    /// example Italian "via Pascoli"), rather than being dropped before the
    /// place name.
    #[serde(default)]
    pub street_address_cues: Vec<String>,
    /// Prepositions that also mark human indirect objects (for example
    /// Italian/Spanish/Portuguese "a"). A place-name cue needs gazetteer
    /// evidence when one of these precedes a capitalized span.
    #[serde(default)]
    pub ambiguous_context_prepositions: Vec<String>,
    pub genitive_prepositions: Vec<String>,
    pub container_nouns: Vec<String>,
    pub generic_location_nouns: Vec<String>,
    /// Locative prepositions that ground a bare prepositional phrase
    /// ("stadio di Torino" → located_in).
    pub sentence_locative_prepositions: Vec<String>,
}

/// Month names generated from CLDR (`lexicon/months.json`, synced by
/// `lexicon/tools/sync_cldr_months.py`): the ten supported languages' wide
/// month names in both CLDR contexts, plus documented legacy aliases. The
/// array order is the matching tie-break order.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Months {
    pub months: Vec<MonthEntry>,
    pub legacy_aliases: Vec<MonthAlias>,
}

/// One generated month name with its calendar number (1-12).
#[derive(Debug, Clone, Deserialize)]
pub struct MonthEntry {
    pub name: String,
    pub month: u8,
    #[serde(default)]
    pub locales: Vec<String>,
    #[serde(default)]
    pub contexts: Vec<String>,
}

/// A historical spelling kept for compatibility (see the sync tool).
#[derive(Debug, Clone, Deserialize)]
pub struct MonthAlias {
    pub name: String,
    pub month: u8,
    #[serde(default)]
    pub reason: String,
}

impl Months {
    /// The (name, calendar month) table in generated tie-break order, for
    /// date-span scanning.
    pub fn date_scan_table(&self) -> Vec<(String, u8)> {
        self.months
            .iter()
            .map(|entry| (entry.name.clone(), entry.month))
            .collect()
    }

    /// The names in generated tie-break order, for whole-token entity typing.
    pub fn typing_names(&self) -> Vec<String> {
        self.months.iter().map(|entry| entry.name.clone()).collect()
    }
}
