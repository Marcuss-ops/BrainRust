//! Chain coalescing: caption/entity-card fusion and the camera chain
//! segments. The fused item is one plan item, not a post-plan patch.

use std::collections::{BTreeSet, HashMap};

use super::*;

mod cumulative;
mod map_placement;

use map_placement::{fit_resolved_maps_after_chains, reserved_chains};

/// Whether this run requested the opt-in cumulative chain semantics.
pub(super) fn cumulative_mode_enabled(counts: &std::collections::BTreeMap<String, i64>) -> bool {
    cumulative::cumulative_enabled(counts)
}

use crate::editorial_composition::Catalog;
use crate::editorial_plan_v2::is_chain_kind;
use crate::EditorialBulletStyleV2;

/// Default handoff between two chain segments. It is a real gap in the plan:
/// the previous segment has ended, the next one has not started yet.
/// `animation_counts.chain_handoff_ms` overrides it (0 makes segments abut).
///
/// Owner: `overlay-compiler` planner. Removal: 2027-03-31, once every producer
/// sets `chain_handoff_ms`. Ticket:
/// `docs/tickets/code-hygiene-2026-11-24/07-LEGACY-BRANCHES-AND-ARGS.md`.
/// Covered by `planner/tests/chains.rs::general_chain_handoff_can_be_removed`,
/// `general_chain_handoff_is_configurable`,
/// `chain_camera_knob_selects_a_camera_pan_for_image_chains_only` (legacy text
/// handoff) and `tests/overlay_plan_contract.rs` (400 ms handoff).
pub(super) const CHAIN_HANDOFF_US: i64 = 400_000;

/// A card needs this long to read its caption even when the scene is about to
/// end. A segment clipped below it is a flash, not a readable beat.
pub(super) const MIN_CHAIN_SEGMENT_US: i64 = 1_000_000;

/// Preferred hold for a non-text segment. The chain uses the scene's remaining
/// room first; this is a floor, never a reason to escape the scene window.
const PREFERRED_CHAIN_HOLD_US: i64 = 2_500_000;

/// Minimum lead a segment must have over the next one before its settled
/// prefix becomes the next segment's backdrop. Authored overlay windows
/// routinely overlap; what matters is that the previous overlay has finished
/// its entrance (the certified recipes use 8 frames) when the next one starts.
const SETTLED_BACKDROP_MIN_LEAD_US: i64 = 500_000;

/// Ports `CoalesceChainedOverlaysWithSceneEnds`: nearby, same-scene overlays
/// fuse into one sequential chain only after admission. Captioned entity cards
/// are image-backed and fuse as one image_chain; plain photos stay standalone
/// so a text card never interrupts a slideshow.
pub(super) fn coalesce_chained_overlays(
    items: Vec<PlanItemV2>,
    request: &EditorialPlanV2Request,
    scene_ends: &BTreeMap<String, i64>,
) -> Vec<PlanItemV2> {
    let chain_settings = chain_config(&request.canvas.animation_counts);
    // Chain admission is a declared capability (ED-08). The producer ships the
    // full catalog in every request; an undeclared text motion, or a request
    // without a catalog, is deliberately not chain admitted. There is no
    // id-prefix fallback left to disagree with the declaration.
    let capabilities = request.motion_capabilities.as_ref();
    // `chain_camera` is the run-level choreography knob: 0 (default) keeps the
    // legacy per-segment fly-under handoff; 1..4 select the four certified
    // camera-pan directions. Only sequential image chains consume it.
    // Owner: `overlay-compiler` planner. Removal: 2027-03-31. Ticket:
    // `docs/tickets/code-hygiene-2026-11-24/07-LEGACY-BRANCHES-AND-ARGS.md`.
    // Covered by
    // `planner/tests/chains.rs::chain_camera_knob_selects_a_camera_pan_for_image_chains_only`.
    let chain_camera = chain_camera_direction(&request.canvas.animation_counts);
    // Cumulative is an explicit opt-in. It keeps the source windows intact and
    // allows plain photos and timeline dates to participate in a mixed chain.
    let cumulative = cumulative::cumulative_enabled(&request.canvas.animation_counts);
    let (reserved, reserved_chains) = reserve_exact_chain_sequences(
        items,
        request,
        scene_ends,
        capabilities,
        &request.canvas.editorial_bullet_styles,
    );
    let Some((max_gap_us, max_segments, handoff_us)) = chain_settings else {
        let mut out = reserved;
        out.extend(reserved_chains);
        out.sort_by(|left, right| {
            left.window_us()
                .0
                .cmp(&right.window_us().0)
                .then_with(|| left.id.cmp(&right.id))
        });
        return out;
    };
    if reserved.len() < 2 {
        let mut out = reserved;
        out.extend(reserved_chains);
        out.sort_by(|left, right| {
            left.window_us()
                .0
                .cmp(&right.window_us().0)
                .then_with(|| left.id.cmp(&right.id))
        });
        return out;
    }
    let items = reserved;
    let has_images = items.iter().any(|item| chain_family(&item.kind) == "image");
    if has_images {
        let entity_image_conflicts: Vec<bool> = items
            .iter()
            .enumerate()
            .map(|(index, item)| {
                is_captioned_entity_image(item)
                    && items.iter().enumerate().any(|(other_index, other)| {
                        index != other_index
                            && !is_captioned_entity_image(other)
                            && other.scene_id == item.scene_id
                            && {
                                let (start, end) = item.window_us();
                                let (other_start, other_end) = other.window_us();
                                windows_overlap(start, end, other_start, other_end)
                            }
                    })
            })
            .collect();
        // A plain photo that sits next to a different overlay family is the
        // image that overlay is composed over, so it must join the chain
        // instead of staying standalone. Photos inside an image run keep the
        // historical standalone treatment (a slideshow must not interrupt a
        // text card).
        let bridging = transition_image_neighbors(&items, max_gap_us);
        let mut standalone_images = Vec::new();
        let mut standalone_entity_images = Vec::new();
        let mut others = Vec::new();
        for (index, item) in items.into_iter().enumerate() {
            if is_captioned_entity_image(&item) && entity_image_conflicts[index] {
                // A verified portrait is a distinct editorial asset. Keeping
                // it outside proximity chains lets the final chain resolver
                // place it in a free scene interval instead of truncating it
                // when a nearby chain reaches its segment cap.
                standalone_entity_images.push(item);
                continue;
            }
            if !cumulative
                && chain_family(&item.kind) == "image"
                && !is_captioned_entity_image(&item)
                && !bridging[index]
            {
                // Plain photos are never fused into a chain container. The
                // renderer lowers a chain's image segments as a simultaneous
                // deck on the right when the segments carry no per-card
                // viewport, so generic images stay standalone and the planner
                // sequences their windows after coalescing.
                standalone_images.push(item);
            } else {
                // A captioned entity image and an entity card are the same
                // editorial object at two stages: the card still waits for its
                // verified portrait (Go promotes it after the Rust plan), the
                // image already carries one. They must share ONE coalescing
                // run, otherwise a scene with six nearby identities produced
                // two partial chains — verified images in one, pending cards in
                // the other — that Go then promoted independently.
                others.push(item);
            }
        }
        let mut out = standalone_images;
        out.extend(standalone_entity_images);
        out.extend(coalesce_chain_subset(
            others,
            max_gap_us,
            max_segments,
            handoff_us,
            scene_ends,
            &request.canvas.image_motions,
            &creative_seed(request),
            capabilities,
            &request.canvas.editorial_bullet_styles,
            cumulative,
        ));
        out.sort_by(|left, right| {
            left.window_us()
                .0
                .cmp(&right.window_us().0)
                .then_with(|| left.id.cmp(&right.id))
        });
        let mut out = apply_chain_camera(out, chain_camera, cumulative);
        let exact = apply_chain_camera(reserved_chains, chain_camera, cumulative);
        out.extend(exact);
        out.sort_by(|left, right| {
            left.window_us()
                .0
                .cmp(&right.window_us().0)
                .then_with(|| left.id.cmp(&right.id))
        });
        return out;
    }
    let mut out = apply_chain_camera(
        coalesce_chain_subset(
            items,
            max_gap_us,
            max_segments,
            handoff_us,
            scene_ends,
            &request.canvas.image_motions,
            &creative_seed(request),
            capabilities,
            &request.canvas.editorial_bullet_styles,
            cumulative,
        ),
        chain_camera,
        cumulative,
    );
    out.extend(reserved_chains);
    out.sort_by(|left, right| {
        left.window_us()
            .0
            .cmp(&right.window_us().0)
            .then_with(|| left.id.cmp(&right.id))
    });
    out
}

