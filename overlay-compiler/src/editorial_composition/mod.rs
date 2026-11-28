//! Contract-only editorial composition envelope (`editorial_composition.v1`).
//!
//! The planner does not build one of these yet and nothing in the compile path
//! calls into this module. It mirrors the Go contract in PipelineGen
//! (`internal/kernel/overlayplan/editorialcomposition`) so the shared corpus in
//! `contracts/editorial-composition-v1` is verified by both boundaries with the
//! same codes and the same verdicts.
//!
//! What the envelope describes, and what the current planner cannot express:
//!
//! - a persistent background inherited from a member of the same composition;
//! - a short and a long phrase linked into one shared-canvas choreography;
//! - a progressive micro summary of consecutive phrases;
//! - an explicit or chapter-only scene opening;
//! - a date (or a metric) attached to an entity instead of competing for its
//!   own window;
//! - typed chart points that keep value/period/unit together;
//! - a map photo callout anchored on a pin, with a verified asset.
//!
//! Chain participation comes from the declared capability catalog, not from the
//! `short_phrase_` id prefix the planner uses today.

use std::fmt;

use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::Value;

pub mod capabilities;
mod validate;

pub use capabilities::{Catalog, MotionCapability, CAPABILITIES_SCHEMA_VERSION};

/// Composition envelope version.
pub const SCHEMA_VERSION: &str = "editorial_composition.v1";

/// One fail-closed contract rejection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    /// Stable classification, mirroring the Go `Code*` constants.
    pub code: &'static str,
    /// JSON path of the offending value.
    pub path: String,
    /// Concrete rejected value, when there is one.
    pub detail: String,
}

impl Error {
    /// Builds a rejection.
    pub fn new(code: &'static str, path: impl Into<String>, detail: impl Into<String>) -> Self {
        Self {
            code,
            path: path.into(),
            detail: detail.into(),
        }
    }

    /// Prefixes the path, so a member rejection names its index.
    pub fn prefixed(mut self, prefix: &str) -> Self {
        self.path = format!("{prefix}{}", self.path);
        self
    }
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.detail.is_empty() {
            write!(formatter, "{} at {}", self.code, self.path)
        } else {
            write!(formatter, "{} at {}: {}", self.code, self.path, self.detail)
        }
    }
}

impl std::error::Error for Error {}

/// A half-open interval on the canonical timeline, in microseconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Window {
    /// Inclusive start.
    pub start_us: i64,
    /// Non-negative duration.
    pub duration_us: i64,
}

impl Window {
    /// Exclusive end.
    pub fn end_us(&self) -> i64 {
        self.start_us + self.duration_us
    }
}

/// Background modes.
pub const BACKGROUND_INDEPENDENT: &str = "independent";
/// Inherit the previous visual state inside the same composition.
pub const BACKGROUND_INHERIT: &str = "inherit_visual_state";
/// Reuse a content-addressed snapshot for an independent artifact.
pub const BACKGROUND_SNAPSHOT: &str = "previous_snapshot";

/// The composition background policy.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Background {
    /// Mode, see the `BACKGROUND_*` constants.
    pub mode: String,
    /// Member whose persistent visual state is inherited.
    #[serde(default)]
    pub source_member_id: String,
    /// Content-addressed snapshot, for `previous_snapshot`.
    #[serde(default)]
    pub snapshot: Option<SnapshotRef>,
    /// Whether the inherited state survives the whole composition.
    #[serde(default)]
    pub persist: bool,
}

/// A content-addressed last-frame snapshot.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SnapshotRef {
    /// Asset identity.
    pub asset_id: String,
    /// Lowercase hex sha256.
    pub sha256: String,
}

/// Chapter modes.
pub const CHAPTER_OFF: &str = "off";
/// Planner picks a transcript-grounded title.
pub const CHAPTER_AUTO: &str = "auto";
/// The payload supplies the title.
pub const CHAPTER_EXPLICIT: &str = "explicit";
/// The scene shows only the chapter overlay.
pub const CHAPTER_ONLY: &str = "chapter_only";

