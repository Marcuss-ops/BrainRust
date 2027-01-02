//! Light-leak inserts: one short leak at every real clip start and at each
//! overlay entrance/exit. Timing and identity only, no presentation styling.

use super::*;
use crate::editorial_plan_v2::generated_media_constants::LIGHT_LEAK_MAX_DURATION_US;
use crate::ClipV2;

/// The light-leak entrance comes from the request's certified pool; the
/// planner keeps no second copy of the twelve ids (ANIMRAND-08).
fn leak_seed(request: &EditorialPlanV2Request) -> String {
    let explicit = request.canvas.light_leak_seed.trim();
    if explicit.is_empty() {
        creative_seed(request)
    } else {
        format!("{}\0{}", explicit, request.plan.plan_id)
    }
}

/// Seeded duration from the clip_effects window. Values outside 200..1000 ms
/// are clamped; a zero window keeps the certified preset (CF-06).
fn clip_leak_duration_us(request: &EditorialPlanV2Request, seed: &str, clip: &ClipV2) -> i64 {
    let min_ms = request.canvas.light_leak_min_ms.clamp(200, 1000);
    let max_ms = request.canvas.light_leak_max_ms.clamp(200, 1000);
    if request.canvas.light_leak_min_ms <= 0
        || request.canvas.light_leak_max_ms <= 0
        || max_ms < min_ms
    {
        return LIGHT_LEAK_MAX_DURATION_US;
    }
    let digest =
        Sha256::digest(format!("{}\0{}\0{}\0duration", seed, clip.scene_id, clip.index).as_bytes());
    let mut bytes = [0u8; 8];
    bytes.copy_from_slice(&digest[..8]);
    let roll = u64::from_le_bytes(bytes);
    (min_ms * 1000) + ((roll % ((max_ms - min_ms + 1) as u64)) as i64 * 1000)
}

fn light_leak_motion(seed: &str, target_id: &str, pool: &[String]) -> String {
    let candidates: Vec<&str> = pool.iter().map(String::as_str).collect();
    seeded_preset(seed, target_id, target_id, "light_leak", &candidates).unwrap_or_default()
}

/// Seeded family choice for one clip cut. The request carries only the closed
/// vocabulary validated by Go; an empty/unknown list falls back to light_leak.
fn transition_family(seed: &str, clip: &ClipV2, families: &[String]) -> String {
    let candidates: Vec<String> = families
        .iter()
        .map(|family| family.trim().to_ascii_lowercase())
        .filter(|family| {
            matches!(
                family.as_str(),
                "light_leak" | "flash" | "dip_to_black" | "whip_pan" | "zoom_through"
            )
        })
        .collect();
    if candidates.is_empty() {
        return "light_leak".to_string();
    }
    let digest =
        Sha256::digest(format!("{}\0{}\0{}\0family", seed, clip.scene_id, clip.index).as_bytes());
    let mut bytes = [0u8; 8];
    bytes.copy_from_slice(&digest[..8]);
    let roll = u64::from_le_bytes(bytes);
    candidates[(roll % candidates.len() as u64) as usize].clone()
}

/// Asset-less clip transition (flash, dip_to_black, whip_pan or zoom_through):
/// the renderer lowers it to shape layers with an opacity peak over the sealed
/// window and, for whip_pan/zoom_through, native blur and motion.
fn clip_transition_item(
    scene: &SceneV2,
    id: String,
    group_id: String,
    start_us: i64,
    duration_us: i64,
    family: &str,
) -> PlanItemV2 {
    let mut item = scene_item(
        id.clone(),
        scene,
        "clip_transition",
        "CLIP_TRANSITION",
        start_us,
        duration_us,
        String::new(),
    );
    item.group_id = group_id;
    item.subgroup_id = id;
    item.params = Some(serde_json::json!({ "transition_type": family }));
    item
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
    let seed = leak_seed(request);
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
        let duration_request = clip_leak_duration_us(request, seed, clip);
        let Some((start_us, duration)) = clip_leak_window(clip, seal_duration, duration_request)
        else {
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
        let family = transition_family(seed, clip, &request.canvas.clip_transition_types);
        if family == "light_leak" {
            leaks.push(leak_item(
                request, scene, id, group_id, start_us, duration, seed,
            ));
        } else {
            leaks.push(clip_transition_item(
                scene, id, group_id, start_us, duration, &family,
            ));
        }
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
fn clip_leak_window(
    clip: &ClipV2,
    seal_duration: i64,
    requested_duration_us: i64,
) -> Option<(i64, i64)> {
    let mut duration = requested_duration_us
        .min(clip.duration_us)
        .min(LIGHT_LEAK_MAX_DURATION_US);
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
        if matches!(overlay.kind.as_str(), "light_leak" | "clip_transition")
            || overlay.duration_us <= 0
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
        if matches!(overlay.kind.as_str(), "light_leak" | "clip_transition")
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