#[derive(Debug, Clone)]
struct RequiredSequenceMember {
    sequence_index: usize,
    scene_id: String,
    content: String,
    motion_id: String,
}

// Reserve exact sequence members before proximity coalescing. Incomplete,
// ambiguous, out-of-order, or unfit requests stay unconsumed; PipelineGen's
// sealed-plan conformance check then rejects the missing chain rather than
// silently substituting a nearby event.
fn reserve_exact_chain_sequences(
    mut items: Vec<PlanItemV2>,
    request: &EditorialPlanV2Request,
    scene_ends: &BTreeMap<String, i64>,
    capabilities: Option<&Catalog>,
    bullet_pins: &[EditorialBulletStyleV2],
) -> (Vec<PlanItemV2>, Vec<PlanItemV2>) {
    let mut groups: BTreeMap<String, Vec<RequiredSequenceMember>> = BTreeMap::new();
    for directive in &request.canvas.animation_directives {
        let Some(object) = directive.as_object() else {
            continue;
        };
        let Some(id) = object
            .get("chain_sequence_id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
        else {
            continue;
        };
        let mode = object
            .get("mode")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let scene = object
            .get("scene_ref")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim();
        let content = object
            .get("content")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim();
        let motion_id = object
            .get("motion_id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim();
        let index = object
            .get("sequence_index")
            .and_then(Value::as_u64)
            .map(|value| value as usize);
        if mode != "exact"
            || scene.is_empty()
            || content.is_empty()
            || motion_id.is_empty()
            || index.is_none()
        {
            continue;
        }
        groups
            .entry(id.to_string())
            .or_default()
            .push(RequiredSequenceMember {
                sequence_index: index.expect("checked above"),
                scene_id: scene.to_string(),
                content: content.to_string(),
                motion_id: motion_id.to_string(),
            });
    }
    if groups.is_empty() {
        return (items, Vec::new());
    }

    let handoff_us = chain_config(&request.canvas.animation_counts)
        .map(|(_, _, handoff)| handoff)
        .unwrap_or(CHAIN_HANDOFF_US);
    let cumulative = cumulative_mode_enabled(&request.canvas.animation_counts);
    let mut reserved_indices = BTreeSet::new();
    let mut chains = Vec::new();
    for (sequence_id, mut members) in groups {
        members.sort_by_key(|member| member.sequence_index);
        if members.len() < 2
            || members
                .iter()
                .enumerate()
                .any(|(index, member)| member.sequence_index != index)
            || members
                .iter()
                .any(|member| member.scene_id != members[0].scene_id)
        {
            continue;
        }
        let mut selected = Vec::with_capacity(members.len());
        let mut selected_indices = Vec::with_capacity(members.len());
        let mut valid = true;
        for member in &members {
            let matches: Vec<usize> = items
                .iter()
                .enumerate()
                .filter_map(|(index, item)| {
                    (item.scene_id == member.scene_id
                        && item.text.trim().eq_ignore_ascii_case(&member.content)
                        && item.motion_id.trim() == member.motion_id
                        && motion_origin(item) == Some(ORIGIN_EXPLICIT))
                    .then_some(index)
                })
                .collect();
            if matches.len() != 1 || reserved_indices.contains(&matches[0]) {
                valid = false;
                break;
            }
            let index = matches[0];
            if !chainable(&items[index], capabilities, bullet_pins, cumulative) {
                valid = false;
                break;
            }
            selected_indices.push(index);
            selected.push(items[index].clone());
        }
        if !valid
            || selected
                .windows(2)
                .any(|pair| pair[0].window_us().0 > pair[1].window_us().0)
        {
            continue;
        }
        let scene_id = members[0].scene_id.clone();
        let fitted = cumulative::fit_group_to_scene_end(
            &selected,
            scene_ends.get(&scene_id).copied(),
            handoff_us,
            cumulative,
        );
        if fitted != selected.len() {
            continue;
        }
        let mut chain = fuse_chain(
            &selected,
            chains.len() as u64,
            handoff_us,
            &request.canvas.image_motions,
            &creative_seed(request),
            cumulative,
        );
        chain.id = format!("{}:chain-sequence:{}", scene_id, sequence_id);
        if let Some(params) = chain.params.as_mut().and_then(Value::as_object_mut) {
            params.insert("chain_sequence_id".to_string(), json!(sequence_id));
        }
        for index in selected_indices {
            reserved_indices.insert(index);
        }
        chains.push(chain);
    }
    let mut remaining = Vec::with_capacity(items.len().saturating_sub(reserved_indices.len()));
    for (index, item) in items.drain(..).enumerate() {
        if !reserved_indices.contains(&index) {
            remaining.push(item);
        }
    }
    (remaining, chains)
}

/// Reserves every fused chain window against the rest of the plan.
///
/// Coalescing runs after the map resolver and re-lays its segments
/// sequentially (preferred hold + handoff), so the container can grow over an
/// overlay that was placed on its own beat. The renderer then composites the
/// later item on top and the chain, including its captions, disappears from the
/// final video. The chain is the editorial owner of its window: any non-chain,
/// non-background item that intersects it is dropped, except resolved maps,
/// which must survive for rendering and category certification. Two chains
/// never share a window either; the later one is dropped instead of letting
/// both render.
///
/// Background layers are the canvas, not competing overlays, so they survive.
#[cfg(test)]
pub(super) fn resolve_chain_overlaps(items: Vec<PlanItemV2>) -> Vec<PlanItemV2> {
    resolve_chain_overlaps_with_scene_ends(items, &BTreeMap::new())
}

#[cfg(test)]
pub(super) fn resolve_chain_overlaps_with_scene_ends(
    items: Vec<PlanItemV2>,
    scene_ends: &BTreeMap<String, i64>,
) -> Vec<PlanItemV2> {
    let mut decisions = Vec::new();
    resolve_chain_overlaps_with_scene_ends_and_decisions(items, scene_ends, &mut decisions)
}

pub(super) fn resolve_chain_overlaps_with_scene_ends_and_decisions(
    items: Vec<PlanItemV2>,
    scene_ends: &BTreeMap<String, i64>,
    decisions: &mut Vec<PlanDecisionV2>,
) -> Vec<PlanItemV2> {
    let mut items = items;
    let (kept_windows, mut dropped) = surviving_chain_windows(&items);
    if kept_windows.is_empty() {
        return items;
    }
    let chains = reserved_chains(&items, &dropped);
    fit_resolved_maps_after_chains(&mut items, &chains, scene_ends);
    // A map that cannot be moved out of a chain segment wins: maps are the
    // georeferenced, category-certified layer, while a chain is an optional
    // grouping. Drop the whole conflicted chain (the validator would reject
    // the plan otherwise) and let the map keep its window.
    dropped.extend(map_conflicted_chains(&items, &dropped));
    // Verified entity portraits carry identity evidence that is lost when the
    // optional mixed chain paints over them. Give the portrait its requested
    // interval and remove only the conflicting chain.
    let portrait_priority_drops = entity_image_conflicted_chains(&items, &dropped);
    for index in &portrait_priority_drops {
        push_decision(
            decisions,
            STAGE_OVERLAP,
            REASON_ENTITY_IMAGE_PRIORITY,
            &items[*index],
        );
    }
    dropped.extend(portrait_priority_drops);
    // Only surviving chains own timeline windows. A provisional chain that
    // loses to an earlier chain or to a resolved map must not push or suppress
    // a date card.
    let mut owned = chain_ownership(&items, &dropped);
    let mut scene_bounds = scene_bounds_of(&items);
    for (scene_id, scene_end) in scene_ends {
        if let Some(bounds) = scene_bounds.get_mut(scene_id) {
            bounds.1 = bounds.1.max(*scene_end);
        }
    }
    relayout_images_and_dates(&mut items, &mut owned, &scene_bounds);
    items
        .into_iter()
        .enumerate()
        .filter(|(index, item)| {
            chain_reservation_keeps(*index, item, &dropped, &kept_windows, &owned)
        })
        .map(|(_, item)| item)
        .collect()
}

/// Chain containers in window order. Two chains never share a window: the
/// later one is dropped instead of letting both render.
fn surviving_chain_windows(items: &[PlanItemV2]) -> (Vec<(i64, i64)>, BTreeSet<usize>) {
    let mut chains: Vec<(usize, i64, i64)> = items
        .iter()
        .enumerate()
        .filter_map(|(index, item)| {
            let (start, end) = item.window_us();
            (is_chain_kind(&item.kind) && end > start).then_some((index, start, end))
        })
        .collect();
    // Explicit editorial sequences own their requested interval ahead of an
    // overlapping automatic proximity chain. Otherwise an unrelated nearby
    // pair could evict the required chronology after it was correctly fused.
    chains.sort_by_key(|(index, start, end)| {
        let explicit = items[*index]
            .params
            .as_ref()
            .is_some_and(|params| params.get("chain_sequence_id").is_some());
        (!explicit, *start, *end)
    });
    let mut kept: Vec<(i64, i64)> = Vec::with_capacity(chains.len());
    let mut dropped: BTreeSet<usize> = BTreeSet::new();
    for (index, start, end) in chains {
        if kept
            .iter()
            .any(|(kept_start, kept_end)| windows_overlap(start, end, *kept_start, *kept_end))
        {
            dropped.insert(index);
            continue;
        }
        kept.push((start, end));
    }
    (kept, dropped)
}

/// Chains that still cover a resolved map: the map keeps its window and the
/// chain goes, because the validator would reject the plan otherwise.
fn map_conflicted_chains(items: &[PlanItemV2], dropped: &BTreeSet<usize>) -> BTreeSet<usize> {
    items
        .iter()
        .enumerate()
        .filter(|(index, item)| is_chain_kind(&item.kind) && !dropped.contains(index))
        .filter(|(_, item)| {
            let occupied = chain_occupied_windows(item);
            items.iter().any(|other| {
                is_resolved_map(other)
                    && other.scene_id == item.scene_id
                    && occupied.iter().any(|(start, end)| {
                        let (map_start, map_end) = other.window_us();
                        windows_overlap(*start, *end, map_start, map_end)
                    })
            })
        })
        .map(|(index, _)| index)
        .collect()
}

fn entity_image_conflicted_chains(
    items: &[PlanItemV2],
    dropped: &BTreeSet<usize>,
) -> BTreeSet<usize> {
    items
        .iter()
        .enumerate()
        .filter(|(index, item)| {
            is_chain_kind(&item.kind)
                && !dropped.contains(index)
                && !item
                    .params
                    .as_ref()
                    .is_some_and(|params| params.get("chain_sequence_id").is_some())
        })
        .filter(|(_, chain)| {
            let occupied = chain_occupied_windows(chain);
            items.iter().any(|portrait| {
                portrait.kind.trim() == "entity_image"
                    && portrait.duration_us > 0
                    && portrait.scene_id == chain.scene_id
                    && occupied.iter().any(|(start, end)| {
                        let (portrait_start, portrait_end) = portrait.window_us();
                        windows_overlap(*start, *end, portrait_start, portrait_end)
                    })
            })
        })
        .map(|(index, _)| index)
        .collect()
}

/// What the surviving chains reserve: their visible segments, their containers
/// and the non-chain, non-background items that already occupy their scene.
struct ChainOwnership {
    segments: Vec<(String, Vec<(i64, i64)>)>,
    containers: Vec<(String, i64, i64)>,
    occupied: Vec<(String, String, i64, i64)>,
}

impl ChainOwnership {
    fn reserve_relocated(
        &mut self,
        id: String,
        scene_id: String,
        old: (i64, i64),
        new: (i64, i64),
    ) {
        if old == new {
            return;
        }
        if let Some(entry) = self.occupied.iter_mut().find(|entry| entry.0 == id) {
            entry.1 = scene_id;
            entry.2 = new.0;
            entry.3 = new.1;
        } else if new.1 > new.0 {
            self.occupied.push((id, scene_id, new.0, new.1));
        }
    }

    fn covers(&self, scene_id: &str, start: i64, end: i64) -> bool {
        self.segments.iter().any(|(chain_scene, segments)| {
            chain_scene == scene_id
                && segments.iter().any(|(segment_start, segment_end)| {
                    windows_overlap(start, end, *segment_start, *segment_end)
                })
        })
    }
}

fn chain_ownership(items: &[PlanItemV2], dropped: &BTreeSet<usize>) -> ChainOwnership {
    let survivors =
        |index: &usize, item: &PlanItemV2| is_chain_kind(&item.kind) && !dropped.contains(index);
    let segments = items
        .iter()
        .enumerate()
        .filter(|(index, item)| survivors(index, item))
        .map(|(_, item)| (item.scene_id.clone(), visible_chain_windows(item)))
        .collect();
    let containers = items
        .iter()
        .enumerate()
        .filter(|(index, item)| survivors(index, item))
        .map(|(_, item)| {
            let (start, end) = item.window_us();
            (item.scene_id.clone(), start, end)
        })
        .collect();
    let occupied = items
        .iter()
        .filter(|item| !is_chain_kind(&item.kind) && !is_background_template(&item.template_id))
        .map(|item| {
            let (start, end) = item.window_us();
            (item.id.clone(), item.scene_id.clone(), start, end)
        })
        .collect();
    ChainOwnership {
        segments,
        containers,
        occupied,
    }
}

fn scene_bounds_of(items: &[PlanItemV2]) -> HashMap<String, (i64, i64)> {
    let mut bounds: HashMap<String, (i64, i64)> = HashMap::new();
    for item in items {
        let (start, end) = item.window_us();
        if end <= start {
            continue;
        }
        bounds
            .entry(item.scene_id.clone())
            .and_modify(|bounds| {
                bounds.0 = bounds.0.min(start);
                bounds.1 = bounds.1.max(end);
            })
            .or_insert((start, end));
    }
    bounds
}

/// Photos, entity portraits, and date cards may use quiet gaps around chains;
/// anything that does not fit is zeroed here and dropped by the final filter.
fn relayout_images_and_dates(
    items: &mut [PlanItemV2],
    owned: &mut ChainOwnership,
    scene_bounds: &HashMap<String, (i64, i64)>,
) {
    for item in items.iter_mut() {
        let old_window = item.window_us();
        let moved = if is_plain_scene_image(item) || item.kind.trim() == "entity_image" {
            let occupied = owned.occupied.clone();
            if !fit_image_between_chain_segments(
                item,
                &owned.segments,
                &owned.containers,
                &occupied,
                scene_bounds.get(&item.scene_id).copied(),
            ) {
                item.duration_us = 0;
                continue;
            }
            true
        } else if is_timeline_date_card(item) {
            if !fit_date_card_between_chain_segments(item, &owned.segments) {
                item.duration_us = 0;
                continue;
            }
            true
        } else {
            false
        };
        // The occupancy snapshot must advance with every placement. Snapshotting
        // it once before the loop made two portraits that lost to the same
        // chain both choose the same first free gap (R61: 494953 ms twice).
        if moved {
            owned.reserve_relocated(
                item.id.clone(),
                item.scene_id.clone(),
                old_window,
                item.window_us(),
            );
        }
    }
}

/// The final keep/drop rule: a chain and a background own their window, a map
/// survives because it was already moved, a photo or date survives only in a
/// free gap, and any other overlay loses to the chain it intersects.
fn chain_reservation_keeps(
    index: usize,
    item: &PlanItemV2,
    dropped: &BTreeSet<usize>,
    kept_windows: &[(i64, i64)],
    owned: &ChainOwnership,
) -> bool {
    if is_timeline_date_card(item) && item.duration_us <= 0 {
        return false;
    }
    if dropped.contains(&index) {
        return false;
    }
    if is_chain_kind(&item.kind) || is_background_template(&item.template_id) {
        return true;
    }
    if is_resolved_map(item) || item.kind.trim() == "entity_image" {
        return true;
    }
    let (start, end) = item.window_us();
    if is_timeline_date_card(item) {
        return !owned.covers(&item.scene_id, start, end);
    }
    if is_plain_scene_image(item) {
        return item.duration_us > 0 && !owned.covers(&item.scene_id, start, end);
    }
    !kept_windows
        .iter()
        .any(|(chain_start, chain_end)| windows_overlap(start, end, *chain_start, *chain_end))
}

fn is_resolved_map(item: &PlanItemV2) -> bool {
    item.kind.trim().eq_ignore_ascii_case("map") && item.map.is_some()
}

/// Time the chain actually paints a card. A cumulative chain keeps the
/// authored pause between its segments, so a map can sit in that pause without
/// being hidden; a chain without segment params owns its whole container.
pub(crate) fn chain_occupied_windows(item: &PlanItemV2) -> Vec<(i64, i64)> {
    let windows = visible_chain_windows(item);
    if !windows.is_empty() {
        return windows;
    }
    let (start, end) = item.window_us();
    (end > start).then_some((start, end)).into_iter().collect()
}

fn is_plain_scene_image(item: &PlanItemV2) -> bool {
    item.kind == "image" && item.duration_us > 0
}

/// Generic scene photos are sequenced after entity chains are coalesced. If
/// that sequence lands on a chain segment, try the real quiet gaps between
/// its visible segments before dropping the photo with the chain container.
fn fit_image_between_chain_segments(
    item: &mut PlanItemV2,
    chains: &[(String, Vec<(i64, i64)>)],
    reserved: &[(String, i64, i64)],
    occupied: &[(String, String, i64, i64)],
    scene_bounds: Option<(i64, i64)>,
) -> bool {
    const PREFERRED_IMAGE_HOLD_US: i64 = 2_500_000;
    const MIN_READABLE_IMAGE_HOLD_US: i64 = 1_200_000;
    let required = item.duration_us.max(PREFERRED_IMAGE_HOLD_US);
    let (start, end) = item.window_us();
    let overlaps_chain_window = reserved.iter().any(|(scene_id, chain_start, chain_end)| {
        scene_id == &item.scene_id && windows_overlap(start, end, *chain_start, *chain_end)
    });
    if !overlaps_chain_window {
        return true;
    }
    let Some((scene_start, scene_end)) = scene_bounds else {
        return false;
    };
    let mut blocked: Vec<(i64, i64)> = chains
        .iter()
        .filter(|(scene_id, _)| scene_id == &item.scene_id)
        .flat_map(|(_, segments)| segments.iter().copied())
        .chain(
            occupied
                .iter()
                .filter_map(|(id, scene_id, occupied_start, occupied_end)| {
                    (id != &item.id && scene_id == &item.scene_id)
                        .then_some((*occupied_start, *occupied_end))
                }),
        )
        .filter(|(blocked_start, blocked_end)| *blocked_end > *blocked_start)
        .collect();
    blocked.sort_by_key(|window| window.0);

    // Search the whole scene, including free space before and after chains.
    let mut free = Vec::new();
    let mut cursor = scene_start;
    for (blocked_start, blocked_end) in blocked {
        let blocked_start = blocked_start.max(scene_start);
        let blocked_end = blocked_end.min(scene_end);
        if blocked_start > cursor {
            free.push((cursor, blocked_start));
        }
        cursor = cursor.max(blocked_end);
        if cursor >= scene_end {
            break;
        }
    }
    if cursor < scene_end {
        free.push((cursor, scene_end));
    }
    free.sort_by_key(|(gap_start, gap_end)| {
        if start < *gap_start {
            gap_start.saturating_sub(start)
        } else if start >= *gap_end {
            start.saturating_sub(*gap_end)
        } else {
            0
        }
    });
    for (gap_start, gap_end) in free {
        let hold = required.min(gap_end.saturating_sub(gap_start));
        if hold < MIN_READABLE_IMAGE_HOLD_US {
            continue;
        }
        if start >= gap_start && end <= gap_end {
            return true;
        }
        item.start_us = gap_start;
        item.duration_us = hold;
        item.start_ms = gap_start / 1_000;
        item.end_ms = (gap_start.saturating_add(hold) + 999) / 1_000;
        return true;
    }
    false
}

const DATE_CARD_READABLE_FLOOR_US: i64 = 2_000_000;
const DATE_CARD_CHAIN_SHIFT_LIMIT_US: i64 = 250_000;

pub(super) fn is_timeline_date_card(item: &PlanItemV2) -> bool {
    item.kind == "number"
        && item.template_id.trim() == crate::editorial_plan_v2::TEMPLATE_TIMELINE_DATE_CARD
}

fn visible_chain_windows(item: &PlanItemV2) -> Vec<(i64, i64)> {
    let Some(segments) = item
        .params
        .as_ref()
        .and_then(|params| params.get("chain_segments"))
        .and_then(Value::as_array)
    else {
        let (start, end) = item.window_us();
        return (end > start).then_some((start, end)).into_iter().collect();
    };
    let mut windows: Vec<(i64, i64)> = segments
        .iter()
        .filter_map(|segment| {
            let start = segment.get("start_us")?.as_i64()?;
            let duration = segment.get("duration_us")?.as_i64()?;
            (duration > 0).then_some((start, start.saturating_add(duration)))
        })
        .collect();
    windows.sort_by_key(|window| window.0);
    windows
}

/// Dates can use the quiet gaps inside a fused chain. If a date starts just
/// before the next spoken segment, move it by that small tail; if a segment
/// starts later in the date's hold, shorten the hold to the free gap when it
/// still leaves two readable seconds. Other overlays keep the chain's full
/// reserved window and are dropped on any intersection.
fn fit_date_card_between_chain_segments(
    item: &mut PlanItemV2,
    chains: &[(String, Vec<(i64, i64)>)],
) -> bool {
    for (scene_id, segments) in chains {
        if scene_id != &item.scene_id {
            continue;
        }
        for &(segment_start, segment_end) in segments {
            let mut item_end = item.start_us.saturating_add(item.duration_us.max(0));
            if !windows_overlap(item.start_us, item_end, segment_start, segment_end) {
                continue;
            }
            if item.start_us < segment_start {
                let readable_gap = segment_start - item.start_us;
                if readable_gap >= DATE_CARD_READABLE_FLOOR_US {
                    item.duration_us = readable_gap;
                    item_end = segment_start;
                    item.end_ms = (item_end + 999) / 1_000;
                    continue;
                }
            }
            let shift_us = segment_end.saturating_sub(item.start_us);
            if shift_us > 0 && shift_us <= DATE_CARD_CHAIN_SHIFT_LIMIT_US {
                item.start_us = segment_end;
                item.start_ms = segment_end / 1_000;
                item_end = segment_end.saturating_add(item.duration_us.max(0));
                item.end_ms = (item_end + 999) / 1_000;
                continue;
            }
            return false;
        }
    }
    true
}

fn windows_overlap(left_start: i64, left_end: i64, right_start: i64, right_end: i64) -> bool {
    left_start < right_end && right_start < left_end
}

fn is_background_template(template_id: &str) -> bool {
    matches!(
        template_id.trim().to_ascii_lowercase().as_str(),
        "background" | "video_background"
    )
}

/// Maps the `chain_camera` run knob to the certified camera-pan motion ids.
/// The values are a small, closed enum so an out-of-range value falls back to
/// the legacy handoff instead of producing an uncertified motion id.
fn chain_camera_direction(counts: &BTreeMap<String, i64>) -> Option<&'static str> {
    match counts.get("chain_camera").copied().unwrap_or(0) {
        1 => Some("image_group_camera_pan_right"),
        2 => Some("image_group_camera_pan_left"),
        3 => Some("image_group_camera_pan_down"),
        4 => Some("image_group_camera_pan_up"),
        _ => None,
    }
}

/// Stamps the chosen camera on sequential image chains. Text and mixed chains
/// keep their `fly_under_fade` handoff; cumulative chains keep each segment's
/// own motion because the settled-PNG composition has no group camera move.
fn apply_chain_camera(
    mut items: Vec<PlanItemV2>,
    camera: Option<&str>,
    cumulative: bool,
) -> Vec<PlanItemV2> {
    let Some(camera) = camera else {
        return items;
    };
    for item in &mut items {
        if item.kind != "image_chain" {
            continue;
        }
        if cumulative {
            // Cumulative chains preserve each image's own entrance motion and
            // use settled PNG backdrops; a run-level camera pan would replace
            // that motion and bypass the cumulative snapshot lowering. The
            // flag comes from the request, not from re-reading the serialized
            // params, so the two cannot disagree.
            continue;
        }
        if let Some(params) = item.params.as_mut().and_then(Value::as_object_mut) {
            params.insert("chain_camera".to_string(), json!(camera));
        }
    }
    items
}

/// Hard ceiling for one automatic chain. Ten overlays in a row is the
/// editorial limit: beyond it the sequence reads as a slideshow and no
/// group can fit a scene without pushing later segments past its end.
/// `chain_max_segments` lowers the bound, never raises it, and `1` (a value
/// that used to disable chaining silently) is floored to the two segments a
/// chain needs. `chain_disabled` is the only way to opt out.
pub(super) const MAX_CHAIN_SEGMENTS: usize = 10;
const MIN_CHAIN_SEGMENTS: usize = 2;

fn chain_config(counts: &BTreeMap<String, i64>) -> Option<(i64, usize, i64)> {
    if counts.get("chain_disabled").copied().unwrap_or(0) > 0 {
        return None;
    }
    let max_gap_us = if let Some(value) = counts.get("chain_gap_ms").copied().filter(|v| *v > 0) {
        // Go bounds the value before multiplying so a malformed oversized
        // configuration cannot overflow int64; saturate here for the same
        // fail-closed result instead of panicking or wrapping.
        value.saturating_mul(1000).min(5_000_000)
    } else if counts.get("chain_enabled").copied().unwrap_or(0) > 0 {
        5_000_000
    } else {
        return None;
    };
    let configured = counts
        .get("chain_max_segments")
        .copied()
        .filter(|value| *value > 0)
        .map_or(MAX_CHAIN_SEGMENTS, |value| value as usize);
    let max_segments = configured.clamp(MIN_CHAIN_SEGMENTS, MAX_CHAIN_SEGMENTS);
    // The handoff is the visible time between two segments. Zero is a valid
    // value (segments abut); negative input falls back to the legacy 400ms.
    let handoff_us = counts
        .get("chain_handoff_ms")
        .copied()
        .filter(|value| *value >= 0)
        .map_or(CHAIN_HANDOFF_US, |value| {
            value.saturating_mul(1000).min(2_000_000)
        });
    Some((max_gap_us, max_segments, handoff_us))
}

#[allow(clippy::too_many_arguments)]
fn coalesce_chain_subset(
    items: Vec<PlanItemV2>,
    max_gap_us: i64,
    max_segments: usize,
    handoff_us: i64,
    scene_ends: &BTreeMap<String, i64>,
    image_motions: &[String],
    seed: &str,
    capabilities: Option<&Catalog>,
    bullet_pins: &[EditorialBulletStyleV2],
    cumulative: bool,
) -> Vec<PlanItemV2> {
    let mut sorted = items;
    sorted.sort_by(|left, right| {
        left.window_us()
            .0
            .cmp(&right.window_us().0)
            .then_with(|| left.id.cmp(&right.id))
    });
    let mut out = Vec::with_capacity(sorted.len());
    let mut index = 0;
    let mut chain_index = 0;
    while index < sorted.len() {
        if !chainable(&sorted[index], capabilities, bullet_pins, cumulative) {
            out.push(sorted[index].clone());
            index += 1;
            continue;
        }
        let scene_id = sorted[index].scene_id.clone();
        let mut group = vec![sorted[index].clone()];
        let mut group_end = sorted[index].window_us().1;
        let mut next = index + 1;
        while next < sorted.len() && (max_segments == 0 || group.len() < max_segments) {
            let candidate = &sorted[next];
            if !chainable(candidate, capabilities, bullet_pins, cumulative)
                || candidate.scene_id != scene_id
            {
                break;
            }
            let gap = candidate.window_us().0.saturating_sub(group_end);
            let mut gap_limit = max_gap_us;
            if max_gap_us >= 5_000_000
                && is_image_backed_entity_card(group.last().expect("group"))
                && is_image_backed_entity_card(candidate)
            {
                gap_limit = gap_limit.max(7_500_000);
            }
            if gap > gap_limit {
                break;
            }
            group.push(candidate.clone());
            group_end = group_end.max(candidate.window_us().1);
            next += 1;
        }
        // A run whose adjacent segments are different overlay families keeps
        // each authored window and renders over the settled, blurred result of
        // the previous segment (the cumulative contract). Same-family runs keep
        // the sequential handoff.
        let automatic_backdrop = !cumulative && group_needs_settled_backdrop(&group);
        let group_cumulative = cumulative || automatic_backdrop;
        if automatic_backdrop {
            // The composition freezes the previous segment when the next one
            // starts, so its authored tail past that point is never rendered.
            trim_cumulative_overlaps(&mut group);
        }
        // A run that would spill past the scene end is not dropped: the
        // segments that fit are fused and the remainder stays standalone. The
        // old all-or-nothing guard discarded the whole chain when the last
        // segment overflowed by a few milliseconds, which is exactly how a
        // scene with three nearby entity images ended up with no chain.
        let fitted = cumulative::fit_group_to_scene_end(
            &group,
            scene_ends.get(&scene_id).copied(),
            handoff_us,
            group_cumulative,
        );
        if fitted < 2 {
            out.extend(group);
            index = next;
            continue;
        }
        out.push(fuse_chain(
            &group[..fitted],
            chain_index,
            handoff_us,
            image_motions,
            seed,
            group_cumulative,
        ));
        out.extend(group[fitted..].iter().cloned());
        chain_index += 1;
        index = next;
    }
    out
}

/// Only text, image and card items enter automatic coalescing. Maps are
/// deliberately absent: a map owns the full georeferenced canvas, pin timing
/// and LOD assets, so it must keep its standalone window. The wire contract
/// still accepts an explicitly authored `map_chain`; this compiler never
/// produces one.
fn chainable(
    item: &PlanItemV2,
    capabilities: Option<&Catalog>,
    bullet_pins: &[EditorialBulletStyleV2],
    cumulative: bool,
) -> bool {
    if item.params.as_ref().is_some_and(|params| {
        params.get("chart_card") == Some(&Value::Bool(true))
            || params.get("chart_bar") == Some(&Value::Bool(true))
    }) {
        return false;
    }
    if item
        .image_layers
        .as_ref()
        .is_some_and(|layers| layers.as_array().is_some_and(|layers| !layers.is_empty()))
        || !item.group_motion_id.trim().is_empty()
    {
        return false;
    }
    let family = chain_family_of(item);
    if family.is_empty() {
        return false;
    }
    if family == "image" && item.asset_refs.is_empty() {
        return false;
    }
    if item.sound_effect.is_some() || item.window_us().1 <= item.window_us().0 {
        return false;
    }
    if family == "text" {
        return text_motion_chainable(item, capabilities, bullet_pins, cumulative);
    }
    true
}

/// The catalog is the only authority. A motion it does not declare is not
/// admitted, whatever its id looks like: the old `short_phrase_` prefix
/// fallback is gone (ED-08). The presentation pass runs after coalescing and
/// applies bullet pins, so an empty id is judged against the pin it will
/// receive; no pin and no id is still a refusal.
fn text_motion_chainable(
    item: &PlanItemV2,
    capabilities: Option<&Catalog>,
    bullet_pins: &[EditorialBulletStyleV2],
    cumulative: bool,
) -> bool {
    let motion_id = if item.motion_id.trim().is_empty() {
        super::presentation::bullet_pin_motion(item.params.as_ref(), &item.scene_id, bullet_pins)
    } else {
        Some(item.motion_id.trim())
    };
    let motion = capabilities.and_then(|catalog| motion_id.and_then(|id| catalog.lookup(id)));
    if cumulative {
        // Cumulative segments keep independent canvases and authored
        // timings; they do not share the legacy chain choreography, but the
        // declared motion must still exist.
        return motion.is_some();
    }
    motion.is_some_and(|motion| motion.supports_chain && motion.supports_shared_canvas)
}

/// Whether a plain photo must join a chain because a different overlay family
/// follows or precedes it within the chain gap. This is the photo side of the
/// settled-backdrop transition: the next date/phrase is composed over this
/// image, so keeping it standalone would drop the image from the composition.
/// Photos whose only neighbours are other images keep the standalone run.
fn transition_image_neighbors(items: &[PlanItemV2], max_gap_us: i64) -> Vec<bool> {
    let mut bridging = vec![false; items.len()];
    for (index, item) in items.iter().enumerate() {
        if chain_family(&item.kind) != "image" || is_captioned_entity_image(item) {
            continue;
        }
        let (start, end) = item.window_us();
        if end <= start {
            continue;
        }
        let mut closest_before: Option<(i64, &PlanItemV2)> = None;
        let mut closest_after: Option<(i64, &PlanItemV2)> = None;
        for (other_index, other) in items.iter().enumerate() {
            if other_index == index
                || other.scene_id != item.scene_id
                || chain_family_of(other).is_empty()
                || is_chart_probe(other)
            {
                continue;
            }
            let (other_start, other_end) = other.window_us();
            if other_end <= other_start {
                continue;
            }
            // An overlapping overlay is already composed at the same beat.
            // It only pulls the photo into the run when it starts late enough
            // for the photo's settled frame to become its backdrop.
            if other_start < end && start < other_end {
                if chain_family_of(other) != "image"
                    && other_start.saturating_sub(start) >= SETTLED_BACKDROP_MIN_LEAD_US
                {
                    bridging[index] = true;
                    break;
                }
                continue;
            }
            if other_end <= start && start - other_end <= max_gap_us {
                let distance = start - other_end;
                if closest_before.is_none_or(|(best, _)| distance < best) {
                    closest_before = Some((distance, other));
                }
            } else if other_start >= end && other_start - end <= max_gap_us {
                let distance = other_start - end;
                if closest_after.is_none_or(|(best, _)| distance < best) {
                    closest_after = Some((distance, other));
                }
            }
        }
        if !bridging[index] {
            for (_, neighbor) in [closest_before, closest_after].into_iter().flatten() {
                if chain_family_of(neighbor) != "image" {
                    bridging[index] = true;
                    break;
                }
            }
        }
    }
    bridging
}

/// A chart card is never chainable (its own geometry owns the frame), so a
/// photo next to one must not be dragged into a chain run by it.
fn is_chart_probe(item: &PlanItemV2) -> bool {
    item.params.as_ref().is_some_and(|params| {
        params.get("chart_card") == Some(&Value::Bool(true))
            || params.get("chart_bar") == Some(&Value::Bool(true))
    })
}

/// A run needs the settled-backdrop composition when two adjacent segments are
/// different overlay families. An entity card and the verified portrait Go
/// promotes it into are the same editorial object, so they keep the legacy
/// sequential choreography. Overlapping authored windows are allowed as long
/// as the next segment starts after the previous one had time to settle: the
/// capture is the prefix just before that start, so the incoming overlay can
/// never leak into the backdrop.
fn group_needs_settled_backdrop(group: &[PlanItemV2]) -> bool {
    let mut transition = false;
    for pair in group.windows(2) {
        let (left_start, _) = pair[0].window_us();
        let (right_start, _) = pair[1].window_us();
        if right_start.saturating_sub(left_start) < SETTLED_BACKDROP_MIN_LEAD_US {
            return false;
        }
        if chain_family_of(&pair[0]) != chain_family_of(&pair[1])
            && !same_editorial_object(&pair[0], &pair[1])
        {
            transition = true;
        }
    }
    transition
}

/// Cumulative composition freezes a segment at the next one's start and shows
/// that prefix as a snapshot, so the authored tail past that point would never
/// be rendered anyway. Trimming the window makes the plan agree with what the
/// renderer shows and keeps the settled capture before the incoming overlay.
fn trim_cumulative_overlaps(group: &mut [PlanItemV2]) {
    for index in 0..group.len().saturating_sub(1) {
        let (start, end) = group[index].window_us();
        let next_start = group[index + 1].window_us().0;
        if end <= next_start || next_start <= start {
            continue;
        }
        group[index].duration_us = next_start - start;
        group[index].end_ms = (next_start + 999) / 1000;
    }
}

/// A pending entity card and the verified portrait it becomes share one
/// `entity_id`: they are two stages of the same overlay, not a transition
/// between two overlays.
fn same_editorial_object(left: &PlanItemV2, right: &PlanItemV2) -> bool {
    let id = left.entity_id.trim();
    !id.is_empty() && id == right.entity_id.trim()
}

/// Automatic chain families. `map` is intentionally not a family: maps stay
/// standalone and `map_chain` is accepted only as an explicitly authored wire
/// item, never emitted by the Rust compiler.
/// A captioned entity card is the one image family that chains automatically:
/// its caption is anchored below its own portrait and its viewport is pinned
/// by `assign_entity_media`, so a sequence cannot collapse into a deck.
fn is_captioned_entity_image(item: &PlanItemV2) -> bool {
    item.kind.trim() == "entity_image"
        && !item.entity_caption.trim().is_empty()
        && !item.asset_refs.is_empty()
}

pub(super) fn chain_family(kind: &str) -> &'static str {
    match kind.trim().to_ascii_lowercase().as_str() {
        "text_phrase" | "important_word" | "keyword" | "quote" | "brand_text" | "brand-text"
        | "number" => "text",
        "timeline_date" => "card",
        "image" | "entity_image" | "product" | "logo" => "image",
        "entity_card" | "organization" | "location" | "concept" | "lower_third" => "card",
        _ => "",
    }
}

