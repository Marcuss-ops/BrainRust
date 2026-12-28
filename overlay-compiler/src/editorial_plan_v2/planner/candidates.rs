//! Candidate construction: the plan items built from the request
//! (scene/recap/entity-card/editorial/annotation lanes) before admission.
//! Item constructors live here with their motion pools, so the admission and
//! presentation stages cannot grow their own copy of the same defaults.

use super::super::date_motion_family::DateMotionFamily;
use super::*;

pub(super) fn build_base_candidates(
    request: &EditorialPlanV2Request,
    editorial: &super::super::response::EditorialPlanV2Response,
    selection: &mut MotionSelectionState,
) -> Result<Vec<PlanItemV2>, EditorialPlanError> {
    let mut items = Vec::new();
    for scene in &request.scenes {
        if scene.duration_us <= 0 {
            continue;
        }
        append_editorial(&mut items, scene, editorial);
        if let Some(annotations) = &scene.annotations {
            let first = items.len();
            append_annotations(&mut items, scene, annotations, request);
            super::visual_recipes::apply_visual_recipes_with_state(
                &mut items,
                scene,
                annotations,
                request,
                first,
                selection,
            );
        }
        append_missing_exact_date_candidates(&mut items, scene, request);
    }
    // Budget text while the candidates are still a flat list: each fragment
    // then passes admission and can never enter a fused chain as one oversized
    // segment. The presentation split remains only a defensive invariant.
    Ok(super::split_long_text_candidates(items))
}

/// Exact date directives may name a grounded year whose semantic annotation
/// was deduplicated elsewhere in the script. Recover only a year that appears
/// verbatim in this scene AND has certified voiceover word timing, so the
/// required card has a real spoken anchor instead of a guessed placement.
pub(super) fn append_missing_exact_date_candidates(
    items: &mut Vec<PlanItemV2>,
    scene: &super::super::request::SceneV2,
    request: &EditorialPlanV2Request,
) {
    let Some(timing) = scene
        .voiceover
        .as_ref()
        .and_then(|voiceover| voiceover.timing.as_ref())
    else {
        return;
    };
    for directive in &request.canvas.animation_directives {
        let Some(directive) = directive.as_object() else {
            continue;
        };
        if directive.get("mode").and_then(Value::as_str) != Some("exact")
            || directive.get("target").and_then(Value::as_str) != Some("date")
            || directive.get("scene_ref").and_then(Value::as_str) != Some(scene.id.as_str())
        {
            continue;
        }
        let Some(content) = directive
            .get("content")
            .and_then(Value::as_str)
            .map(str::trim)
        else {
            continue;
        };
        if !is_four_digit_year(content)
            || !scene
                .text
                .split_whitespace()
                .any(|token| token.trim_matches(|ch: char| !ch.is_ascii_digit()) == content)
        {
            continue;
        }
        // A semantic date can already be present while still carrying an
        // automatic entrance. Exact directives own both its visible motion
        // and chain eligibility, so normalize the existing candidate instead
        // of treating presence alone as proof that the directive was applied.
        if let Some(item) = items.iter_mut().find(|item| {
            item.scene_id == scene.id
                && item.template_id == crate::editorial_plan_v2::TEMPLATE_TIMELINE_DATE_CARD
                && item.text.trim().eq_ignore_ascii_case(content)
        }) {
            if let Some(motion_id) = directive.get("motion_id").and_then(Value::as_str) {
                item.motion_id = motion_id.trim().to_string();
                mark_motion_origin(item, ORIGIN_EXPLICIT);
            }
            continue;
        }
        let Some(word) = timing.words.iter().find(|word| {
            word.text.trim_matches(|ch: char| !ch.is_ascii_digit()) == content
                && word.end_us > word.start_us
        }) else {
            continue;
        };
        let annotation = TimedAnnotationV2 {
            text: content.to_string(),
            annotation_type: "DATE".to_string(),
            start_ms: word.start_us / 1_000,
            end_ms: word.end_us / 1_000,
            start_us: word.start_us,
            duration_us: word.end_us - word.start_us,
            score: 1.0,
            presentation_role: String::new(),
            editorial_candidate: String::new(),
        };
        if let Some(mut item) = number_item(scene, 0, &annotation, request) {
            if let Some(motion_id) = directive.get("motion_id").and_then(Value::as_str) {
                item.motion_id = motion_id.trim().to_string();
                mark_motion_origin(&mut item, ORIGIN_EXPLICIT);
            }
            items.push(item);
        }
    }
    schedule_exact_date_sequences(items, scene, request);
}

fn is_four_digit_year(value: &str) -> bool {
    value.len() == 4 && value.bytes().all(|byte| byte.is_ascii_digit())
}

