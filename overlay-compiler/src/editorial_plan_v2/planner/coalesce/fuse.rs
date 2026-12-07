//! Chain fusion: the fused container itself, its typed `chain_segments` wire
//! and the per-segment layout (handoff, holds, cumulative mode).

use super::*;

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
pub(crate) fn fuse_chain(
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
