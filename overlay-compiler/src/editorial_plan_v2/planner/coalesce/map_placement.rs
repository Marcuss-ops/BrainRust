//! Map placement around a fused chain: a resolved map is the georeferenced,
//! category-certified layer, so it keeps its window and searches the free space
//! of its scene instead of being dropped with the chain container.

use std::collections::HashMap;

use super::*;

pub(super) struct ReservedChain {
    scene_id: String,
    start_us: i64,
    end_us: i64,
    occupied: Vec<(i64, i64)>,
}

/// The scene window a map may move inside, and the chains that reserve part of
/// it. Bundled so the fit test stays a small, named predicate.
struct MapPlacement<'a> {
    scene_id: &'a str,
    chains: &'a [ReservedChain],
    scene_start: i64,
    scene_end: i64,
}

impl MapPlacement<'_> {
    fn window_fits(&self, items: &[PlanItemV2], index: usize, start: i64, duration: i64) -> bool {
        let end = start.saturating_add(duration);
        start >= self.scene_start
            && end <= self.scene_end
            && !self
                .chains
                .iter()
                .filter(|chain| chain.scene_id == self.scene_id)
                .flat_map(|chain| chain.occupied.iter().copied())
                .any(|(occupied_start, occupied_end)| {
                    windows_overlap(start, end, occupied_start, occupied_end)
                })
            && !items.iter().enumerate().any(|(other_index, other)| {
                other_index != index
                    && is_resolved_map(other)
                    && other.scene_id == self.scene_id
                    && windows_overlap(start, end, other.window_us().0, other.window_us().1)
            })
    }
}

pub(super) fn reserved_chains(
    items: &[PlanItemV2],
    dropped: &BTreeSet<usize>,
) -> Vec<ReservedChain> {
    items
        .iter()
        .enumerate()
        .filter(|(index, item)| is_chain_kind(&item.kind) && !dropped.contains(index))
        .map(|(_, item)| {
            let (start, end) = item.window_us();
            ReservedChain {
                scene_id: item.scene_id.clone(),
                start_us: start,
                end_us: end,
                occupied: chain_occupied_windows(item),
            }
        })
        .collect()
}

fn scene_start_bounds(items: &[PlanItemV2]) -> HashMap<String, i64> {
    let mut starts: HashMap<String, i64> = HashMap::new();
    for item in items {
        let (start, end) = item.window_us();
        if end <= start {
            continue;
        }
        starts
            .entry(item.scene_id.clone())
            .and_modify(|current| *current = (*current).min(start))
            .or_insert(start);
    }
    starts
}

fn inferred_scene_end_bounds(items: &[PlanItemV2]) -> HashMap<String, i64> {
    let mut ends: HashMap<String, i64> = HashMap::new();
    for item in items {
        let (start, end) = item.window_us();
        if end <= start {
            continue;
        }
        ends.entry(item.scene_id.clone())
            .and_modify(|current| *current = (*current).max(end))
            .or_insert(end);
    }
    ends
}

/// Start positions of the free windows between the chains of one scene, in
/// the order that leaves the map closest to its editorial position.
fn free_window_starts(
    chains: &[ReservedChain],
    scene_id: &str,
    scene_start: i64,
    scene_end: i64,
    preferred_start: i64,
) -> Vec<i64> {
    let mut blocked: Vec<(i64, i64)> = chains
        .iter()
        .filter(|chain| chain.scene_id == scene_id)
        .flat_map(|chain| chain.occupied.iter().copied())
        .filter(|(blocked_start, blocked_end)| {
            blocked_end > blocked_start
                && windows_overlap(*blocked_start, *blocked_end, scene_start, scene_end)
        })
        .map(|(blocked_start, blocked_end)| {
            (blocked_start.max(scene_start), blocked_end.min(scene_end))
        })
        .collect();
    blocked.sort_by_key(|(blocked_start, _)| *blocked_start);
    let mut starts: Vec<i64> = Vec::new();
    let mut cursor = scene_start;
    for (blocked_start, blocked_end) in blocked {
        if blocked_start > cursor {
            starts.push(cursor);
        }
        cursor = cursor.max(blocked_end);
        if cursor >= scene_end {
            break;
        }
    }
    if cursor < scene_end {
        starts.push(cursor);
    }
    starts.sort_by_key(|candidate| candidate.saturating_sub(preferred_start).abs());
    starts.dedup();
    starts
}

/// Moves every resolved map that overlaps a chain container into the nearest
/// free window of its scene. A map that cannot be moved stays where it is; the
/// caller then drops the conflicted chain instead.
pub(super) fn fit_resolved_maps_after_chains(
    items: &mut [PlanItemV2],
    chains: &[ReservedChain],
    scene_ends: &BTreeMap<String, i64>,
) {
    let scene_starts = scene_start_bounds(items);
    let inferred_ends = inferred_scene_end_bounds(items);
    for index in 0..items.len() {
        relocate_map_after_chain(
            items,
            index,
            chains,
            scene_ends,
            &scene_starts,
            &inferred_ends,
        );
    }
}

fn relocate_map_after_chain(
    items: &mut [PlanItemV2],
    index: usize,
    chains: &[ReservedChain],
    scene_ends: &BTreeMap<String, i64>,
    scene_starts: &HashMap<String, i64>,
    inferred_ends: &HashMap<String, i64>,
) {
    if !is_resolved_map(&items[index]) {
        return;
    }
    let (start, end) = items[index].window_us();
    if end <= start {
        return;
    }
    let duration = end.saturating_sub(start);
    let scene_id = items[index].scene_id.clone();
    let overlaps_container = chains.iter().any(|chain| {
        chain.scene_id == scene_id && windows_overlap(start, end, chain.start_us, chain.end_us)
    });
    if !overlaps_container {
        return;
    }
    let scene_start = scene_starts.get(&scene_id).copied().unwrap_or(0);
    let scene_end = scene_ends
        .get(&scene_id)
        .copied()
        .or_else(|| inferred_ends.get(&scene_id).copied())
        .unwrap_or(end);
    let placement = MapPlacement {
        scene_id: &scene_id,
        chains,
        scene_start,
        scene_end,
    };
    // A map already inside an authored pause needs no move; one that lands on
    // a segment searches the pauses and the free space around the chain.
    if placement.window_fits(items, index, start, duration) {
        return;
    }
    let target = free_window_starts(chains, &scene_id, scene_start, scene_end, start)
        .into_iter()
        .find(|candidate| placement.window_fits(items, index, *candidate, duration));
    let Some(target) = target else {
        return;
    };
    items[index].start_us = target;
    items[index].duration_us = duration;
    items[index].start_ms = target / 1_000;
    items[index].end_ms = (target.saturating_add(duration) + 999) / 1_000;
}