fn schedule_exact_date_sequences(
    items: &mut [PlanItemV2],
    scene: &super::super::request::SceneV2,
    request: &EditorialPlanV2Request,
) {
    let mut groups: BTreeMap<String, Vec<(usize, String)>> = BTreeMap::new();
    for directive in &request.canvas.animation_directives {
        let Some(directive) = directive.as_object() else {
            continue;
        };
        if directive.get("mode").and_then(Value::as_str) != Some("exact")
            || directive.get("target").and_then(Value::as_str) != Some("date")
            || directive.get("scene_ref").and_then(Value::as_str) != Some(scene.id.as_str())
        {
            continue;
        }
        let Some(id) = directive
            .get("chain_sequence_id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|id| !id.is_empty())
        else {
            continue;
        };
        let Some(index) = directive.get("sequence_index").and_then(Value::as_u64) else {
            continue;
        };
        let Some(content) = directive.get("content").and_then(Value::as_str) else {
            continue;
        };
        groups
            .entry(id.to_string())
            .or_default()
            .push((index as usize, content.trim().to_string()));
    }

    let scene_end = scene.timeline_start_us.saturating_add(scene.duration_us);
    for members in groups.values_mut() {
        members.sort_by_key(|(index, _)| *index);
        if members.len() < 2 {
            continue;
        }
        let mut previous_end: Option<i64> = None;
        for (_, content) in members.iter() {
            let Some(item_index) = items.iter().enumerate().find_map(|(index, item)| {
                (item.scene_id == scene.id
                    && item.template_id == crate::editorial_plan_v2::TEMPLATE_TIMELINE_DATE_CARD
                    && item.text.trim().eq_ignore_ascii_case(content)
                    && request.canvas.animation_directives.iter().any(|raw| {
                        let Some(directive) = raw.as_object() else {
                            return false;
                        };
                        directive.get("mode").and_then(Value::as_str) == Some("exact")
                            && directive.get("target").and_then(Value::as_str) == Some("date")
                            && directive.get("scene_ref").and_then(Value::as_str)
                                == Some(scene.id.as_str())
                            && directive
                                .get("content")
                                .and_then(Value::as_str)
                                .is_some_and(|value| value.trim().eq_ignore_ascii_case(content))
                            && directive
                                .get("motion_id")
                                .and_then(Value::as_str)
                                .is_some_and(|motion| item.motion_id.trim() == motion.trim())
                    }))
                .then_some(index)
            }) else {
                continue;
            };
            let item = &mut items[item_index];
            let min_gap_us = previous_end
                .map(|end| end.saturating_add(500_000_i64))
                .unwrap_or(item.start_us);
            let start_us = item.start_us.max(min_gap_us).max(scene.timeline_start_us);
            let available_us = scene_end.saturating_sub(start_us);
            if available_us < 2_000_000 {
                continue;
            }
            item.start_us = start_us;
            item.duration_us = item.duration_us.max(5_000_000).min(available_us);
            item.start_ms = start_us / 1_000;
            item.end_ms = start_us
                .saturating_add(item.duration_us)
                .saturating_add(999)
                / 1_000;
            previous_end = Some(item.start_us.saturating_add(item.duration_us));
        }
    }
}

#[cfg(test)]
mod exact_date_candidate_tests {
    use std::collections::BTreeMap;

    use super::{
        append_missing_exact_date_candidates, assign_numeric_motions, schedule_exact_date_sequences,
    };
    use crate::editorial_plan_v2::planner::tests::request;
    use crate::editorial_plan_v2::planner::PlanItemV2;
    use crate::editorial_plan_v2::request::{TimingV2, VoiceoverV2, WordTimingV2};

    #[test]
    fn exact_dates_are_recovered_only_from_spoken_scene_text_with_word_timing() {
        let mut request = request();
        request.canvas.animation_directives = vec![
            serde_json::json!({"mode":"exact","target":"date","scene_ref":"scene-1","content":"1989","motion_id":"date_typewriter_timeline_feed","chain_sequence_id":"timeline","sequence_index":0}),
            serde_json::json!({"mode":"exact","target":"date","scene_ref":"scene-1","content":"1995","motion_id":"date_typewriter_timeline_feed","chain_sequence_id":"timeline","sequence_index":1}),
        ];
        request.scenes[0].text = "Nel 1989 si incontrano. Nel 1995 si sposano.".to_string();
        request.scenes[0].duration_ms = 10_000;
        request.scenes[0].duration_us = 10_000_000;
        request.scenes[0].voiceover = Some(VoiceoverV2 {
            timing: Some(TimingV2 {
                duration_us: 10_000_000,
                words: vec![
                    WordTimingV2 {
                        index: 0,
                        text: "Nel".to_string(),
                        start_us: 100_000,
                        end_us: 200_000,
                    },
                    WordTimingV2 {
                        index: 1,
                        text: "1989,".to_string(),
                        start_us: 200_000,
                        end_us: 500_000,
                    },
                    WordTimingV2 {
                        index: 2,
                        text: "si".to_string(),
                        start_us: 500_000,
                        end_us: 600_000,
                    },
                    WordTimingV2 {
                        index: 3,
                        text: "incontrano.".to_string(),
                        start_us: 600_000,
                        end_us: 900_000,
                    },
                    WordTimingV2 {
                        index: 4,
                        text: "Nel".to_string(),
                        start_us: 1_000_000,
                        end_us: 1_100_000,
                    },
                    WordTimingV2 {
                        index: 5,
                        text: "1995".to_string(),
                        start_us: 1_100_000,
                        end_us: 1_400_000,
                    },
                ],
            }),
        });
        let scene = request.scenes[0].clone();
        let mut items = Vec::new();
        append_missing_exact_date_candidates(&mut items, &scene, &request);
        assert_eq!(2, items.len());
        assert_eq!(
            vec!["1989", "1995"],
            items
                .iter()
                .map(|item| item.text.as_str())
                .collect::<Vec<_>>()
        );
        assert_eq!(200_000, items[0].start_us);
        assert_eq!(5_700_000, items[1].start_us);
    }

    #[test]
    fn exact_sequence_selects_the_matching_date_occurrence_after_previous_member() {
        let mut request = request();
        request.canvas.animation_directives = vec![
            serde_json::json!({"mode":"exact","target":"date","scene_ref":"scene-1","content":"1989","motion_id":"date_typewriter_timeline_feed","chain_sequence_id":"timeline","sequence_index":0}),
            serde_json::json!({"mode":"exact","target":"date","scene_ref":"scene-1","content":"1995","motion_id":"date_typewriter_timeline_feed","chain_sequence_id":"timeline","sequence_index":1}),
        ];
        request.scenes[0].duration_us = 100_000_000;
        request.scenes[0].duration_ms = 100_000;
        let card = |id: &str, text: &str, start_us: i64| PlanItemV2 {
            id: id.to_string(),
            scene_id: "scene-1".to_string(),
            kind: "number".to_string(),
            template_id: crate::editorial_plan_v2::TEMPLATE_TIMELINE_DATE_CARD.to_string(),
            text: text.to_string(),
            start_us,
            duration_us: 5_000_000,
            ..Default::default()
        };
        let mut items = vec![
            card("1995-before", "1995", 1_465_916),
            card("1995-middle", "1995", 39_612_916),
            card("1989", "1989", 54_351_541),
            card("1995-after", "1995", 56_442_458),
        ];

        assign_numeric_motions(&mut items, &request);
        schedule_exact_date_sequences(&mut items, &request.scenes[0], &request);

        let exact_1995 = items
            .iter()
            .find(|item| item.id == "1995-after")
            .expect("chronologically matching repeated year");
        assert_eq!("date_typewriter_timeline_feed", exact_1995.motion_id);
        assert_eq!(59_851_541, exact_1995.start_us);
        assert!(items
            .iter()
            .filter(|item| item.text == "1995" && item.id != "1995-after")
            .all(|item| item.motion_id != "date_typewriter_timeline_feed"));
    }

    #[test]
    fn exact_date_directive_promotes_existing_automatic_candidate() {
        let mut request = request();
        request.canvas.animation_directives = vec![
            serde_json::json!({"mode":"exact","target":"date","scene_ref":"scene-1","content":"1989","motion_id":"date_typewriter_timeline_feed","chain_sequence_id":"timeline","sequence_index":0}),
            serde_json::json!({"mode":"exact","target":"date","scene_ref":"scene-1","content":"1995","motion_id":"date_typewriter_timeline_feed","chain_sequence_id":"timeline","sequence_index":1}),
        ];
        request.scenes[0].text = "Nel 1989 si incontrano. Nel 1995 si sposano.".to_string();
        request.scenes[0].duration_ms = 10_000;
        request.scenes[0].duration_us = 10_000_000;
        request.scenes[0].voiceover = Some(VoiceoverV2 {
            timing: Some(TimingV2 {
                duration_us: 10_000_000,
                words: vec![
                    WordTimingV2 {
                        index: 0,
                        text: "1989,".to_string(),
                        start_us: 200_000,
                        end_us: 500_000,
                    },
                    WordTimingV2 {
                        index: 1,
                        text: "1995".to_string(),
                        start_us: 1_100_000,
                        end_us: 1_400_000,
                    },
                ],
            }),
        });
        let date_1989 = PlanItemV2 {
            id: "date-1989".to_string(),
            scene_id: "scene-1".to_string(),
            kind: "number".to_string(),
            template_id: crate::editorial_plan_v2::TEMPLATE_TIMELINE_DATE_CARD.to_string(),
            text: "1989".to_string(),
            start_us: 200_000,
            duration_us: 5_000_000,
            motion_id: "date_slide_in".to_string(),
            params: Some(serde_json::json!({"motion_origin":"auto"})),
            ..Default::default()
        };
        let mut date_1995 = date_1989.clone();
        date_1995.id = "date-1995".to_string();
        date_1995.text = "1995".to_string();
        date_1995.start_us = 1_100_000;
        let scene = request.scenes[0].clone();

        let mut items = vec![date_1989.clone(), date_1995.clone()];
        append_missing_exact_date_candidates(&mut items, &scene, &request);

        assert_eq!(
            2,
            items.len(),
            "existing date cards should be promoted in place"
        );
        assert!(items
            .iter()
            .all(|item| item.motion_id == "date_typewriter_timeline_feed"));
        assert!(items.iter().all(|item| {
            item.params
                .as_ref()
                .and_then(|params| params.get("motion_origin"))
                .and_then(serde_json::Value::as_str)
                == Some("explicit")
        }));
        assert!(items[1].start_us >= items[0].start_us + items[0].duration_us + 500_000);

        request.canvas.animation_counts = BTreeMap::from([
            ("chain_gap_ms".to_string(), 5_000),
            ("chain_max_segments".to_string(), 2),
        ]);
        let planned = super::super::coalesce_chained_overlays(
            items,
            &request,
            &BTreeMap::from([("scene-1".to_string(), 10_000_000)]),
        );
        let exact_chain = planned
            .iter()
            .find(|item| item.id == "scene-1:chain-sequence:timeline")
            .expect("promoted exact dates form their declared chain");
        let segments = exact_chain.params.as_ref().unwrap()["chain_segments"]
            .as_array()
            .unwrap();
        assert_eq!(
            vec!["1989", "1995"],
            segments
                .iter()
                .map(|segment| segment["text"].as_str().unwrap())
                .collect::<Vec<_>>()
        );
    }
}

pub(super) struct RecapCandidates {
    pub(super) items: Vec<PlanItemV2>,
    pub(super) placements: i64,
}

/// Ports the Automatic Recap Builder over the projected scene briefs: sources
/// are strictly before the display scene, score-ordered, title-deduplicated
/// and never allowed to leak a later chapter into an earlier card.
pub(super) fn build_recap_candidates(
    request: &EditorialPlanV2Request,
) -> Result<RecapCandidates, EditorialPlanError> {
    if request.canvas.disable_recap_overlays || request.recap_briefs.len() < 3 {
        return Ok(RecapCandidates {
            items: Vec::new(),
            placements: 0,
        });
    }
    let display = (request.recap_briefs.len() / 2 + 1).min(request.recap_briefs.len() - 1);
    if display < 1 {
        return Ok(RecapCandidates {
            items: Vec::new(),
            placements: 0,
        });
    }
    let mut sources = request.recap_briefs[..display]
        .iter()
        .filter(|brief| !brief.title.trim().is_empty())
        .cloned()
        .collect::<Vec<_>>();
    sources.sort_by(|left, right| {
        right
            .score
            .total_cmp(&left.score)
            .then_with(|| left.id.cmp(&right.id))
    });
    let mut seen = BTreeSet::new();
    sources.retain(|brief| seen.insert(name_slug(&brief.title)));
    sources.truncate(3);
    if sources.is_empty() {
        return Ok(RecapCandidates {
            items: Vec::new(),
            placements: 0,
        });
    }
    let window = &request.recap_briefs[display];
    if window.end_us <= window.start_us {
        return Ok(RecapCandidates {
            items: Vec::new(),
            placements: 0,
        });
    }
    let Some(scene) = request.scenes.iter().find(|scene| scene.id == window.id) else {
        return Ok(RecapCandidates {
            items: Vec::new(),
            placements: 0,
        });
    };
    let mut cursor = window.start_us;
    let mut items = Vec::new();
    let mut used_ids = BTreeSet::new();
    for source in sources {
        let remaining = window.end_us.saturating_sub(cursor);
        if remaining < 2_000_000 {
            break;
        }
        let duration = remaining.min(4_000_000);
        let base = format!("{}-recap-{}", scene.id, name_slug(&source.title));
        let mut id = base.clone();
        let mut suffix = 2;
        while !used_ids.insert(id.clone()) {
            id = format!("{base}-{suffix}");
            suffix += 1;
        }
        let mut item = scene_item(
            id,
            scene,
            "quote",
            "QUOTE",
            cursor,
            duration,
            source.title.clone(),
        );
        item.preset_id = "phrase_default".to_string();
        item.params = Some(json!({
            "position": "center",
            "style": "quote",
            "priority": source.score,
            "recap": true,
            "timing_anchor": "word_timing",
        }));
        items.push(item);
        cursor = cursor.saturating_add(duration);
    }
    Ok(RecapCandidates {
        placements: if items.is_empty() { 0 } else { 1 },
        items,
    })
}

pub(super) fn build_entity_card_candidates(
    request: &EditorialPlanV2Request,
    decisions: &mut Vec<PlanDecisionV2>,
) -> Result<Vec<PlanItemV2>, EditorialPlanError> {
    let mut items = Vec::new();
    append_entity_cards(&mut items, request, decisions)?;
    Ok(items)
}

/// Drops a plain text phrase that repeats a numeric card already admitted with
/// the same surface and an overlapping window. `13 settembre 2026` used to
/// arrive twice at the same instant: once as `TIMELINE_DATE_CARD` and once as
/// a typewriter `text_phrase`. The numeric card owns the fact and its readable
/// hold; the duplicate phrase would only stack a second copy on top of it.
///
/// The pass runs after admission so a numeric card that lost its budget slot
/// never takes the phrase down with it. Editorial titles and bullets keep their
/// authored role and are never treated as a duplicate.
pub(super) fn drop_text_phrases_shadowed_by_numeric_cards(
    items: Vec<PlanItemV2>,
) -> Vec<PlanItemV2> {
    let numeric: Vec<(String, i64, i64)> = items
        .iter()
        .filter(|item| {
            matches!(
                item.template_id.as_str(),
                crate::editorial_plan_v2::TEMPLATE_TIMELINE_DATE_CARD | "METRIC_STAT_CARD"
            )
        })
        .filter_map(|item| {
            let key = normalized_overlay_surface(&item.text);
            let end = item.start_us.saturating_add(item.duration_us);
            (!key.is_empty() && end > item.start_us).then_some((key, item.start_us, end))
        })
        .collect();
    if numeric.is_empty() {
        return items;
    }
    items
        .into_iter()
        .filter(|item| {
            if item.kind != "text_phrase" || has_editorial_role(item) {
                return true;
            }
            let key = normalized_overlay_surface(&item.text);
            if key.is_empty() {
                return true;
            }
            let end = item.start_us.saturating_add(item.duration_us);
            !numeric.iter().any(|(numeric_key, start, numeric_end)| {
                *numeric_key == key && item.start_us < *numeric_end && *start < end
            })
        })
        .collect()
}

fn has_editorial_role(item: &PlanItemV2) -> bool {
    item.params
        .as_ref()
        .and_then(Value::as_object)
        .and_then(|params| params.get("editorial_role"))
        .and_then(Value::as_str)
        .is_some_and(|role| !role.is_empty())
}

pub(super) fn normalized_overlay_surface(text: &str) -> String {
    text.chars()
        .filter(|ch| ch.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

mod editorial;
pub(crate) use editorial::*;
/// Interleaves the certified motion families so short runs sample more than
/// the first family in the registry. Every family and member order is stable.
pub(super) fn ordered_short_phrase_pool<'a>(
    pool: &[&'a str],
    seed: &str,
    words: usize,
    families_by_id: &BTreeMap<String, String>,
) -> Vec<&'a str> {
    ordered_phrase_pool(
        pool,
        seed,
        &words.to_string(),
        "short_phrase_family_order",
        families_by_id,
    )
}

/// Interleaves the families declared by the catalog. The lane string keeps
/// short, long and split rotations independent while the family metadata is
/// the only classifier; the legacy prefix rule survives only for a request
/// that predates `phrase_motion_families` (ANIMRAND-12).
pub(super) fn ordered_phrase_pool<'a>(
    pool: &[&'a str],
    seed: &str,
    lane: &str,
    family_order_key: &str,
    families_by_id: &BTreeMap<String, String>,
) -> Vec<&'a str> {
    let mut families: BTreeMap<String, Vec<&str>> = BTreeMap::new();
    for id in pool.iter().copied() {
        families
            .entry(phrase_motion_family(id, families_by_id).to_string())
            .or_default()
            .push(id);
    }
    for (family, motions) in families.iter_mut() {
        if let Some(offset) = seeded_index(seed, "", lane, family, motions.len()) {
            motions.rotate_left(offset);
        }
    }
    let names: Vec<String> = families.keys().cloned().collect();
    let family_offset = seeded_index(seed, "", lane, family_order_key, names.len()).unwrap_or(0);
    let mut ordered = Vec::with_capacity(pool.len());
    let mut indexes = vec![0; names.len()];
    loop {
        let mut added = false;
        for step in 0..names.len() {
            let index = (family_offset + step) % names.len();
            let motions = &families[&names[index]];
            if indexes[index] < motions.len() {
                ordered.push(motions[indexes[index]]);
                indexes[index] += 1;
                added = true;
            }
        }
        if !added {
            break;
        }
    }
    ordered
}

/// The planner's canonical visual family for one phrase motion.
///
/// The request map is the only classifier. An id the catalog did not classify
/// is the explicit `other` bucket: it is never reclassified from the id text,
/// because a prefix rule silently degrades every new family that does not
/// happen to share an old spelling. A request that predates the metadata map
/// therefore has no classified families at all; an unfiltered (auto) request
/// still works, and a family-filtered one fails closed instead of guessing.
fn phrase_motion_family<'a>(id: &str, families_by_id: &'a BTreeMap<String, String>) -> &'a str {
    family_of(id, families_by_id)
}

