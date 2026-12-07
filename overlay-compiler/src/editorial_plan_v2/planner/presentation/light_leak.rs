//! Light-leak inserts: one short leak at every real clip start and at each
//! overlay entrance/exit. Timing and identity only, no presentation styling.

use super::*;
use crate::editorial_plan_v2::generated_media_constants::LIGHT_LEAK_MAX_DURATION_US;
use crate::ClipV2;

/// The light-leak entrance comes from the request's certified pool; the
/// planner keeps no second copy of the twelve ids (ANIMRAND-08).
fn light_leak_motion(seed: &str, target_id: &str, pool: &[String]) -> String {
    let candidates: Vec<&str> = pool.iter().map(String::as_str).collect();
    seeded_preset(seed, target_id, target_id, "light_leak", &candidates).unwrap_or_default()
}

fn short_hash(value: &str) -> String {
    let digest = Sha256::digest(value.as_bytes());
    digest[..8]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

pub(crate) fn append_light_leak_items(
    request: &EditorialPlanV2Request,
    mut items: Vec<PlanItemV2>,
) -> Vec<PlanItemV2> {
    let seed = creative_seed(request);
    let seal_duration = request
        .seal
        .as_ref()
        .map(|seal| seal.audio_duration_us)
        .unwrap_or(0);
    if request.canvas.light_leak_on_clip_start {
        let leaks = clip_start_leaks(request, &seed, seal_duration);
        items.extend(leaks);
    }
    if request.canvas.light_leak_on_overlay_start {
        let leaks = overlay_start_leaks(request, &items, &seed);
        items.extend(leaks);
    }
    if request.canvas.light_leak_on_overlay_end {
        let leaks = overlay_end_leaks(request, &items, &seed);
        items.extend(leaks);
    }
    items
}

/// The shared builder: identity, grouping and certified entrance motion of one
/// leak, so the three passes cannot drift apart.
fn leak_item(
    request: &EditorialPlanV2Request,
    scene: &SceneV2,
    id: String,
    group_id: String,
    start_us: i64,
    duration_us: i64,
    seed: &str,
) -> PlanItemV2 {
    let mut item = scene_item(
        id.clone(),
        scene,
        "light_leak",
        "LIGHT_LEAK",
        start_us,
        duration_us,
        String::new(),
    );
    item.group_id = group_id;
    item.subgroup_id = id.clone();
    item.motion_id = light_leak_motion(seed, &id, &request.canvas.light_leak_motions);
    mark_motion_origin(&mut item, ORIGIN_AUTO);
    item
}

/// One short leak at every real video clip start; freeze tails get none.
fn clip_start_leaks(
    request: &EditorialPlanV2Request,
    seed: &str,
    seal_duration: i64,
) -> Vec<PlanItemV2> {
    let mut leaks = Vec::new();
    for clip in &request.clips {
        if !clip_wants_leak(clip, seal_duration) {
            continue;
        }
        let Some(scene) = request
            .scenes
            .iter()
            .find(|scene| scene.id == clip.scene_id)
        else {
            continue;
        };
        let Some((start_us, duration)) = clip_leak_window(clip, seal_duration) else {
            continue;
        };
        let id = format!(
            "light-leak-clip-{}",
            short_hash(&format!(
                "{}\0{}\0{}",
                clip.scene_id, clip.index, clip.asset_id
            ))
        );
        let group_id = scene.id.clone();
        leaks.push(leak_item(
            request, scene, id, group_id, start_us, duration, seed,
        ));
    }
    leaks
}

/// A clip earns a leak only when it really plays: no freeze tail, a real asset,
/// a positive duration inside the sealed audio.
fn clip_wants_leak(clip: &ClipV2, seal_duration: i64) -> bool {
    !clip.freeze
        && !clip.asset_id.trim().is_empty()
        && clip.duration_us > 0
        && clip.start_us >= 0
        && (seal_duration <= 0 || clip.start_us < seal_duration)
}

/// Half the leak covers the outgoing clip and half the incoming one, without
/// moving any spoken frame (lip-sync is untouched); the seal truncates it.
fn clip_leak_window(clip: &ClipV2, seal_duration: i64) -> Option<(i64, i64)> {
    let mut duration = clip.duration_us.min(LIGHT_LEAK_MAX_DURATION_US);
    let start_us = (clip.start_us - duration / 2).max(0);
    if seal_duration > 0 {
        duration = duration.min(seal_duration.saturating_sub(start_us));
    }
    (duration > 0).then_some((start_us, duration))
}

/// One leak at each admitted overlay's entrance, grouped with that overlay.
fn overlay_start_leaks(
    request: &EditorialPlanV2Request,
    items: &[PlanItemV2],
    seed: &str,
) -> Vec<PlanItemV2> {
    let mut leaks = Vec::new();
    for overlay in items {
        if overlay.kind == "light_leak" || overlay.duration_us <= 0 || overlay.id.is_empty() {
            continue;
        }
        let Some(scene) = request
            .scenes
            .iter()
            .find(|scene| scene.id == overlay.scene_id)
        else {
            continue;
        };
        let id = format!(
            "light-leak-overlay-{}",
            short_hash(&format!("{}\0{}", request.plan.plan_id, overlay.id))
        );
        let duration = overlay.duration_us.min(LIGHT_LEAK_MAX_DURATION_US);
        let group_id = overlay.group_id.clone();
        leaks.push(leak_item(
            request,
            scene,
            id,
            group_id,
            overlay.start_us,
            duration,
            seed,
        ));
    }
    leaks
}

/// One leak anchored to each overlay's last visible frame; the sealed audio is
/// the hard boundary, so a leak never plays past the spoken timeline.
fn overlay_end_leaks(
    request: &EditorialPlanV2Request,
    items: &[PlanItemV2],
    seed: &str,
) -> Vec<PlanItemV2> {
    let seal_duration = request
        .seal
        .as_ref()
        .map(|seal| seal.audio_duration_us)
        .unwrap_or(0);
    let mut leaks = Vec::new();
    for overlay in items {
        if overlay.kind == "light_leak"
            || overlay.duration_us <= 0
            || overlay.start_us < 0
            || overlay.id.is_empty()
        {
            continue;
        }
        let Some(scene) = request
            .scenes
            .iter()
            .find(|scene| scene.id == overlay.scene_id)
        else {
            continue;
        };
        let end_us = overlay.start_us.saturating_add(overlay.duration_us);
        let end_us = if seal_duration > 0 {
            end_us.min(seal_duration)
        } else {
            end_us
        };
        let duration = overlay
            .duration_us
            .min(LIGHT_LEAK_MAX_DURATION_US)
            .min(end_us.saturating_sub(overlay.start_us));
        if duration <= 0 || end_us <= 0 {
            continue;
        }
        let start_us = end_us.saturating_sub(duration).max(0);
        let id = format!(
            "light-leak-overlay-end-{}",
            short_hash(&format!("{}\0{}", request.plan.plan_id, overlay.id))
        );
        let group_id = overlay.group_id.clone();
        leaks.push(leak_item(
            request, scene, id, group_id, start_us, duration, seed,
        ));
    }
    leaks
}