/// Transcript grounding.
pub const GROUNDING_TRANSCRIPT: &str = "transcript";
/// Authored title, exempt from verbatim grounding.
pub const GROUNDING_AUTHORED: &str = "authored";

/// Documentary style family.
pub const STYLE_DOCUMENTARY: &str = "documentary";
/// Editorial minimal style family.
pub const STYLE_EDITORIAL_MINIMAL: &str = "editorial_minimal";

/// The scene-opening chapter policy.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Chapter {
    /// Mode, see the `CHAPTER_*` constants.
    pub mode: String,
    /// Style family.
    #[serde(default)]
    pub style_family: String,
    /// Visible duration in milliseconds.
    #[serde(default)]
    pub duration_ms: i64,
    /// Grounding source, see the `GROUNDING_*` constants.
    #[serde(default)]
    pub grounding: String,
    /// Authored titles.
    #[serde(default)]
    pub titles: Vec<ChapterTitle>,
}

/// One explicitly authored scene title.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChapterTitle {
    /// Scene the title belongs to.
    pub scene_id: String,
    /// Authored title text.
    pub title: String,
    /// One-based chapter number.
    pub chapter_number: i64,
}

/// Link holds.
pub const HOLD_HANDOFF: &str = "handoff";
/// Keep the previous member visible.
pub const HOLD_PERSIST: &str = "persist";

/// Shared-choreography membership of one member.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Link {
    /// Group identity.
    pub group_id: String,
    /// One-based order inside the group.
    pub order: i64,
    /// Hold policy, see `HOLD_*`.
    pub hold: String,
}

/// The shared member fields, copied out for validation.
#[derive(Debug, Clone)]
pub struct MemberBase {
    /// Member identity.
    pub member_id: String,
    /// Kind discriminator.
    pub kind: String,
    /// Inclusive start.
    pub start_us: i64,
    /// Non-negative duration.
    pub duration_us: i64,
    /// Relative z-order.
    pub z: i32,
    /// Entrance motion.
    pub motion_id: String,
    /// Link membership.
    pub link: Option<Link>,
    /// Whether the member stays available as an inherited background.
    pub persistent: bool,
}

/// One phrase.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PhraseMember {
    /// Member identity.
    pub member_id: String,
    /// Kind discriminator, always `phrase`.
    pub kind: String,
    /// Inclusive start.
    pub start_us: i64,
    /// Non-negative duration.
    pub duration_us: i64,
    /// Relative z-order.
    #[serde(default)]
    pub z: i32,
    /// Entrance motion.
    #[serde(default)]
    pub motion_id: String,
    /// Link membership.
    #[serde(default)]
    pub link: Option<Link>,
    /// Persistent visual state.
    #[serde(default)]
    pub persistent: bool,
    /// Phrase text.
    pub text: String,
    /// Lane, `short` or `long`.
    pub lane: String,
}

/// One entity card or image.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EntityMember {
    /// Member identity.
    pub member_id: String,
    /// Kind discriminator, always `entity`.
    pub kind: String,
    /// Inclusive start.
    pub start_us: i64,
    /// Non-negative duration.
    pub duration_us: i64,
    /// Relative z-order.
    #[serde(default)]
    pub z: i32,
    /// Entrance motion.
    #[serde(default)]
    pub motion_id: String,
    /// Link membership.
    #[serde(default)]
    pub link: Option<Link>,
    /// Persistent visual state.
    #[serde(default)]
    pub persistent: bool,
    /// Entity identity.
    pub entity_id: String,
    /// Card label.
    #[serde(default)]
    pub label: String,
    /// Verified asset.
    #[serde(default)]
    pub asset: Option<AssetRef>,
    /// Typed children (date, metric, caption).
    #[serde(default)]
    pub attachments: Vec<Attachment>,
}