fn family_matches(id: &str, requested: &str, families_by_id: &BTreeMap<String, String>) -> bool {
    let requested = requested.trim().to_ascii_lowercase();
    if requested.is_empty() || requested == "auto" {
        return true;
    }
    let family = phrase_motion_family(id, families_by_id);
    match requested.as_str() {
        // `apple` is the whole Apple family, not just Apple Clean. The old
        // alias silently dropped classic and modern Apple motions.
        "apple" => matches!(family, "classic_apple" | "modern_apple" | "apple_clean"),
        "classic_playfair" | "playfair" => family == "classic_apple",
        "phrase_apple_clean" | "apple_clean" => family == "apple_clean",
        "doc" | "documentary" => family == "documentary",
        "3d" | "text_3d" => family == "text_3d",
        "web" | "short_phrase_web" => family == "web",
        "product" | "short_phrase_product" => family == "product",
        "editorial" | "short_phrase_editorial" => family == "editorial",
        "typewriter" => family == "typewriter",
        "brush" | "brush_phrase" => family == "brush",
        other => family == other,
    }
}

/// Ids the catalog declares specifically for one short-phrase word bucket.
///
/// A gesture present in every bucket is the universal shared repertoire (web
/// and typewriter); a gesture present only in some buckets was authored for
/// those lengths. The derivation reads the projected buckets, so it needs no
/// second catalog field and cannot drift from the registry.
pub(super) fn bucket_specific_ids(
    buckets: &BTreeMap<String, Vec<String>>,
    words: usize,
) -> BTreeSet<String> {
    let Some(current) = buckets.get(&words.to_string()) else {
        return BTreeSet::new();
    };
    // With fewer than two projected buckets "specific" has no meaning.
    if buckets.len() < 2 {
        return BTreeSet::new();
    }
    current
        .iter()
        .filter(|id| !buckets.values().all(|bucket| bucket.contains(id)))
        .cloned()
        .collect()
}

