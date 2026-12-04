//! # semantic-core — shared semantic extraction base
//!
//! The single home for the semantic algorithms that every extractor shares.
//! Rust's mission: analyse a script in full and return every editorial and
//! visual *candidate* with identity, evidence and priority consistent.
//! PipelineGen selects and orchestrates; Chronon renders. This crate never
//! touches FFmpeg, GPU, compositing or RenderingGen — it is pure text
//! analysis with deterministic, source-grounded output.
//!
//! Layering (no cycles):
//!
//! ```text
//! semantic-core   (this crate: numbers, dates, identity, relations, manifest)
//!   ├── visualner         (entity tokenizer)   -> re-exports dates/numbers
//!   ├── pipelinegen-muscles (phrase/scene)     -> re-exports dates/numbers
//!   └── semantic-engine   (the NDJSON worker)  -> builds the manifest
//! ```
//!
//! Unification here means ONE numeric parser, ONE date normalizer, ONE token
//! normalizer (`text`), ONE identity registry and ONE relation vocabulary — not
//! one giant file. Each collector keeps its tokenizer-specific span detection;
//! the parse and the typed projection live here so two paths can never
//! disagree about a value or about which phrase matches a timing stream.

#![deny(unsafe_code)]

pub mod bullets;
pub mod chart_cues;
pub mod content_fingerprint;
pub mod cue_timing;
pub mod dates;
pub mod discourse;
pub mod entity_capabilities;
pub mod entity_linker;
pub mod entity_type_terms;
pub mod event;
mod generated_language_packs;
mod generated_language_profiles;
mod generated_legal_packs;
mod generated_units;
pub mod grounding;
pub mod identity;
pub mod language_packs;
pub mod language_profiles;
pub mod legal_packs;
pub mod lexicon;
pub mod localized_identity;
pub mod manifest;
pub mod narrative;
pub mod number_words;
pub mod numbers;
mod pack_index;
pub mod phrase_align;
pub mod phrase_impact;
pub mod phrase_select;
pub mod quantity;
pub mod relations;
pub mod sentences;
pub mod text;
pub mod units;

pub use bullets::{BulletCandidate, BulletSignal, SignalKind};
pub use dates::{temporal_facts, DatePrecision, TemporalFact};
pub use event::{EventEvidence, EventFrame, EventParticipant, EventTime};
pub use identity::{
    role_of, stable_surface_key, CanonicalIdentity, EntityRole, IdentityRegistry, LinkCandidate,
    LinkEvidenceSpan, LinkFeature, LinkStatus, LinkedEntity, Mention, SearchIntent,
};
pub use manifest::{global_identities, identity_ids_for_scene, to_v4_value};
pub use manifest::{
    AnalyzerVersions, Candidate, ComposedImageQuery, ConsolidatedDate, ConsolidatedDateSpan,
    ConsolidatedEventLink, ConsolidatedFact, ConsolidationInventory, ConsolidationMetrics,
    ConsolidationSceneStats, ContextualImageQuery, CoverageItem, CrossSceneRoute,
    CrossSceneRouteStop, EntityAttribute, EntityAttributeList, EntityFact, FactRepresentation,
    ImportantSegment, ManifestVersion, MicroSummary, PersonAgeFact, PersonRelation, PersonRole,
    Place, ProductionCandidate, QueryComponent, ReferenceNumber, RoleRank, RoleStatus, RoleTense,
    Route, RouteEvidence, RouteStop, SceneCoverage, SceneInput, SceneManifest, ScriptRequest,
    SearchFeedback, SearchFeedbackEntry, SearchQuery, SearchRetry, SemanticGroup,
    SemanticGroupMember, SemanticManifest, StoryEdge, StoryGraph, StoryNode, VisualConsolidation,
    VisualCoverage, VisualProposal, PRODUCIBLE_SCHEMA_VERSIONS, SCHEMA_VERSION, SCHEMA_VERSION_V4,
    SUPPORTED_SCHEMA_VERSIONS, VISUAL_CONSOLIDATION_SCHEMA,
};
pub use manifest::{ChartItem, ChartMetadata};
pub use narrative::{
    DiscourseCounts, DiscourseProjection, DiscourseReference, EntityThread, SceneContinuity,
    ThreadBeat, DISCOURSE_SCHEMA,
};
pub use numbers::{
    parse_unambiguous_value, scale_word_factor, values_are_comparable, NumericFact, NumericForm,
    NumericKind,
};
pub use quantity::{Quantity, QuantityComparison, QuantityPeriod};
pub use relations::{AssertedRelation, CoMention, RelationStatus, RelationView};
pub use sentences::{split_sentences, SentenceSpan};
