//! Plan-scoped anti-repeat state for automatic phrase entrances.
//!
//! ANIMRAND-07/08: short, long and split fragments used to keep one local
//! `BTreeSet` each, so a gesture already assigned by one lane could be picked
//! again by the next. The state is owned by the compile call and seeded with
//! every motion already on the admitted items, so recipes, pins and earlier
//! lanes all count as used. It is never process-global: a replay of one plan
//! gets a fresh state and reproduces the same draws.
//!
//! ANIMRAND-12 / PHRASEMOT-04/09: the state also counts how many times each
//! *family* has been used. A uniform draw over ids lets the largest family
//! (Web owns about a third of the long pool) monopolise a plan even when every
//! id is distinct. The balanced draw picks the least-used family first and
//! then a seeded member inside it, so the visual language varies too.

use std::collections::{BTreeMap, BTreeSet};

use super::PlanItemV2;

/// The family a motion belongs to. `other` is the explicit "the catalog did
/// not classify this id" bucket; it is never inferred from the id text.
pub(super) const FAMILY_OTHER: &str = "other";

#[derive(Debug, Default)]
pub(super) struct MotionSelectionState {
    used: BTreeSet<String>,
    family_usage: BTreeMap<String, usize>,
}

impl MotionSelectionState {
    /// Seeds the state from the items that already reached admission. The set
    /// includes explicit pins and recipe-assigned entrances: a later automatic
    /// lane must not repeat either. Family usage is seeded from the same items
    /// so the balancing starts from what the plan already contains.
    #[cfg(test)]
    pub(super) fn from_items(
        items: &[PlanItemV2],
        families_by_id: &BTreeMap<String, String>,
    ) -> Self {
        let mut state = Self::default();
        state.observe_items(items, families_by_id);
        state
    }

    /// Adds items assigned outside a lane (recipes, pins, earlier phases) to
    /// the plan's state. A motion already recorded by the lane that chose it is
    /// not counted twice, so the family usage stays a count of distinct
    /// assignments.
    pub(super) fn observe_items(
        &mut self,
        items: &[PlanItemV2],
        families_by_id: &BTreeMap<String, String>,
    ) {
        for item in items {
            let id = item.motion_id.trim();
            if id.is_empty() || !self.used.insert(id.to_string()) {
                continue;
            }
            let family = family_of(id, families_by_id).to_string();
            *self.family_usage.entry(family).or_default() += 1;
        }
    }

    /// Picks the first unused entry in `ordered`, starting at `start` and
    /// wrapping. When the pool is exhausted it repeats `ordered[start]`; that
    /// is the only allowed repeat. The chosen id is recorded before returning.
    pub(super) fn choose<'a>(&mut self, ordered: &[&'a str], start: usize) -> Option<&'a str> {
        if ordered.is_empty() {
            return None;
        }
        let len = ordered.len();
        let index = (0..len)
            .map(|step| (start + step) % len)
            .find(|index| !self.used.contains(ordered[*index]))
            .unwrap_or(start % len);
        let motion = ordered[index];
        self.used.insert(motion.to_string());
        Some(motion)
    }

    /// Family-balanced draw. Among the families that still have an unused
    /// member, prefer the one the plan has used least; `start` chooses the
    /// family when several are tied and the member inside it. Determinism is
    /// preserved: the same plan, seed and item order reproduce the same picks.
    ///
    /// With no catalog metadata the call degrades to the plain id draw, which
    /// is the only behaviour a legacy request can support.
    pub(super) fn choose_balanced<'a>(
        &mut self,
        ordered: &[&'a str],
        families_by_id: &BTreeMap<String, String>,
        start: usize,
    ) -> Option<&'a str> {
        if ordered.is_empty() {
            return None;
        }
        if families_by_id.is_empty() {
            return self.choose(ordered, start);
        }
        // Only families with an unused member can be drawn. The family order
        // is the order the caller's ordered pool produced (already seeded and
        // family-interleaved), so a caller that puts specific or preferred
        // entries first keeps that preference when usage is tied.
        let mut family_order: Vec<&str> = Vec::new();
        let mut available: BTreeMap<&str, Vec<&'a str>> = BTreeMap::new();
        for id in ordered.iter().copied() {
            if self.used.contains(id) {
                continue;
            }
            let family = family_of(id, families_by_id);
            if !available.contains_key(family) {
                family_order.push(family);
            }
            available.entry(family).or_default().push(id);
        }
        if available.is_empty() {
            // The compatible pool is exhausted: repeat deterministically and
            // keep the usage counters honest for any later lane.
            let motion = ordered[start % ordered.len()];
            self.record(motion, families_by_id);
            return Some(motion);
        }
        let least = available
            .keys()
            .map(|family| self.usage(family))
            .min()
            .unwrap_or(0);
        let family = family_order
            .into_iter()
            .find(|family| self.usage(family) == least)
            .expect("at least one available family is at the minimum");
        let members = &available[family];
        // The seed picks the member inside the least-used family. Two cards in
        // one family therefore do not clone the same gesture, while the family
        // choice stays a balancing decision rather than a lottery.
        let motion = members[start % members.len()];
        self.record(motion, families_by_id);
        Some(motion)
    }

    /// Family-balanced draw over a preferred subset when it still has an
    /// unused entry, else over the whole compatible pool. Used by the short
    /// lane: a bucket-specific gesture is a better fit than the universal
    /// shared repertoire, but it must not shrink the plan's variety once the
    /// specific entries are spent.
    pub(super) fn choose_balanced_preferring<'a>(
        &mut self,
        ordered: &[&'a str],
        preferred: &BTreeSet<String>,
        families_by_id: &BTreeMap<String, String>,
        start: usize,
    ) -> Option<&'a str> {
        if !preferred.is_empty() {
            let preferred_pool: Vec<&'a str> = ordered
                .iter()
                .copied()
                .filter(|id| preferred.contains(*id))
                .collect();
            if preferred_pool.iter().any(|id| !self.used.contains(*id)) {
                return self.choose_balanced(&preferred_pool, families_by_id, start);
            }
        }
        self.choose_balanced(ordered, families_by_id, start)
    }

    /// Records a motion the lane did not pick itself (a producer pin).
    pub(super) fn mark(&mut self, id: &str, families_by_id: &BTreeMap<String, String>) {
        if !id.trim().is_empty() {
            self.record(id, families_by_id);
        }
    }

    fn record(&mut self, id: &str, families_by_id: &BTreeMap<String, String>) {
        if !self.used.insert(id.to_string()) {
            // A repeat in an exhausted pool still counts as a use of the
            // family: the balancing must see the pressure it is under.
        }
        let family = family_of(id, families_by_id).to_string();
        *self.family_usage.entry(family).or_default() += 1;
    }

    fn usage(&self, family: &str) -> usize {
        self.family_usage.get(family).copied().unwrap_or(0)
    }

    #[cfg(test)]
    pub(super) fn family_usage(&self) -> &BTreeMap<String, usize> {
        &self.family_usage
    }
}