/// Stable partition: bucket-specific entries first, shared complement after.
/// Order inside each group is preserved, so the family interleave and the seed
/// still decide the draw within the preferred set.
pub(super) fn prioritize_bucket_specific<'a>(
    ordered: Vec<&'a str>,
    specific: &BTreeSet<String>,
) -> Vec<&'a str> {
    if specific.is_empty() {
        return ordered;
    }
    let mut preferred = Vec::with_capacity(ordered.len());
    let mut complement = Vec::new();
    for id in ordered {
        if specific.contains(id) {
            preferred.push(id);
        } else {
            complement.push(id);
        }
    }
    preferred.extend(complement);
    preferred
}

/// Declared policy for a requested phrase family that has no compatible
/// motion. `strict` is the default: the caller asked for a visual language and
/// the planner must not dress the plan in another one without saying so.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PhraseFamilyPolicy {
    /// Fail closed with a typed error naming the family and the lane.
    Strict,
    /// Use the compatible pool, but stamp the substitution on every affected
    /// item so the fallback is declared and measurable.
    Fallback,
    /// No family constraint: free family-balanced selection.
    Auto,
}

/// Version of the phrase selection policy written into every automatic item.
/// Bumping it is part of changing the policy: a sealed plan then says which
/// rule produced its motions, and a replay can tell the two policies apart.
pub(super) const PHRASE_SELECTION_POLICY_VERSION: &str = "phrase_selection_policy.v2";

impl PhraseFamilyPolicy {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::Strict => "strict",
            Self::Fallback => "fallback",
            Self::Auto => "auto",
        }
    }

    pub(super) fn parse(value: &str) -> Result<Self, EditorialPlanError> {
        match value.trim().to_ascii_lowercase().as_str() {
            "" | "strict" => Ok(Self::Strict),
            "fallback" => Ok(Self::Fallback),
            "auto" => Ok(Self::Auto),
            other => Err(EditorialPlanError::invalid(
                "canvas.phrase_motion_family_policy",
                format!(
                    "unknown phrase motion family policy {other:?}; expected strict, fallback or auto"
                ),
            )),
        }
    }
}