/// Attachment roles.
pub const ROLE_DATE: &str = "date";
/// Metric attachment.
pub const ROLE_METRIC: &str = "metric";
/// Caption attachment.
pub const ROLE_CAPTION: &str = "caption";

/// A verified media identity.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AssetRef {
    /// Asset identity.
    pub asset_id: String,
    /// Lowercase hex sha256.
    #[serde(default)]
    pub sha256: String,
    /// Media type.
    #[serde(default)]
    pub media_type: String,
}

/// A typed child of an entity member.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Attachment {
    /// Attachment identity.
    #[serde(default)]
    pub attachment_id: String,
    /// Role, see `ROLE_*`.
    pub role: String,
    /// Displayed value.
    pub value: String,
    /// Unit, required for a metric.
    #[serde(default)]
    pub unit: String,
    /// Position, `auto` when empty.
    #[serde(default)]
    pub position: String,
    /// Attachment motion.
    #[serde(default)]
    pub motion_id: String,
    /// Sub-element the attachment hangs from.
    #[serde(default)]
    pub anchor: String,
    /// Grounded source span.
    #[serde(default)]
    pub evidence: Option<Evidence>,
}

/// Grounded source span of an attached value.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Evidence {
    /// Verbatim text.
    pub text: String,
    /// Inclusive start.
    #[serde(default)]
    pub start_us: i64,
    /// Duration.
    #[serde(default)]
    pub duration_us: i64,
}

/// One typed chart point.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChartPoint {
    /// Period label (`2005`, `2025-01`, ...).
    pub period: String,
    /// Value, absent when the datum is missing.
    #[serde(default)]
    pub value: Option<i64>,
    /// Per-point unit, must agree with the chart unit.
    #[serde(default)]
    pub unit: String,
    /// Scene the point is grounded in.
    #[serde(default)]
    pub scene_id: String,
    /// Grounded source span.
    #[serde(default)]
    pub evidence: Option<Evidence>,
}

/// One named series of a multi-series chart.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChartSeries {
    /// Series identity.
    pub series_id: String,
    /// Series label.
    #[serde(default)]
    pub label: String,
    /// Series points.
    pub points: Vec<ChartPoint>,
}

/// A typed chart.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChartMember {
    /// Member identity.
    pub member_id: String,
    /// Kind discriminator, always `chart`.
    pub kind: String,
    /// Inclusive start.
    pub start_us: i64,
    /// Non-negative duration.
    pub duration_us: i64,
    /// Relative z-order.
    #[serde(default)]
    pub z: i32,
    /// Entrance motion.
    #[serde(default)]
    pub motion_id: String,
    /// Link membership.
    #[serde(default)]
    pub link: Option<Link>,
    /// Persistent visual state.
    #[serde(default)]
    pub persistent: bool,
    /// Chart subject.
    pub subject: String,
    /// Chart metric.
    pub metric: String,
    /// Chart unit.
    pub unit: String,
    /// Certified layout.
    pub layout: String,
    /// Single-series points.
    #[serde(default)]
    pub points: Vec<ChartPoint>,
    /// Multi-series points.
    #[serde(default)]
    pub series: Vec<ChartSeries>,
}

/// Callout kind: a photograph.
pub const CALLOUT_PHOTO: &str = "photo";
/// Connector: animated leader line.
pub const CONNECTOR_LEADER: &str = "leader_line";
/// Connector: none.
pub const CONNECTOR_NONE: &str = "none";

/// A photo callout anchored on a pin.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MapCallout {
    /// Kind, see `CALLOUT_PHOTO`.
    pub kind: String,
    /// Verified asset.
    #[serde(default)]
    pub asset: Option<AssetRef>,
    /// Connector, see `CONNECTOR_*`.
    #[serde(default)]
    pub connector: String,
    /// Placement request.
    #[serde(default)]
    pub placement: String,
    /// Certified choreography id.
    pub choreography: String,
    /// Grounded source span.
    #[serde(default)]
    pub evidence: Option<Evidence>,
}

