//! Chain coalescing: caption/entity-card fusion and the camera chain
//! segments. The fused item is one plan item, not a post-plan patch.

use std::collections::BTreeSet;

use super::*;

mod cumulative;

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

/// Ports `CoalesceChainedOverlaysWithSceneEnds`: nearby, same-scene overlays
/// fuse into one sequential chain only after admission. Captioned entity cards
/// are image-backed and fuse as one image_chain; plain photos stay standalone
/// so a text card never interrupts a slideshow.
pub(super) fn coalesce_chained_overlays(
    items: Vec<PlanItemV2>,
    request: &EditorialPlanV2Request,
    scene_ends: &BTreeMap<String, i64>,
) -> Vec<PlanItemV2> {
    let Some((max_gap_us, max_segments, handoff_us)) =
        chain_config(&request.canvas.animation_counts)
    else {
        return items;
    };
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
    if items.len() < 2 {
        return items;
    }
    let has_images = items.iter().any(|item| chain_family(&item.kind) == "image");
    if has_images {
        let mut standalone_images = Vec::new();
        let mut others = Vec::new();
        for item in items {
            if !cumulative
                && chain_family(&item.kind) == "image"
                && !is_captioned_entity_image(&item)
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
        return apply_chain_camera(out, chain_camera, cumulative);
    }
    apply_chain_camera(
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
    )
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

pub(super) fn resolve_chain_overlaps_with_scene_ends(
    items: Vec<PlanItemV2>,
    scene_ends: &BTreeMap<String, i64>,
) -> Vec<PlanItemV2> {
    let mut items = items;
    let mut chains: Vec<(usize, i64, i64)> = items
        .iter()
        .enumerate()
        .filter_map(|(index, item)| {
            let (start, end) = item.window_us();
            (is_chain_kind(&item.kind) && end > start).then_some((index, start, end))
        })
        .collect();
    if chains.is_empty() {
        return items;
    }
    chains.sort_by_key(|(_, start, end)| (*start, *end));
    let mut kept_windows: Vec<(i64, i64)> = Vec::with_capacity(chains.len());
    let mut dropped: BTreeSet<usize> = BTreeSet::new();
    for (index, start, end) in chains {
        if kept_windows
            .iter()
            .any(|(kept_start, kept_end)| windows_overlap(start, end, *kept_start, *kept_end))
        {
            dropped.insert(index);
            continue;
        }
        kept_windows.push((start, end));
    }
    let reserved_chains: Vec<ReservedChain> = items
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
        .collect();
    fit_resolved_maps_after_chains(&mut items, &reserved_chains, scene_ends);
    // A map that cannot be moved out of a chain segment wins: maps are the
    // georeferenced, category-certified layer, while a chain is an optional
    // grouping. Drop the whole conflicted chain (the validator would reject
    // the plan otherwise) and let the map keep its window.
    let map_conflicted_chains: BTreeSet<usize> = items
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
        .collect();
    dropped.extend(map_conflicted_chains);
    // Only surviving chains own timeline windows. A provisional chain that
    // loses to an earlier chain or to a resolved map must not push or suppress
    // a date card.
    let chain_segments: Vec<(String, Vec<(i64, i64)>)> = items
        .iter()
        .enumerate()
        .filter(|(index, item)| is_chain_kind(&item.kind) && !dropped.contains(index))
        .map(|(_, item)| (item.scene_id.clone(), visible_chain_windows(item)))
        .collect();
    let reserved_chain_windows: Vec<(String, i64, i64)> = items
        .iter()
        .enumerate()
        .filter(|(index, item)| is_chain_kind(&item.kind) && !dropped.contains(index))
        .map(|(_, item)| {
            let (start, end) = item.window_us();
            (item.scene_id.clone(), start, end)
        })
        .collect();
    let occupied_non_chain_windows: Vec<(String, String, i64, i64)> = items
        .iter()
        .filter(|item| !is_chain_kind(&item.kind) && !is_background_template(&item.template_id))
        .map(|item| {
            let (start, end) = item.window_us();
            (item.id.clone(), item.scene_id.clone(), start, end)
        })
        .collect();
    let mut scene_bounds = std::collections::HashMap::<String, (i64, i64)>::new();
    for item in &items {
        let (start, end) = item.window_us();
        if end <= start {
            continue;
        }
        scene_bounds
            .entry(item.scene_id.clone())
            .and_modify(|bounds| {
                bounds.0 = bounds.0.min(start);
                bounds.1 = bounds.1.max(end);
            })
            .or_insert((start, end));
    }
    for item in &mut items {
        if is_plain_scene_image(item)
            && !fit_image_between_chain_segments(
                item,
                &chain_segments,
                &reserved_chain_windows,
                &occupied_non_chain_windows,
                scene_bounds.get(&item.scene_id).copied(),
            )
        {
            item.duration_us = 0;
            continue;
        }
        if !is_timeline_date_card(item) {
            continue;
        }
        if !fit_date_card_between_chain_segments(item, &chain_segments) {
            item.duration_us = 0;
        }
    }
    items
        .into_iter()
        .enumerate()
        .filter(|(index, item)| {
            if is_timeline_date_card(item) && item.duration_us <= 0 {
                return false;
            }
            if dropped.contains(index) {
                return false;
            }
            if is_chain_kind(&item.kind) || is_background_template(&item.template_id) {
                return true;
            }
            if is_resolved_map(item) {
                return true;
            }
            let (start, end) = item.window_us();
            if is_timeline_date_card(item) {
                return !chain_segments.iter().any(|(scene_id, segments)| {
                    scene_id == &item.scene_id
                        && segments.iter().any(|(segment_start, segment_end)| {
                            windows_overlap(start, end, *segment_start, *segment_end)
                        })
                });
            }
            if is_plain_scene_image(item) {
                return item.duration_us > 0
                    && !chain_segments.iter().any(|(scene_id, segments)| {
                        scene_id == &item.scene_id
                            && segments.iter().any(|(segment_start, segment_end)| {
                                windows_overlap(start, end, *segment_start, *segment_end)
                            })
                    });
            }
            !kept_windows.iter().any(|(chain_start, chain_end)| {
                windows_overlap(start, end, *chain_start, *chain_end)
            })
        })
        .map(|(_, item)| item)
        .collect()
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

struct ReservedChain {
    scene_id: String,
    start_us: i64,
    end_us: i64,
    occupied: Vec<(i64, i64)>,
}

fn map_window_fits(
    items: &[PlanItemV2],
    index: usize,
    scene_id: &str,
    chains: &[ReservedChain],
    candidate_start: i64,
    duration: i64,
    scene_start: i64,
    scene_end: i64,
) -> bool {
    let candidate_end = candidate_start.saturating_add(duration);
    candidate_start >= scene_start
        && candidate_end <= scene_end
        && !chains.iter().any(|chain| {
            chain.scene_id == scene_id
                && chain.occupied.iter().any(|(occupied_start, occupied_end)| {
                    windows_overlap(
                        candidate_start,
                        candidate_end,
                        *occupied_start,
                        *occupied_end,
                    )
                })
        })
        && !items.iter().enumerate().any(|(other_index, other)| {
            other_index != index
                && is_resolved_map(other)
                && other.scene_id == scene_id
                && windows_overlap(
                    candidate_start,
                    candidate_end,
                    other.window_us().0,
                    other.window_us().1,
                )
        })
}

fn fit_resolved_maps_after_chains(
    items: &mut [PlanItemV2],
    chains: &[ReservedChain],
    scene_ends: &BTreeMap<String, i64>,
) {
    let scene_starts: std::collections::HashMap<String, i64> = items
        .iter()
        .filter(|item| item.window_us().1 > item.window_us().0)
        .fold(std::collections::HashMap::new(), |mut starts, item| {
            let start = item.window_us().0;
            starts
                .entry(item.scene_id.clone())
                .and_modify(|current| *current = (*current).min(start))
                .or_insert(start);
            starts
        });
    let inferred_scene_ends: std::collections::HashMap<String, i64> = items
        .iter()
        .filter(|item| item.window_us().1 > item.window_us().0)
        .fold(std::collections::HashMap::new(), |mut ends, item| {
            let end = item.window_us().1;
            ends.entry(item.scene_id.clone())
                .and_modify(|current| *current = (*current).max(end))
                .or_insert(end);
            ends
        });

    for index in 0..items.len() {
        if !is_resolved_map(&items[index]) {
            continue;
        }
        let (start, end) = items[index].window_us();
        if end <= start {
            continue;
        }
        let duration = end.saturating_sub(start);
        let scene_id = items[index].scene_id.clone();
        let overlaps_container = chains.iter().any(|chain| {
            chain.scene_id == scene_id && windows_overlap(start, end, chain.start_us, chain.end_us)
        });
        if !overlaps_container {
            continue;
        }
        let scene_start = scene_starts.get(&scene_id).copied().unwrap_or(0);
        let scene_end = scene_ends
            .get(&scene_id)
            .copied()
            .or_else(|| inferred_scene_ends.get(&scene_id).copied())
            .unwrap_or(end);
        if map_window_fits(
            items,
            index,
            &scene_id,
            chains,
            start,
            duration,
            scene_start,
            scene_end,
        ) {
            continue;
        }
        // A map already inside a chain window in an authored pause needs no
        // move; one that lands on a segment searches the authored pauses and
        // the free space around the chain, nearest to its editorial position.
        let mut ordered: Vec<i64> = Vec::new();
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
        let mut candidates: Vec<i64> = Vec::new();
        let mut cursor = scene_start;
        for (blocked_start, blocked_end) in blocked {
            if blocked_start > cursor {
                candidates.push(cursor);
            }
            cursor = cursor.max(blocked_end);
            if cursor >= scene_end {
                break;
            }
        }
        if cursor < scene_end {
            candidates.push(cursor);
        }
        candidates.sort_by_key(|candidate| candidate.saturating_sub(start).abs());
        candidates.dedup();
        ordered.extend(candidates);
        let target = ordered.into_iter().find(|candidate| {
            map_window_fits(
                items,
                index,
                &scene_id,
                chains,
                *candidate,
                duration,
                scene_start,
                scene_end,
            )
        });
        let Some(target) = target else {
            continue;
        };
        items[index].start_us = target;
        items[index].duration_us = duration;
        items[index].start_ms = target / 1_000;
        items[index].end_ms = (target.saturating_add(duration) + 999) / 1_000;
    }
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
        // A run that would spill past the scene end is not dropped: the
        // segments that fit are fused and the remainder stays standalone. The
        // old all-or-nothing guard discarded the whole chain when the last
        // segment overflowed by a few milliseconds, which is exactly how a
        // scene with three nearby entity images ended up with no chain.
        let fitted = cumulative::fit_group_to_scene_end(
            &group,
            scene_ends.get(&scene_id).copied(),
            handoff_us,
            cumulative,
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
            cumulative,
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
    if !cumulative
        && item.template_id.trim() == crate::editorial_plan_v2::TEMPLATE_TIMELINE_DATE_CARD
    {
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
    let family = chain_family(&item.kind);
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
        if chain_family(&item.kind) != "text" && duration < PREFERRED_CHAIN_HOLD_US {
            duration = PREFERRED_CHAIN_HOLD_US;
        }
        if index > 0 {
            cursor = cursor.saturating_add(handoff_us);
        }
        cursor = cursor.saturating_add(duration);
    }
    cursor
}

/// One segment of a chain container: the typed producer side of the
/// `chain_segments` wire shared with PipelineGen's `capmodel.ChainSegment` and
/// RenderingGen's `chainSegment` mirror. The serialized key set IS the
/// contract — every key below appears in the canonical list pinned by
/// `chain_segment_wire_keys_are_the_documented_contract`.
///
/// `is_blank` reproduces the former `insert_non_empty` helper exactly (a
/// whitespace-only value was never emitted), and every optional payload keeps
/// `skip_serializing_if`, so a plan whose chain carries the same content still
/// serializes to the same JSON as before this struct existed.
#[derive(Debug, Clone, serde::Serialize)]
struct ChainSegment {
    #[serde(skip_serializing_if = "is_blank")]
    text: String,
    #[serde(skip_serializing_if = "is_blank")]
    group_id: String,
    #[serde(skip_serializing_if = "is_blank")]
    subgroup_id: String,
    #[serde(skip_serializing_if = "is_blank")]
    motion_id: String,
    #[serde(skip_serializing_if = "is_blank")]
    preset_id: String,
    #[serde(skip_serializing_if = "is_blank")]
    image_preset_id: String,
    #[serde(skip_serializing_if = "is_blank")]
    template_id: String,
    #[serde(skip_serializing_if = "is_blank")]
    kind: String,
    #[serde(skip_serializing_if = "is_blank")]
    entity_id: String,
    #[serde(skip_serializing_if = "is_blank")]
    entity_caption: String,
    #[serde(skip_serializing_if = "is_blank")]
    caption_motion_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    caption_motion_params: Option<Value>,
    #[serde(skip_serializing_if = "is_blank")]
    caption_font_family: String,
    #[serde(skip_serializing_if = "is_blank")]
    caption_layout: String,
    #[serde(skip_serializing_if = "is_blank")]
    caption_color: String,
    #[serde(skip_serializing_if = "is_blank")]
    entity_style_id: String,
    start_us: i64,
    duration_us: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    motion_params: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    asset_id: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    assets: Vec<AssetRefV2>,
    #[serde(skip_serializing_if = "Option::is_none")]
    image_layers: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    frame: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    params: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    style: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    map: Option<Value>,
}

fn is_blank(value: &str) -> bool {
    value.trim().is_empty()
}

/// Builds one chain container exactly like the former Go `model.fuseChain`:
/// segments are laid
/// out sequentially with the configured handoff, card segments keep a 2.5s minimum
/// hold, and every segment keeps its own text, motion, caption, assets and
/// opaque metadata. The container carries no preset/motion of its own.
fn fuse_chain(
    group: &[PlanItemV2],
    chain_index: u64,
    handoff_us: i64,
    image_motions: &[String],
    seed: &str,
    cumulative: bool,
) -> PlanItemV2 {
    let first = &group[0];
    let start_us = group
        .iter()
        .map(|item| item.window_us().0)
        .min()
        .unwrap_or(0);
    let mut families = BTreeSet::new();
    for item in group {
        families.insert(chain_family(&item.kind));
    }
    let family = if families.len() == 1 {
        families.iter().next().copied().unwrap_or("mixed")
    } else {
        "mixed"
    };
    let (kind, template) = match family {
        "text" => ("phrase_chain", "PHRASE_CHAIN"),
        "image" => ("image_chain", "IMAGE_CHAIN"),
        _ => ("mixed_chain", "MIXED_CHAIN"),
    };
    let mut cursor_us = start_us;
    let mut chain_end_us = start_us;
    let mut segments: Vec<Value> = Vec::with_capacity(group.len());
    let mut motions: Vec<Value> = Vec::with_capacity(group.len());
    let mut assets: Vec<AssetRefV2> = Vec::new();
    let mut seen_assets: BTreeSet<String> = BTreeSet::new();
    let mut recap_count = 0_i64;
    for (index, item) in group.iter().enumerate() {
        let (item_start, item_end) = item.window_us();
        let mut duration_us = item_end.saturating_sub(item_start);
        if chain_family(&item.kind) != "text" && duration_us < PREFERRED_CHAIN_HOLD_US {
            duration_us = PREFERRED_CHAIN_HOLD_US;
        }
        let segment_start_us =
            cumulative::segment_start(cumulative, index, item_start, cursor_us, handoff_us);
        // Every image segment needs an entrance from the run's certified image
        // pool, never a hardcoded id (ANIMRAND-04); an empty pool stays empty
        // and the seal rejects the segment rather than hide a broken catalog.
        let motion_id = if item.motion_id.trim().is_empty() && chain_family(&item.kind) == "image" {
            let pool: Vec<&str> = image_motions.iter().map(String::as_str).collect();
            seeded_preset(seed, &item.scene_id, &item.id, "chain_image", &pool).unwrap_or_default()
        } else {
            item.motion_id.clone()
        };
        duration_us = cumulative::segment_duration(cumulative, item_start, item_end, duration_us);
        let segment = ChainSegment {
            text: item.text.clone(),
            group_id: item.group_id.clone(),
            subgroup_id: item.subgroup_id.clone(),
            motion_id: motion_id.clone(),
            preset_id: item.preset_id.clone(),
            image_preset_id: item.image_preset_id.clone(),
            template_id: item.template_id.clone(),
            kind: item.kind.clone(),
            entity_id: item.entity_id.clone(),
            entity_caption: item.entity_caption.clone(),
            caption_motion_id: item.caption_motion_id.clone(),
            caption_motion_params: item.caption_motion_params.clone(),
            caption_font_family: item.caption_font_family.clone(),
            caption_layout: item.caption_layout.clone(),
            caption_color: item.caption_color.clone(),
            entity_style_id: item.entity_style_id.clone(),
            start_us: segment_start_us,
            duration_us,
            motion_params: item.motion_params.clone(),
            asset_id: item.asset_refs.first().map(|asset| asset.asset_id.clone()),
            assets: item.asset_refs.clone(),
            image_layers: item.image_layers.clone(),
            frame: item.frame.clone(),
            params: item.params.clone(),
            style: item.style.clone(),
            map: item.map.clone(),
        };
        if item
            .params
            .as_ref()
            .and_then(|params| params.get("recap"))
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            recap_count += 1;
        }
        segments.push(serde_json::to_value(&segment).expect("chain segment serializes"));
        motions.push(json!(motion_id));
        cursor_us = segment_start_us.saturating_add(duration_us);
        chain_end_us = chain_end_us.max(cumulative::projected_end(cumulative, item_end, cursor_us));
        for asset in &item.asset_refs {
            if asset.asset_id.trim().is_empty() || !seen_assets.insert(asset.asset_id.clone()) {
                continue;
            }
            assets.push(asset.clone());
        }
    }
    let mut params = serde_json::Map::new();
    if recap_count > 0 {
        params.insert("recap_count".to_string(), json!(recap_count));
    }
    params.insert("chain_segments".to_string(), Value::Array(segments));
    params.insert("chain_motions".to_string(), Value::Array(motions));
    params.insert("chain_count".to_string(), json!(group.len()));
    params.insert("chain_camera".to_string(), json!("fly_under_fade"));
    cumulative::insert_params(&mut params, handoff_us, cumulative);
    let legacy_text = if first.text.trim().is_empty() {
        group
            .iter()
            .map(|item| item.text.as_str())
            .find(|text| !text.trim().is_empty())
            .unwrap_or("")
            .to_string()
    } else {
        first.text.clone()
    };
    PlanItemV2 {
        id: if first.scene_id.trim().is_empty() {
            format!("chain-{family}:{chain_index}")
        } else {
            format!("{}:chain-{family}:{chain_index}", first.scene_id.trim())
        },
        scene_id: first.scene_id.clone(),
        kind: kind.to_string(),
        template_id: template.to_string(),
        text: legacy_text,
        start_ms: start_us / 1000,
        end_ms: (cumulative::projected_end(cumulative, chain_end_us, cursor_us) + 999) / 1000,
        start_us,
        duration_us: cumulative::projected_end(cumulative, chain_end_us, cursor_us)
            .saturating_sub(start_us),
        asset_refs: assets,
        params: Some(Value::Object(params)),
        ..PlanItemV2::default()
    }
}

#[cfg(test)]
mod segment_contract_tests;