/// What actually happened to a requested family.
pub(super) struct PhraseFamilyFallback {
    pub(super) requested: String,
    pub(super) applied: String,
    pub(super) reason: String,
}

/// A phrase pool after the declared family policy ran.
pub(super) struct SelectedPhrasePool<'a> {
    pub(super) motions: Vec<&'a str>,
    pub(super) fallback: Option<PhraseFamilyFallback>,
}

/// Applies the declared family policy to a compatible pool.
///
/// - `strict` (default): an unavailable family is a typed contract error;
/// - `fallback`: the whole compatible pool is used and the substitution is
///   returned so the caller can stamp it on the item;
/// - `auto`: the family selector is ignored entirely.
///
/// There is no fourth, silent path: every outcome is either honoured or
/// declared.
pub(super) fn select_phrase_pool<'a>(
    pool: &[&'a str],
    requested: &str,
    families_by_id: &BTreeMap<String, String>,
    policy: PhraseFamilyPolicy,
) -> Result<SelectedPhrasePool<'a>, EditorialPlanError> {
    let requested = requested.trim();
    if policy == PhraseFamilyPolicy::Auto
        || requested.is_empty()
        || requested.eq_ignore_ascii_case("auto")
    {
        return Ok(SelectedPhrasePool {
            motions: pool.to_vec(),
            fallback: None,
        });
    }
    let filtered: Vec<&str> = pool
        .iter()
        .copied()
        .filter(|id| family_matches(id, requested, families_by_id))
        .collect();
    if !filtered.is_empty() {
        return Ok(SelectedPhrasePool {
            motions: filtered,
            fallback: None,
        });
    }
    match policy {
        PhraseFamilyPolicy::Strict => Err(EditorialPlanError::invalid(
            "canvas.phrase_motion_family",
            format!("no motion in the supplied pool matches requested family {requested:?}"),
        )),
        PhraseFamilyPolicy::Fallback => Ok(SelectedPhrasePool {
            motions: pool.to_vec(),
            fallback: Some(PhraseFamilyFallback {
                requested: requested.to_string(),
                applied: "auto".to_string(),
                reason: "no compatible motion in the requested family".to_string(),
            }),
        }),
        PhraseFamilyPolicy::Auto => unreachable!("auto returned above"),
    }
}

/// Stamps the selection evidence on an automatically chosen entrance: the
/// policy version, the canonical family of the chosen id, the declared family
/// policy and the catalog fingerprint the choice was made against. It rides
/// `params`, the open map the seal already carries, so a report can measure
/// family distribution and replay the decision without a contract change.
pub(super) fn mark_motion_selection(
    item: &mut PlanItemV2,
    families_by_id: &BTreeMap<String, String>,
    policy: PhraseFamilyPolicy,
    catalog_digest: &str,
) {
    let family = phrase_motion_family(&item.motion_id, families_by_id).to_string();
    let mut params = item
        .params
        .take()
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default();
    params.insert(
        "motion_selection_policy".to_string(),
        json!(PHRASE_SELECTION_POLICY_VERSION),
    );
    params.insert("motion_family".to_string(), json!(family));
    params.insert("motion_family_policy".to_string(), json!(policy.as_str()));
    let catalog_digest = catalog_digest.trim();
    if !catalog_digest.is_empty() {
        params.insert("motion_catalog_digest".to_string(), json!(catalog_digest));
    }
    item.params = Some(Value::Object(params));
}

/// Records a declared family substitution on the item. It rides `params`, the
/// same open map that already carries `motion_origin`, so the seal does not
/// need a contract change and the replay keeps the evidence.
pub(super) fn mark_family_fallback(item: &mut PlanItemV2, fallback: &PhraseFamilyFallback) {
    let mut params = item
        .params
        .take()
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default();
    params.insert(
        "motion_family_fallback".to_string(),
        json!({
            "requested": fallback.requested,
            "applied": fallback.applied,
            "reason": fallback.reason,
        }),
    );
    item.params = Some(Value::Object(params));
}

pub(super) fn motion_seed(request: &EditorialPlanV2Request) -> &str {
    let seed = request.plan.motion_seed.trim();
    if seed.is_empty() {
        &request.plan.plan_id
    } else {
        seed
    }
}

/// The ONE creative seed every automatic lane derives from (ANIMRAND-07).
/// `motion_seed` is the run's entropy, the plan id keeps a pinned seed from
/// freezing different plans, and a replay of the same plan reproduces every
/// draw. Lane suffixes are added by the caller, never by inventing new seed
/// components (project id, wall clock, run id).
pub(super) fn creative_seed(request: &EditorialPlanV2Request) -> String {
    format!("{}\x00{}", motion_seed(request), request.plan.plan_id)
}

/// Frame budget of one item, rounded down: a motion that declares a longer
/// minimum cannot fit the layer even allowing for a partial last frame.
/// `fps_num`/`fps_den` are validated positive at the request boundary.
pub(super) fn item_duration_frames(item: &PlanItemV2, request: &EditorialPlanV2Request) -> i64 {
    let (start, end) = item.window_us();
    let micros = (end - start).max(0);
    if micros == 0 {
        return 0;
    }
    micros
        .saturating_mul(request.plan.fps_num)
        .saturating_div(1_000_000 * request.plan.fps_den)
}

/// Drops the phrase candidates whose declared minimum exceeds the item's own
/// frame budget. A motion without declared bounds is adaptive (the typewriter
/// gestures) and always stays eligible. The pool is never emptied: when every
/// candidate declares a floor the item cannot meet, the original order is kept
/// so the lane still gets an entrance instead of failing the plan.
pub(super) fn drop_duration_incompatible<'a>(
    ordered: Vec<&'a str>,
    request: &EditorialPlanV2Request,
    frames: i64,
) -> Vec<&'a str> {
    if frames <= 0 || request.canvas.phrase_motion_duration_bounds.is_empty() {
        return ordered;
    }
    let kept: Vec<&'a str> = ordered
        .iter()
        .copied()
        .filter(
            |id| match request.canvas.phrase_motion_duration_bounds.get(*id) {
                Some(bounds) => bounds.minimum_frames <= frames,
                None => true,
            },
        )
        .collect();
    if kept.is_empty() {
        ordered
    } else {
        kept
    }
}