/// One geographic anchor.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MapPin {
    /// Pin identity.
    pub pin_id: String,
    /// Pin label.
    #[serde(default)]
    pub label: String,
    /// Latitude.
    pub latitude: f64,
    /// Longitude.
    pub longitude: f64,
    /// Level of detail.
    #[serde(default)]
    pub lod: String,
    /// Photo callout.
    #[serde(default)]
    pub callout: Option<MapCallout>,
}

/// A map composition; it owns the full georeferenced canvas.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MapMember {
    /// Member identity.
    pub member_id: String,
    /// Kind discriminator, always `map`.
    pub kind: String,
    /// Inclusive start.
    pub start_us: i64,
    /// Non-negative duration.
    pub duration_us: i64,
    /// Relative z-order.
    #[serde(default)]
    pub z: i32,
    /// Entrance motion.
    #[serde(default)]
    pub motion_id: String,
    /// Link membership, forbidden for maps.
    #[serde(default)]
    pub link: Option<Link>,
    /// Persistent visual state.
    #[serde(default)]
    pub persistent: bool,
    /// Map type.
    #[serde(default)]
    pub map_type: String,
    /// Pins.
    pub pins: Vec<MapPin>,
}

/// Progressive reveal.
pub const REVEAL_PROGRESSIVE: &str = "progressive";
/// Replace the previous line.
pub const REVEAL_REPLACE: &str = "replace";

/// One micro summary line.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SummaryPoint {
    /// Line text.
    pub text: String,
    /// Inclusive start.
    pub start_us: i64,
    /// Non-negative duration.
    pub duration_us: i64,
    /// Line motion.
    #[serde(default)]
    pub motion_id: String,
}

/// A local micro summary of consecutive phrases.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SummaryMember {
    /// Member identity.
    pub member_id: String,
    /// Kind discriminator, always `summary`.
    pub kind: String,
    /// Inclusive start.
    pub start_us: i64,
    /// Non-negative duration.
    pub duration_us: i64,
    /// Relative z-order.
    #[serde(default)]
    pub z: i32,
    /// Entrance motion.
    #[serde(default)]
    pub motion_id: String,
    /// Link membership.
    #[serde(default)]
    pub link: Option<Link>,
    /// Persistent visual state.
    #[serde(default)]
    pub persistent: bool,
    /// Reveal policy, see `REVEAL_*`.
    pub reveal: String,
    /// Lines.
    pub points: Vec<SummaryPoint>,
}

/// A standalone date card.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DateMember {
    /// Member identity.
    pub member_id: String,
    /// Kind discriminator, always `date`.
    pub kind: String,
    /// Inclusive start.
    pub start_us: i64,
    /// Non-negative duration.
    pub duration_us: i64,
    /// Relative z-order.
    #[serde(default)]
    pub z: i32,
    /// Entrance motion.
    #[serde(default)]
    pub motion_id: String,
    /// Link membership.
    #[serde(default)]
    pub link: Option<Link>,
    /// Persistent visual state.
    #[serde(default)]
    pub persistent: bool,
    /// Date value (`2025`, `2025-01`, `2025-01-31`).
    pub value: String,
    /// Position request.
    #[serde(default)]
    pub position: String,
}

/// One member of the composition.
#[derive(Debug, Clone)]
pub enum Member {
    /// A phrase.
    Phrase(PhraseMember),
    /// An entity card or image.
    Entity(EntityMember),
    /// A typed chart.
    Chart(ChartMember),
    /// A map with pins and optional callouts.
    Map(MapMember),
    /// A local micro summary.
    Summary(SummaryMember),
    /// A standalone date card.
    Date(DateMember),
}

