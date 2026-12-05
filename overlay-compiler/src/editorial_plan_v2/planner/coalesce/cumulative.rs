//! Cumulative chain mode: keep each source window as authored instead of
//! re-laying the segments after one handoff. The opt-in is a separate mode,
//! not a flag threaded through every branch of the sequential fusion.

use std::collections::BTreeMap;

use serde_json::{json, Map, Value};

use super::*;

/// Input knob: a non-zero count enables the cumulative pass. The key lives on
/// the same run-level map as the other chain knobs.
pub(super) const CHAIN_MODE_CUMULATIVE_KNOB: &str = "chain_mode_cumulative";
/// Emitted contract: the mode name and the settled-backdrop policy. The
/// operations note and the producer both read these constants.
pub(super) const CHAIN_MODE_KEY: &str = "chain_mode";
pub(super) const CHAIN_MODE_VALUE: &str = "cumulative";
pub(super) const CHAIN_BACKGROUND_KEY: &str = "chain_background";
pub(super) const CHAIN_BACKGROUND_VALUE: &str = "previous_settled_png_blurred";
pub(super) const CHAIN_BACKGROUND_BLUR_PX_KEY: &str = "chain_background_blur_px";
pub(super) const CHAIN_BACKGROUND_BLUR_PX: i64 = 12;

/// Reads the opt-in once. Missing, zero and negative values all keep the
/// sequential contract; the pass itself still needs `chain_config` to enable
/// chaining.
pub(super) fn cumulative_enabled(counts: &BTreeMap<String, i64>) -> bool {
    counts
        .get(CHAIN_MODE_CUMULATIVE_KNOB)
        .copied()
        .unwrap_or_default()
        > 0
}

/// Number of leading segments to fuse. The sequential mode bounds the
/// projected end; cumulative mode only keeps whole authored windows.
pub(super) fn fit_group_to_scene_end(
    group: &[PlanItemV2],
    scene_end: Option<i64>,
    handoff_us: i64,
    cumulative: bool,
) -> usize {
    if cumulative {
        fit_cumulative_group_to_scene_end(group, scene_end)
    } else {
        fit_sequential_group_to_scene_end(group, scene_end, handoff_us)
    }
}

/// Number of leading segments of `group` whose projected chain window starts
/// before the scene end. The chain keeps the first segment's start and the
/// configured handoff, so a later item's own start is not a bound. The last
/// included segment may overrun the end: `clip_items_to_scene_bounds`
/// shortens it (item and segment) to the scene window afterwards.
fn fit_sequential_group_to_scene_end(
    group: &[PlanItemV2],
    scene_end: Option<i64>,
    handoff_us: i64,
) -> usize {
    let Some(end) = scene_end.filter(|end| *end > 0) else {
        return group.len();
    };
    let mut cursor = group
        .first()
        .map(|item| {
            group
                .iter()
                .map(|item| item.window_us().0)
                .min()
                .unwrap_or_else(|| item.window_us().0)
        })
        .unwrap_or(0);
    let mut fitted = 0;
    for (index, item) in group.iter().enumerate() {
        let (item_start, item_end) = item.window_us();
        let mut duration = item_end.saturating_sub(item_start);
        if chain_family(&item.kind) != "text" && duration < PREFERRED_CHAIN_HOLD_US {
            duration = PREFERRED_CHAIN_HOLD_US;
        }
        let segment_start = if index == 0 {
            item_start
        } else {
            cursor.saturating_add(handoff_us)
        };
        // Include a segment only when its own readable window fits before
        // the scene end. A later clamp cannot invent the missing time.
        if segment_start.saturating_add(MIN_CHAIN_SEGMENT_US) > end {
            break;
        }
        fitted = index + 1;
        cursor = segment_start.saturating_add(duration);
    }
    fitted
}

fn fit_cumulative_group_to_scene_end(group: &[PlanItemV2], scene_end: Option<i64>) -> usize {
    let Some(end) = scene_end.filter(|end| *end > 0) else {
        return group.len();
    };
    group
        .iter()
        .take_while(|item| item.window_us().1 <= end)
        .count()
}

/// The first segment keeps the group start; later sequential segments follow
/// the handoff, while cumulative segments keep their own source start.
pub(super) fn segment_start(
    cumulative: bool,
    index: usize,
    item_start: i64,
    cursor_us: i64,
    handoff_us: i64,
) -> i64 {
    if cumulative || index == 0 {
        item_start
    } else {
        cursor_us.saturating_add(handoff_us)
    }
}

/// Cumulative segments keep their authored duration; the sequential mode
/// keeps the preferred hold it just applied.
pub(super) fn segment_duration(
    cumulative: bool,
    item_start: i64,
    item_end: i64,
    duration_us: i64,
) -> i64 {
    if cumulative {
        item_end.saturating_sub(item_start)
    } else {
        duration_us
    }
}

/// The fused end is the last sequential cursor or, cumulatively, the last
/// authored segment end.
pub(super) fn projected_end(cumulative: bool, chain_end_us: i64, cursor_us: i64) -> i64 {
    if cumulative {
        chain_end_us
    } else {
        cursor_us
    }
}

pub(super) fn insert_params(params: &mut Map<String, Value>, handoff_us: i64, cumulative: bool) {
    // Cumulative segments already carry their authored gaps in
    // `chain_segments[].start_us`; a uniform handoff would be applied twice.
    let gap_us = if cumulative { 0 } else { handoff_us };
    params.insert("chain_gap_us".to_string(), json!(gap_us));
    if !cumulative {
        return;
    }
    params.insert(CHAIN_MODE_KEY.to_string(), json!(CHAIN_MODE_VALUE));
    params.insert(
        CHAIN_BACKGROUND_KEY.to_string(),
        json!(CHAIN_BACKGROUND_VALUE),
    );
    params.insert(
        CHAIN_BACKGROUND_BLUR_PX_KEY.to_string(),
        json!(CHAIN_BACKGROUND_BLUR_PX),
    );
    params.insert("chain_cross_group".to_string(), json!(true));
    params.insert("chain_preserve_timing".to_string(), json!(true));
    params.insert("chain_preserve_motion".to_string(), json!(true));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The operations note is the consumer-facing copy of this contract. A
    /// rename in the producer must move the document in the same change; this
    /// test is the missing link between the two.
    #[test]
    fn the_operations_note_matches_the_emitted_contract_values() {
        let doc = include_str!("../../../../../docs/operations/editorial-chains.md");
        for value in [
            CHAIN_MODE_KEY,
            CHAIN_MODE_VALUE,
            CHAIN_BACKGROUND_KEY,
            CHAIN_BACKGROUND_VALUE,
            CHAIN_BACKGROUND_BLUR_PX_KEY,
        ] {
            assert!(
                doc.contains(value),
                "editorial-chains.md is missing {value:?} emitted by the planner"
            );
        }
        assert!(
            doc.contains(&CHAIN_BACKGROUND_BLUR_PX.to_string()),
            "editorial-chains.md is missing the emitted blur radius"
        );
    }

    #[test]
    fn only_a_positive_knob_enables_cumulative() {
        let mut counts = BTreeMap::new();
        assert!(!cumulative_enabled(&counts));
        counts.insert(CHAIN_MODE_CUMULATIVE_KNOB.to_string(), 0);
        assert!(!cumulative_enabled(&counts));
        counts.insert(CHAIN_MODE_CUMULATIVE_KNOB.to_string(), -1);
        assert!(!cumulative_enabled(&counts));
        counts.insert(CHAIN_MODE_CUMULATIVE_KNOB.to_string(), 1);
        assert!(cumulative_enabled(&counts));
    }
}