/// Rotates the long-phrase entrance pool for every 6+ word phrase. The long
/// lane has no pin and no per-length buckets: the only requirement is that two
/// long phrases in the same plan do not share the presentation default, which
/// is what made every long phrase look identical. Editorial titles and bullets
/// over five words belong to this lane for the same reason as the short one: a
/// production plan normally pins only their font, not their entrance.
pub(super) fn assign_long_phrase_motions(
    items: &mut [PlanItemV2],
    request: &EditorialPlanV2Request,
    selection: &mut MotionSelectionState,
) -> Result<(), EditorialPlanError> {
    let all_pool: Vec<&str> = request
        .canvas
        .long_phrase_motions
        .iter()
        .map(String::as_str)
        .collect();
    if all_pool.is_empty() {
        return Ok(());
    }
    let policy = PhraseFamilyPolicy::parse(&request.canvas.phrase_motion_family_policy)?;
    let seed = creative_seed(request);
    for item in items.iter_mut() {
        if item.kind != "text_phrase" || item.template_id != "IMPORTANT_PHRASE" {
            continue;
        }
        if !item.motion_id.trim().is_empty() || has_pinned_bullet_motion(request, item) {
            continue;
        }
        if word_count(&item.text) < 6 {
            continue;
        }
        // PHRASEMOT-05: the declared duration floor filters the pool BEFORE the
        // family policy, so `strict` fails closed instead of silently drawing
        // an entrance from a different family.
        let pool = drop_duration_incompatible(
            all_pool.clone(),
            request,
            item_duration_frames(item, request),
        );
        let selected = select_phrase_pool(
            &pool,
            &request.canvas.phrase_motion_family,
            &request.canvas.phrase_motion_families,
            policy,
        )?;
        let mut ordered = Vec::with_capacity(selected.motions.len());
        let mut seen = BTreeSet::new();
        for motion in selected.motions {
            if seen.insert(motion) {
                ordered.push(motion);
            }
        }
        // A legacy request keeps the raw registry order (frozen goldens); a
        // catalog-backed request interleaves the declared families so a short
        // run cannot spend every slot on the largest family.
        let ordered = if request.canvas.phrase_motion_families.is_empty() {
            ordered
        } else {
            ordered_phrase_pool(
                &ordered,
                &seed,
                "long_phrase_motion",
                "long_phrase_family_order",
                &request.canvas.phrase_motion_families,
            )
        };
        let start = seeded_index(
            &seed,
            &item.scene_id,
            &item.id,
            "long_phrase_motion",
            ordered.len(),
        )
        .unwrap_or(0);
        let motion = selection
            .choose_balanced(
                &ordered,
                &request.canvas.phrase_motion_families,
                // The lane start is the seeded index; the balancing rotates
                // the family choice from there instead of always starting
                // with the alphabetically first family.
                start,
            )
            .expect("non-empty long phrase pool");
        item.motion_id = motion.to_string();
        mark_motion_origin(item, ORIGIN_AUTO);
        mark_motion_selection(
            item,
            &request.canvas.phrase_motion_families,
            policy,
            &request.canvas.animation_catalog_digest,
        );
        if let Some(fallback) = selected.fallback.as_ref() {
            mark_family_fallback(item, fallback);
        }
    }
    Ok(())
}

/// Rotates the certified date and metric presentation pools for every numeric
/// card. The three certified families (classic, didone, typewriter) are
/// interleaved, so a short run samples a typewriter gesture within its first
/// few cards, and a plan-wide used set prevents repeating a motion until that
/// lane's pool is exhausted. Selection is seeded by the run's `motion_seed`,
/// so a replay reproduces the same order while each new run rotates.
pub(super) fn assign_numeric_motions(items: &mut [PlanItemV2], request: &EditorialPlanV2Request) {
    apply_exact_numeric_directives(items, request);
    // The request's motion_seed is shared by runs that pin one entropy value.
    // `creative_seed` mixes in the plan id, so that pin cannot freeze the
    // numeric entrances across different plans while a replay of the same plan
    // stays identical.
    let seed = creative_seed(request);
    let seed = seed.as_str();
    let mut used: BTreeMap<&'static str, BTreeSet<String>> = BTreeMap::new();
    // A lane cursor walks the interleaved pool in reading order. A per-item
    // hash alone could land three times in the classic block before reaching
    // the typewriter family; the cursor guarantees one family per round.
    let mut cursors: BTreeMap<&'static str, usize> = BTreeMap::new();
    for item in items.iter_mut() {
        let lane = match item.template_id.as_str() {
            crate::editorial_plan_v2::TEMPLATE_TIMELINE_DATE_CARD => NumericLane::Date,
            "METRIC_STAT_CARD" => NumericLane::Metric,
            _ => continue,
        };
        let Some((counts_key, family_key)) = lane.motion_lane() else {
            continue;
        };
        // An entrance the producer pinned (directive, recipe, bullet) is
        // authoritative and must never be replaced by the automatic lane
        // (ANIMRAND-09).
        if !item.motion_id.trim().is_empty() {
            continue;
        }
        let mut pool: Vec<&str> = lane.motion_pool(request);
        if pool.is_empty() {
            continue;
        }
        let limit = request
            .canvas
            .animation_counts
            .get(counts_key)
            .copied()
            .unwrap_or(0)
            .max(0) as usize;
        if limit > 0 && limit < pool.len() {
            pool = limited_shuffled_pool(
                &pool,
                limit,
                &format!("{seed}\x00{}\x00{family_key}", request.plan.plan_id),
            );
        }
        let ordered =
            ordered_numeric_motion_pool(&pool, seed, family_key, &request.canvas.motion_families);
        if ordered.is_empty() {
            continue;
        }
        // Start on a family round boundary. A random offset inside the flat
        // list could land in the classic tail (classic owns 20 of the 39/40
        // motions), so three cards in a row could never reach typewriter.
        // The seed already rotates every family and the family order itself.
        let cursor = *cursors.entry(family_key).or_insert(0);
        let lane_used = used.entry(family_key).or_default();
        let motion_index = (0..ordered.len())
            .map(|step| (cursor + step) % ordered.len())
            .find(|index| !lane_used.contains(ordered[*index]))
            .unwrap_or(cursor % ordered.len());
        let motion = ordered[motion_index];
        lane_used.insert(motion.to_string());
        cursors.insert(family_key, (motion_index + 1) % ordered.len());
        item.motion_id = motion.to_string();
        mark_motion_origin(item, ORIGIN_AUTO);
    }
}