/// Every member kind carries the same shared fields; this keeps the copy in
/// one place without adding a trait the wire types do not need.
macro_rules! member_base {
    ($member:expr) => {
        MemberBase {
            member_id: $member.member_id.clone(),
            kind: $member.kind.clone(),
            start_us: $member.start_us,
            duration_us: $member.duration_us,
            z: $member.z,
            motion_id: $member.motion_id.clone(),
            link: $member.link.clone(),
            persistent: $member.persistent,
        }
    };
}

impl Member {
    /// The shared fields of the member.
    pub fn base(&self) -> MemberBase {
        match self {
            Member::Phrase(member) => member_base!(member),
            Member::Entity(member) => member_base!(member),
            Member::Chart(member) => member_base!(member),
            Member::Map(member) => member_base!(member),
            Member::Summary(member) => member_base!(member),
            Member::Date(member) => member_base!(member),
        }
    }
}

/// One editorial composition of a scene.
#[derive(Debug, Clone)]
pub struct Composition {
    /// Envelope version.
    pub schema_version: String,
    /// Composition identity.
    pub composition_id: String,
    /// Scene identity.
    pub scene_id: String,
    /// Certified extent.
    pub window: Window,
    /// Background policy.
    pub background: Option<Background>,
    /// Chapter policy.
    pub chapter: Option<Chapter>,
    /// Members.
    pub members: Vec<Member>,
}

#[derive(Deserialize)]
struct SchemaHeader {
    schema_version: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CompositionWire {
    schema_version: String,
    composition_id: String,
    scene_id: String,
    window: Window,
    #[serde(default)]
    background: Option<Background>,
    #[serde(default)]
    chapter: Option<Chapter>,
    #[serde(default)]
    members: Vec<Value>,
}

#[derive(Deserialize)]
struct MemberHeader {
    kind: String,
}

/// Strictly decodes one composition. Unknown fields and unknown member kinds
/// are errors, and the schema version is checked before anything else.
pub fn decode(raw: &[u8]) -> Result<Composition, Error> {
    let header: SchemaHeader = serde_json::from_slice(raw)
        .map_err(|error| Error::new("unknown_field", "composition", error.to_string()))?;
    if header.schema_version != SCHEMA_VERSION {
        return Err(Error::new(
            "unsupported_schema",
            "schema_version",
            header.schema_version,
        ));
    }
    let wire: CompositionWire = serde_json::from_slice(raw)
        .map_err(|error| Error::new("unknown_field", "composition", error.to_string()))?;
    let mut members = Vec::with_capacity(wire.members.len());
    for (index, value) in wire.members.iter().enumerate() {
        let member =
            decode_member(value).map_err(|error| error.prefixed(&format!("members[{index}]: ")))?;
        members.push(member);
    }
    Ok(Composition {
        schema_version: wire.schema_version,
        composition_id: wire.composition_id,
        scene_id: wire.scene_id,
        window: wire.window,
        background: wire.background,
        chapter: wire.chapter,
        members,
    })
}

fn decode_member(value: &Value) -> Result<Member, Error> {
    let header: MemberHeader = serde_json::from_value(value.clone())
        .map_err(|error| Error::new("unsupported_member_kind", "kind", error.to_string()))?;
    let member = match header.kind.trim() {
        "phrase" => Member::Phrase(from_value(value)?),
        "entity" => Member::Entity(from_value(value)?),
        "chart" => Member::Chart(from_value(value)?),
        "map" => Member::Map(from_value(value)?),
        "summary" => Member::Summary(from_value(value)?),
        "date" => Member::Date(from_value(value)?),
        other => {
            return Err(Error::new(
                "unsupported_member_kind",
                "kind",
                other.to_string(),
            ))
        }
    };
    Ok(member)
}

fn from_value<T: DeserializeOwned>(value: &Value) -> Result<T, Error> {
    serde_json::from_value(value.clone())
        .map_err(|error| Error::new("unknown_field", "member", error.to_string()))
}
