//! Declared motion capabilities for linked editorial compositions.
//!
//! Chain participation is a declared capability, never an id prefix. The
//! planner reads this catalog from the request (`motion_capabilities`); when
//! the catalog is absent it keeps the legacy `short_phrase_` prefix rule, so an
//! older producer keeps its exact behaviour.

use std::collections::BTreeMap;
use std::fmt;

use serde::de::Error as DeserializeError;
use serde::{Deserialize, Deserializer, Serialize};

use super::Error;

/// Schema version of the capability catalog.
pub const CAPABILITIES_SCHEMA_VERSION: &str = "motion_capabilities.v1";

/// Motion targets the catalog may declare.
pub const TARGET_PHRASE: &str = "phrase";
/// Image target.
pub const TARGET_IMAGE: &str = "image";
/// Date target.
pub const TARGET_DATE: &str = "date";
/// Metric target.
pub const TARGET_METRIC: &str = "metric";
/// Caption target.
pub const TARGET_CAPTION: &str = "caption";
/// Map target.
pub const TARGET_MAP: &str = "map";
/// Map callout choreography target.
pub const TARGET_MAP_CALLOUT: &str = "map_callout";

/// One declared motion capability.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MotionCapability {
    /// Registry motion id.
    pub motion_id: String,
    /// Registry family, when declared.
    #[serde(default)]
    pub family: String,
    /// Motion target (`phrase`, `image`, `date`, `metric`, `caption`, `map`,
    /// `map_callout`).
    pub target: String,
    /// Whether the motion may join a shared-canvas link group.
    #[serde(default)]
    pub supports_chain: bool,
    /// Whether the motion composes on a shared canvas at all.
    #[serde(default)]
    pub supports_shared_canvas: bool,
    /// Whether the motion can hold its composed state while later members enter.
    #[serde(default)]
    pub supports_persistent_hold: bool,
    /// Declared ceiling of a persistent hold, in microseconds.
    #[serde(default)]
    pub max_hold_us: i64,
}

/// The catalog itself.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Catalog {
    /// Schema version, see [`CAPABILITIES_SCHEMA_VERSION`].
    pub schema_version: String,
    /// Catalog revision label.
    pub catalog_revision: String,
    /// Human description.
    pub description: String,
    /// Declared motions.
    pub motions: Vec<MotionCapability>,
    #[serde(skip)]
    index: BTreeMap<String, usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CatalogWire {
    schema_version: String,
    #[serde(default)]
    catalog_revision: String,
    #[serde(default)]
    description: String,
    motions: Vec<MotionCapability>,
}

impl<'de> Deserialize<'de> for Catalog {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let wire = CatalogWire::deserialize(deserializer)?;
        Catalog::from_wire(wire).map_err(DeserializeError::custom)
    }
}

impl Catalog {
    /// Parses and indexes a capability catalog. Duplicate ids and an unexpected
    /// schema version are errors: an untrusted catalog never admits anything.
    pub fn parse(raw: &[u8]) -> Result<Self, Error> {
        serde_json::from_slice(raw)
            .map_err(|error| Error::new("unknown_field", "capabilities", error.to_string()))
    }

    /// Parses a catalog that arrived as a JSON value inside the request.
    pub fn from_value(value: &serde_json::Value) -> Result<Self, Error> {
        serde_json::from_value(value.clone())
            .map_err(|error| Error::new("unknown_field", "motion_capabilities", error.to_string()))
    }

    fn from_wire(wire: CatalogWire) -> Result<Self, Error> {
        if wire.schema_version != CAPABILITIES_SCHEMA_VERSION {
            return Err(Error::new(
                "unsupported_schema",
                "capabilities.schema_version",
                wire.schema_version,
            ));
        }
        let mut catalog = Catalog {
            schema_version: wire.schema_version,
            catalog_revision: wire.catalog_revision,
            description: wire.description,
            motions: wire.motions,
            index: BTreeMap::new(),
        };
        for position in 0..catalog.motions.len() {
            let id = catalog.motions[position].motion_id.trim().to_string();
            if id.is_empty() {
                return Err(Error::new(
                    "missing_field",
                    format!("capabilities.motions[{position}].motion_id"),
                    "",
                ));
            }
            if catalog.motions[position].target.trim().is_empty() {
                return Err(Error::new(
                    "missing_field",
                    format!("capabilities.motions[{position}].target"),
                    id.clone(),
                ));
            }
            if catalog.index.contains_key(&id) {
                return Err(Error::new("duplicate_motion", "capabilities.motions", id));
            }
            catalog.motions[position].motion_id = id.clone();
            catalog.index.insert(id, position);
        }
        Ok(catalog)
    }

    /// Looks one motion up.
    pub fn lookup(&self, motion_id: &str) -> Option<&MotionCapability> {
        self.index
            .get(motion_id.trim())
            .and_then(|position| self.motions.get(*position))
    }

    /// Whether a motion may join a shared-canvas link group.
    pub fn chain_capable(&self, motion_id: &str) -> bool {
        self.lookup(motion_id)
            .is_some_and(|motion| motion.supports_chain && motion.supports_shared_canvas)
    }

    /// Whether a motion can hold its composed state for `hold_us`, within the
    /// declared ceiling.
    pub fn hold_capable(&self, motion_id: &str, hold_us: i64) -> bool {
        let Some(motion) = self.lookup(motion_id) else {
            return false;
        };
        if !motion.supports_persistent_hold {
            return false;
        }
        motion.max_hold_us <= 0 || hold_us <= motion.max_hold_us
    }

    /// Number of declared motions.
    pub fn len(&self) -> usize {
        self.motions.len()
    }

    /// Whether the catalog is empty.
    pub fn is_empty(&self) -> bool {
        self.motions.is_empty()
    }
}

impl fmt::Display for Catalog {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "motion_capabilities({} motions)", self.len())
    }
}
