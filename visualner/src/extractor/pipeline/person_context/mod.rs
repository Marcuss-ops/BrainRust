//! Person-context resolution: script-stated people, aliases, organizations
//! and the appositive/name-run policies applied on top of the model output.
//!
//! Split from the former `pipeline/names.rs` (BR-RES-10). Every call site in
//! `pipeline.rs` keeps the same `use person_context::*;` surface.

use super::*;

mod aliases;
mod appositions;
mod mentions;
mod name_runs;
mod organizations;

pub use aliases::script_person_tokens;
pub(crate) use aliases::{extraction_identity_key, promote_person_alias_entities};
pub(crate) use appositions::*;
pub(crate) use mentions::*;
pub(crate) use name_runs::*;
pub(crate) use organizations::*;

#[cfg(test)]
mod tests;