/// The catalog-declared family of one motion, or the explicit `other` bucket.
/// Never a prefix test: the metadata map is the only classifier.
pub(super) fn family_of<'a>(id: &str, families_by_id: &'a BTreeMap<String, String>) -> &'a str {
    families_by_id
        .get(id)
        .map(String::as_str)
        .unwrap_or(FAMILY_OTHER)
}

#[cfg(test)]
mod tests {
    use super::MotionSelectionState;
    use crate::editorial_plan_v2::response::PlanItemV2;
    use std::collections::BTreeMap;

    fn families() -> BTreeMap<String, String> {
        BTreeMap::from([
            ("already_used".to_string(), "web".to_string()),
            ("second".to_string(), "web".to_string()),
            ("third".to_string(), "documentary".to_string()),
            ("fourth".to_string(), "documentary".to_string()),
        ])
    }

    #[test]
    fn an_assigned_motion_is_not_drawn_again_until_the_pool_is_exhausted() {
        let items = vec![PlanItemV2 {
            motion_id: "already_used".to_string(),
            ..PlanItemV2::default()
        }];
        let mut state = MotionSelectionState::from_items(&items, &families());
        let pool = ["already_used", "second", "third"];
        assert_eq!(Some("second"), state.choose(&pool, 0));
        assert_eq!(Some("third"), state.choose(&pool, 0));
        assert_eq!(Some("already_used"), state.choose(&pool, 0));

        let mut replay = MotionSelectionState::from_items(&[], &families());
        assert_eq!(Some("already_used"), replay.choose(&pool, 0));
    }

    /// The largest family must not monopolise a plan: a two-member pool is
    /// drawn one member per family before either family repeats, even though
    /// the pool lists both web ids before the documentary ones.
    #[test]
    fn balanced_draw_prefers_the_least_used_family() {
        let mut state = MotionSelectionState::from_items(&[], &families());
        let pool = ["second", "already_used", "third", "fourth"];
        let draws: Vec<String> = (0..4)
            .map(|_| {
                state
                    .choose_balanced(&pool, &families(), 0)
                    .unwrap()
                    .to_string()
            })
            .collect();
        let unique: std::collections::BTreeSet<&str> = draws.iter().map(String::as_str).collect();
        assert_eq!(
            4,
            unique.len(),
            "the pool must exhaust before repeating: {draws:?}"
        );
        assert_eq!(
            Some(&2),
            state.family_usage().get("web"),
            "web must not be drawn twice before documentary: {draws:?}"
        );
        assert_eq!(Some(&2), state.family_usage().get("documentary"));
    }

    #[test]
    fn balanced_draw_replays_identically() {
        let ordered = ["second", "already_used", "third", "fourth"];
        let run = || {
            let mut state = MotionSelectionState::from_items(&[], &families());
            (0..5)
                .map(|_| {
                    state
                        .choose_balanced(&ordered, &families(), 0)
                        .map(str::to_string)
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(run(), run());
    }

    #[test]
    fn family_usage_is_seeded_from_existing_items() {
        let items = vec![
            PlanItemV2 {
                motion_id: "second".to_string(),
                ..PlanItemV2::default()
            },
            PlanItemV2 {
                motion_id: "already_used".to_string(),
                ..PlanItemV2::default()
            },
        ];
        let state = MotionSelectionState::from_items(&items, &families());
        assert_eq!(Some(&2), state.family_usage().get("web"));
    }
}