fn apply_exact_numeric_directives(items: &mut [PlanItemV2], request: &EditorialPlanV2Request) {
    let mut directives = request
        .canvas
        .animation_directives
        .iter()
        .filter_map(Value::as_object)
        .filter(|directive| directive.get("mode").and_then(Value::as_str) == Some("exact"))
        .collect::<Vec<_>>();
    directives.sort_by(|left, right| {
        let left_chain = left
            .get("chain_sequence_id")
            .and_then(Value::as_str)
            .unwrap_or("");
        let right_chain = right
            .get("chain_sequence_id")
            .and_then(Value::as_str)
            .unwrap_or("");
        left_chain.cmp(right_chain).then_with(|| {
            left.get("sequence_index")
                .and_then(Value::as_u64)
                .unwrap_or(u64::MAX)
                .cmp(
                    &right
                        .get("sequence_index")
                        .and_then(Value::as_u64)
                        .unwrap_or(u64::MAX),
                )
        })
    });
    let mut last_sequence_start: BTreeMap<String, i64> = BTreeMap::new();
    for directive in directives {
        let target = directive
            .get("target")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let template = match target {
            "date" => crate::editorial_plan_v2::TEMPLATE_TIMELINE_DATE_CARD,
            "metric" | "number" => "METRIC_STAT_CARD",
            _ => continue,
        };
        let Some(scene_id) = directive.get("scene_ref").and_then(Value::as_str) else {
            continue;
        };
        let Some(content) = directive.get("content").and_then(Value::as_str) else {
            continue;
        };
        let Some(motion_id) = directive.get("motion_id").and_then(Value::as_str) else {
            continue;
        };
        let matches: Vec<usize> = items
            .iter()
            .enumerate()
            .filter_map(|(index, item)| {
                (item.scene_id.trim() == scene_id.trim()
                    && item.template_id == template
                    && item.text.trim().eq_ignore_ascii_case(content.trim()))
                .then_some(index)
            })
            .collect();
        if matches.is_empty() {
            continue;
        }
        let sequence_id = directive
            .get("chain_sequence_id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|id| !id.is_empty());
        let after = sequence_id.and_then(|id| last_sequence_start.get(id).copied());
        // A date may be spoken more than once in one scene. Exact directives
        // identify one visible occurrence: choose the earliest matching word
        // at or after the prior member of this declared sequence, falling back
        // to the first occurrence only when the requested order is impossible.
        // This keeps a repeated year from making an otherwise clear chronology
        // ambiguous or causing every duplicate to inherit the exact motion.
        let selected = matches
            .iter()
            .copied()
            .filter(|index| after.is_none_or(|start| items[*index].start_us >= start))
            .min_by_key(|index| items[*index].start_us)
            .or_else(|| {
                matches
                    .iter()
                    .copied()
                    .min_by_key(|index| items[*index].start_us)
            });
        if let Some(index) = selected {
            items[index].motion_id = motion_id.trim().to_string();
            mark_motion_origin(&mut items[index], ORIGIN_EXPLICIT);
            if let Some(id) = sequence_id {
                last_sequence_start.insert(id.to_string(), items[index].start_us);
            }
        }
    }
}

/// Interleaves classic, didone and typewriter members so a three-card run owns
/// one entrance from each family instead of three neighbours from the same
/// family. Each family keeps its registry order, rotated by the run seed.
fn ordered_numeric_motion_pool<'a>(
    pool: &[&'a str],
    seed: &str,
    lane: &str,
    families_by_id: &BTreeMap<String, String>,
) -> Vec<&'a str> {
    let mut families: BTreeMap<String, Vec<&str>> = BTreeMap::new();
    for id in pool.iter().copied() {
        families
            .entry(numeric_motion_family(id, families_by_id).to_string())
            .or_default()
            .push(id);
    }
    for (family, motions) in families.iter_mut() {
        if let Some(offset) = seeded_index(seed, "", lane, family, motions.len()) {
            motions.rotate_left(offset);
        }
    }
    let names: Vec<String> = families.keys().cloned().collect();
    let family_offset =
        seeded_index(seed, "", lane, "numeric_family_order", names.len()).unwrap_or(0);
    let mut ordered = Vec::with_capacity(pool.len());
    let mut indexes = vec![0; names.len()];
    loop {
        let mut added = false;
        for step in 0..names.len() {
            let index = (family_offset + step) % names.len();
            let motions = &families[&names[index]];
            if indexes[index] < motions.len() {
                ordered.push(motions[indexes[index]]);
                indexes[index] += 1;
                added = true;
            }
        }
        if !added {
            break;
        }
    }
    ordered
}

/// Family of one numeric motion. The registry projection (`motion_families`)
/// is authoritative; the prefix is only a legacy fallback for a request that
/// predates it (ANIMRAND-12).
fn numeric_motion_family<'a>(id: &str, families_by_id: &'a BTreeMap<String, String>) -> &'a str {
    if let Some(family) = families_by_id.get(id) {
        return family.as_str();
    }
    if id.starts_with("date_didone_") || id.starts_with("metric_didone_") {
        "didone"
    } else if id.starts_with("date_typewriter_") || id.starts_with("metric_typewriter_") {
        "typewriter"
    } else {
        "classic"
    }
}

/// A bullet pin that names a motion is authoritative; `apply_editorial_bullet_pins`
/// writes it after this phase. A pin that only carries font/size does not
/// choose an entrance, so the item still rotates the certified pool.
fn has_pinned_bullet_motion(request: &EditorialPlanV2Request, item: &PlanItemV2) -> bool {
    let role = item
        .params
        .as_ref()
        .and_then(Value::as_object)
        .and_then(|object| object.get("editorial_role"))
        .and_then(Value::as_str);
    if !matches!(role, Some("scene_bullet" | "chapter_bullet")) {
        return false;
    }
    request
        .canvas
        .editorial_bullet_styles
        .iter()
        .any(|pin| pin.scene_id.trim() == item.scene_id.trim() && !pin.motion_id.trim().is_empty())
}

/// Seed index shared by every deterministic presentation sampler. It mirrors
/// Go's `overlays.SeededIndex` (SelectionAlgorithmV2): the raw SHA-256 digest
/// is read in 8-byte big-endian windows and reduced with rejection sampling,
/// never through the hexadecimal text. Reading hex as an integer biased the
/// modulo for most pool sizes (ANIMRAND-02), so the two implementations must
/// stay byte-for-byte identical.
pub(super) fn seeded_index(
    job_id: &str,
    scene_id: &str,
    item_id: &str,
    family: &str,
    len: usize,
) -> Option<usize> {
    if len == 0 {
        return None;
    }
    let encoded = serde_json::to_vec(&PresetSeed {
        job_fingerprint: job_id,
        scene_id,
        semantic_id: item_id,
        preset_family: family,
    })
    .ok()?;
    let digest = Sha256::digest(encoded);
    seeded_index_in(&digest, 0, len)
}

/// One raw-digest window reduced without modulo bias, with the same rejection
/// rule as Go's `SeededIndex`. `slot` selects the window; a rejected window
/// advances by one and wraps.
pub(super) fn seeded_index_in(digest: &[u8], slot: usize, len: usize) -> Option<usize> {
    if len == 0 {
        return None;
    }
    let size = len as u64;
    let bound = u64::MAX - (u64::MAX % size);
    for attempt in 0..4usize {
        let offset = ((slot + attempt) * 8) % 32;
        let bytes: [u8; 8] = digest.get(offset..offset + 8)?.try_into().ok()?;
        let value = u64::from_be_bytes(bytes);
        if value < bound {
            return Some((value % size) as usize);
        }
    }
    let bytes: [u8; 8] = digest.get(..8)?.try_into().ok()?;
    Some((u64::from_be_bytes(bytes) % size) as usize)
}

pub(super) fn seeded_preset(
    job_id: &str,
    scene_id: &str,
    item_id: &str,
    family: &str,
    candidates: &[&str],
) -> Option<String> {
    let index = seeded_index(job_id, scene_id, item_id, family, candidates.len())?;
    Some(candidates[index].to_string())
}