/// The chain family of a concrete item. The producer emits a timeline date as
/// `kind: "number"` with `template_id: TIMELINE_DATE_CARD`, so the kind alone
/// would file it under "text" and let a date join a phrase chain. The template
/// is the discriminator: a bare `number` is a metric (text family), a
/// `TIMELINE_DATE_CARD` is a card and fuses with the same preferred hold and
/// handoff as every other card segment.
///
/// `chain_family` stays the pure kind mapping used by the attachment owner
/// check, which must never treat a date as a card to hang a value from.
pub(super) fn chain_family_of(item: &PlanItemV2) -> &'static str {
    if item.template_id.trim() == crate::editorial_plan_v2::TEMPLATE_TIMELINE_DATE_CARD {
        return "card";
    }
    chain_family(&item.kind)
}

/// Mirrors `projectedChainEndUS`: the first segment keeps the group start,
/// later segments follow after the handoff gap, and card segments get the same
/// 2.5s minimum hold as the fused output.
#[cfg(test)]
pub(super) fn projected_chain_end_us(group: &[PlanItemV2], handoff_us: i64) -> i64 {
    let Some(first) = group.first() else {
        return 0;
    };
    let start = group
        .iter()
        .map(|item| item.window_us().0)
        .min()
        .unwrap_or_else(|| first.window_us().0);
    let mut cursor = start;
    for (index, item) in group.iter().enumerate() {
        let (item_start, item_end) = item.window_us();
        let mut duration = item_end.saturating_sub(item_start);
        if chain_family_of(item) != "text" && duration < PREFERRED_CHAIN_HOLD_US {
            duration = PREFERRED_CHAIN_HOLD_US;
        }
        if index > 0 {
            cursor = cursor.saturating_add(handoff_us);
        }
        cursor = cursor.saturating_add(duration);
    }
    cursor
}

mod fuse;

pub(crate) use fuse::fuse_chain;

#[cfg(test)]
mod segment_contract_tests;