/// Go's `itemID`: lowercase the concatenated identity, collapse every run of
/// non-letter/non-digit characters to one hyphen and cap the result at 110
/// runes with a stable hash suffix.
pub(super) fn go_item_id(scene_id: &str, kind: &str, value: &str) -> String {
    let raw = format!("{scene_id}-{kind}-{value}").to_lowercase();
    let mut id = String::new();
    let mut separator = false;
    for ch in raw.chars() {
        if ch.is_alphanumeric() {
            if separator && !id.is_empty() {
                id.push('-');
            }
            id.push(ch);
            separator = false;
        } else {
            separator = true;
        }
    }
    let id = id.trim_matches('-').to_string();
    if id.chars().count() <= 110 {
        return id;
    }
    let head: String = id.chars().take(110).collect();
    let sum = format!("{:x}", Sha256::digest(raw.as_bytes()));
    format!("{}-{}", head.trim_end_matches('-'), &sum[..12])
}

/// Go's `limitedShuffledMotionPool`: a Fisher-Yates shuffle seeded by raw
/// SHA-256 bytes over `seed + NUL + rune(i)`, then capped to `limit`.
fn limited_shuffled_pool<'a>(pool: &[&'a str], limit: usize, seed: &str) -> Vec<&'a str> {
    let mut order = pool.to_vec();
    for i in (1..order.len()).rev() {
        let digest = Sha256::digest(format!(
            "{seed}\x00{}",
            char::from_u32(i as u32).unwrap_or('\0')
        ));
        let bytes: [u8; 8] = digest[..8].try_into().expect("sha256 prefix");
        let j = (u64::from_be_bytes(bytes) % (i as u64 + 1)) as usize;
        order.swap(i, j);
    }
    order.truncate(limit.min(order.len()));
    order
}

/// True when the scene carries certified word timing. A phrase in a scene
/// without it has a derived window, not an anchor in the transcript: the gap
/// pass reports it as `unanchored_in_transcript` instead of placing copy at a
/// guessed instant.
pub(super) fn scene_has_word_timing(scene: &SceneV2) -> bool {
    scene
        .voiceover
        .as_ref()
        .and_then(|voiceover| voiceover.timing.as_ref())
        .is_some_and(|timing| !timing.words.is_empty())
}

fn text_item(
    scene: &SceneV2,
    lane: &str,
    index: usize,
    annotation: &TimedAnnotationV2,
    kind: &str,
    template: &str,
) -> PlanItemV2 {
    let mut item = scene_item(
        format!("{}-{lane}-{index}", scene.id),
        scene,
        kind,
        template,
        annotation.start_us,
        annotation.duration_us,
        annotation.text.clone(),
    );
    item.params = Some(json!({
        "priority": annotation.score,
        // Every annotation window is certified word timing. The marker lets the
        // gap pass distinguish a grounded phrase it may promote from one it
        // must report as `unanchored_in_transcript`.
        "timing_anchor": if annotation.duration_us > 0 && scene_has_word_timing(scene) {
            "word_timing"
        } else {
            "none"
        },
    }));
    item
}

pub(super) fn scene_item(
    id: String,
    scene: &SceneV2,
    kind: &str,
    template: &str,
    start_us: i64,
    duration_us: i64,
    text: String,
) -> PlanItemV2 {
    let start_us = start_us.max(scene.timeline_start_us);
    let end_us = start_us
        .saturating_add(duration_us.max(0))
        .min(scene.timeline_start_us.saturating_add(scene.duration_us));
    let duration_us = (end_us - start_us).max(0);
    PlanItemV2 {
        id,
        scene_id: scene.id.clone(),
        kind: kind.to_string(),
        template_id: template.to_string(),
        start_us,
        duration_us,
        start_ms: start_us / 1000,
        end_ms: (start_us + duration_us + 999) / 1000,
        text,
        ..Default::default()
    }
}

pub(super) fn trim_maps(request: &EditorialPlanV2Request, items: &mut [PlanItemV2]) {
    if !items.iter().any(|item| item.map.is_some()) {
        return;
    }
    let input: Vec<TimingItem> = items.iter().map(timing_item).collect();
    let edits = crate::trim_map_windows_before_budget(crate::ResolveMapOverlapsRequest {
        fps_num: request.plan.fps_num,
        fps_den: request.plan.fps_den,
        scene_windows: request.scene_windows.clone(),
        items: input,
        map_presentation: None,
    });
    for edit in edits {
        if let Some(item) = items.get_mut(edit.index) {
            item.start_us = edit.start_us;
            item.duration_us = edit.duration_us;
            item.start_ms = edit.start_ms;
            item.end_ms = edit.end_ms;
        }
    }
}

pub(super) fn timing_item(item: &PlanItemV2) -> TimingItem {
    TimingItem {
        id: item.id.clone(),
        scene_id: item.scene_id.clone(),
        kind: item.kind.clone(),
        template_id: item.template_id.clone(),
        start_ms: item.start_ms,
        end_ms: item.end_ms,
        start_us: item.start_us,
        duration_us: item.duration_us,
        has_map: item.map.is_some(),
        params: item.params.clone(),
    }
}

/// Generated documentary cards keep the name below the portrait. The generic
/// `random` selector can sample a side composition, so a captioned card is
/// pinned to the below-caption pool exactly like Go's presentation pass.
/// The numeric lanes select from the request's certified pools, which the Go
/// producer projects from the animation registry (`entity.date`,
/// `entity.metric`). The planner keeps no copied id list: a registry change is
/// visible here on the next request instead of drifting (ANIMRAND-08).
pub(crate) fn date_motion_pool(request: &EditorialPlanV2Request) -> Vec<&str> {
    // `validate_compilable` rejects unknown selectors before this phase, so an
    // invalid value cannot reach the pool; `All` also covers the absent
    // selector and keeps the historical fail-open to every date motion.
    let family = DateMotionFamily::parse(&request.canvas.date_motion_family)
        .unwrap_or(DateMotionFamily::All);
    let key = family.key();
    request
        .canvas
        .date_motions
        .iter()
        .map(String::as_str)
        .filter(|motion| match family {
            DateMotionFamily::All => true,
            _ => match request.canvas.motion_families.get(*motion) {
                // Registry metadata wins: a motion is classified by what the
                // catalog says it is, not by how its id happens to start.
                Some(tag) => tag == key,
                // Legacy request without the projection keeps the historical
                // prefix rule.
                None => family.allows(motion),
            },
        })
        .collect()
}

pub(crate) fn metric_motion_pool(request: &EditorialPlanV2Request) -> Vec<&str> {
    let family = request
        .canvas
        .metric_motion_family
        .trim()
        .to_ascii_lowercase();
    request
        .canvas
        .metric_motions
        .iter()
        .map(String::as_str)
        .filter(|motion| {
            family.is_empty()
                || family == "auto"
                || numeric_motion_family(motion, &request.canvas.motion_families) == family
        })
        .collect()
}
