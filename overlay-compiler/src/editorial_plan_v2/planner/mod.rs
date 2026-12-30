//! The v2 single-call planner. It consumes the complete request and returns a
//! sealed `FinalPlanV2`: scene candidates, editorial title/bullet selection,
//! verified entity cards, admission, entrance cascade and seal. The module
//! deliberately reuses the existing Rust ranking/cascade primitives.

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::numeric::parse_chart_value;
use crate::{
    cascade_clustered_entrances, rank_entity_overlays, CascadeEntranceItem,
    CascadeEntrancesRequest, EntityRankingInput, EntityRankingScene, RankEntityOverlaysRequest,
    TimingItem,
};

use super::editorial::project_editorial_scenes;
use super::error::EditorialPlanError;
use super::request::{
    AssetRefV2, BudgetsV2, EditorialPlanV2Request, EntityOccurrenceV2, ImageCandidateV2,
    MapCandidateV2, MediaV2, SceneV2, SealV2, TimedAnnotationV2,
};
use super::response::{
    CoverageV2, EditorialPlanV2Compiled, EntityRefV2, FinalPlanV2, IntakeBudgetV2, IntakeV2,
    PhraseShortfallV2, PlanDecisionV2, PlanItemV2,
};
use super::EDITORIAL_PLAN_V2_SCHEMA_VERSION;

mod admission;
mod attachments;
mod candidates;
mod coalesce;
mod decisions;
mod gap_pacing;
mod map_groups;
mod media;
mod micro_summary;
mod motion_bag;
mod motion_selection;
mod presentation;
mod selection_origin;
mod visual_recipes;

use admission::*;
use attachments::*;
use candidates::*;
pub(crate) use coalesce::chain_occupied_windows;
use coalesce::*;
use decisions::*;
use gap_pacing::*;
use media::*;
use motion_bag::*;
use motion_selection::*;
use presentation::*;
use selection_origin::*;

/// A request that passed [`EditorialPlanV2Request::validate_compilable`].
///
/// The planner phases take this type instead of the raw request, so a phase
/// never re-asserts that `budgets` and `seal` are present: the presence check
/// happens once, at the boundary, and [`Self::budgets`]/[`Self::seal`] hand
/// out references rather than `Option`s. [`Deref`] keeps every other field
/// reachable without threading a second argument through each phase.
#[derive(Debug)]
pub(super) struct ValidatedRequest<'a> {
    request: &'a EditorialPlanV2Request,
    budgets: &'a BudgetsV2,
    seal: &'a SealV2,
}

impl<'a> ValidatedRequest<'a> {
    pub(super) fn new(request: &'a EditorialPlanV2Request) -> Result<Self, EditorialPlanError> {
        request.validate_compilable()?;
        let budgets = request
            .budgets
            .as_ref()
            .ok_or(EditorialPlanError::MissingSection("budgets"))?;
        let seal = request
            .seal
            .as_ref()
            .ok_or(EditorialPlanError::MissingSection("seal"))?;
        Ok(Self {
            request,
            budgets,
            seal,
        })
    }

    /// The run budgets validation already required.
    pub(super) fn budgets(&self) -> &'a BudgetsV2 {
        self.budgets
    }

    /// The seal extent validation already required.
    pub(super) fn seal(&self) -> &'a SealV2 {
        self.seal
    }
}

impl std::ops::Deref for ValidatedRequest<'_> {
    type Target = EditorialPlanV2Request;

    fn deref(&self) -> &Self::Target {
        self.request
    }
}

/// Validates the complete request, runs every phase in order and seals the
/// final plan. There is no empty-plan fallback: a missing input is an error.
/// Borrowing compatibility wrapper. Production uses [`compile_plan_owned`],
/// which projects the request in place instead of copying it.
pub fn compile_plan(
    request: &EditorialPlanV2Request,
) -> Result<EditorialPlanV2Compiled, EditorialPlanError> {
    compile_plan_owned(request.clone())
}

/// Compiles a plan, consuming the request. Projection mutates the owned value
/// in place, so a large document is not deep-copied (scenes, annotations,
/// timing and media) before the first phase runs. The caller in the worker
/// deserializes an owned request, so this is the production path.
pub fn compile_plan_owned(
    mut request: EditorialPlanV2Request,
) -> Result<EditorialPlanV2Compiled, EditorialPlanError> {
    // WP4: raw surfaces are projected here, before any planner phase. The
    // producer cannot pre-select, drop or time a phrase/entity/number.
    super::projection::project_request(&mut request);
    let request = &request;
    let validated = ValidatedRequest::new(request)?;
    let mut editorial = project_editorial_scenes(request)?;
    if request.chapters.is_some() {
        // Chapter bullets own the bullet slot on the scenes they cover. They
        // are projected before the editorial bullets are admitted, exactly as
        // the Go planner orders the two phases; a scene keeps at most one
        // bullet, so the editorial bullet is dropped on covered scenes.
        let chapters = crate::project_chapter_bullets(request);
        for (scene_id, phrases) in &chapters.scene_phrases {
            editorial
                .scene_phrases
                .entry(scene_id.clone())
                .or_default()
                .extend(phrases.iter().cloned());
        }
        // Generated chapter manifests coexist with scene-level bullets. Keep
        // the anchored scene bullets and let admission/overlap resolution
        // remove only cards that actually collide with a chapter bullet.
        editorial.covered_scenes = chapters.covered_scenes;
    }
    // An authored chapter title opens the chapter with its own card. It is
    // editorial authorship, so it is placed at the chapter's opening scene for
    // the declared beat instead of being located in the spoken timing; the
    // extracted scene title of that scene yields to it (one title per scene).
    if request.chapters.is_some() {
        let titles = crate::project_chapter_titles(request);
        for (scene_id, phrases) in &titles.scene_phrases {
            let entry = editorial.scene_phrases.entry(scene_id.clone()).or_default();
            // One title per scene: the authored chapter title owns it.
            entry.retain(|phrase| phrase.presentation_role != "scene_title");
            entry.extend(phrases.iter().cloned());
        }
    }
    let mut decisions = Vec::new();
    // One state from the first recipe to the last split fragment. Recipes run
    // while the base candidates are built, so the state is created before
    // them and merely observed from the admitted items afterwards; a second
    // state would let a recipe repeat a gesture the phrase lanes already spent
    // (and vice versa).
    let mut motion_selection = MotionSelectionState::default();
    let mut candidates = build_base_candidates(request, &editorial, &mut motion_selection)?;
    trim_maps(request, &mut candidates);
    let recap = build_recap_candidates(request)?;
    candidates.extend(recap.items);
    // Every lane — editorial, annotations, recap and the entity cards — is a
    // candidate before admission. There is exactly one admission pass, so a
    // card cannot bypass the budget and no second pass can re-admit a scene
    // the first one already trimmed. `admit` ranks the candidates (entity
    // image/map > still > text > number), so append order no longer decides
    // which lane loses a full ceiling.
    candidates.extend(build_entity_card_candidates(request, &mut decisions)?);
    // `chapter_only` is a producer declaration, not a budget: the scene admits
    // the chapter and nothing else, so every other lane is removed here, before
    // admission, and cannot be re-admitted by a later pass.
    if let Some(chapters) = request.chapters.as_ref() {
        let only = chapters.chapter_only_scenes();
        if !only.is_empty() {
            let mut kept = Vec::with_capacity(candidates.len());
            for item in candidates {
                if only.contains(item.scene_id.as_str()) && !is_chapter_item(&item) {
                    push_decision(
                        &mut decisions,
                        STAGE_CHAPTER_ONLY,
                        REASON_CHAPTER_ONLY_SCENE,
                        &item,
                    );
                    continue;
                }
                kept.push(item);
            }
            candidates = kept;
        }
    }
    // Map grouping is part of candidate shaping, before admission spends the
    // run-level map budget. The budget counts rendered map overlays, not the
    // individual place candidates that will share a grouped map; admitting
    // first can spend ten slots on nearby city/country pins, regroup them into
    // seven overlays, and drop later scenes even though the caller requested
    // ten maps.
    candidates = map_groups::group_map_items(candidates, &validated);
    let intake = new_intake(&validated, &candidates);
    let (mut items, mut intake, rejected) = admit(&validated, candidates, intake, &mut decisions);
    // Selection origin (ANIMRAND-16): anything that arrived with an entrance
    // is producer-explicit; the lanes below only fill empty ids and record
    // `auto`.
    stamp_explicit_existing(&mut items);
    // A numeric card and a plain phrase can describe the same grounded surface
    // at the same instant. The numeric card owns it; remove the duplicate only
    // after admission, so a card that lost its slot does not remove the phrase
    // that should have survived in its place.
    let before_numeric_dedup = items.len();
    items = drop_text_phrases_shadowed_by_numeric_cards(items);
    record_drops(
        &mut intake,
        "numeric_duplicate",
        before_numeric_dedup,
        items.len(),
    );
    let before_named_dedup = items.len();
    items = drop_phrases_duplicated_by_named_cards(items, &mut decisions);
    record_drops(
        &mut intake,
        "duplicate_named_phrase",
        before_named_dedup,
        items.len(),
    );
    // An entity card and a plain phrase share the center stage. Go re-anchors
    // phrases to the certified word timing after the seal, so the phrase cannot
    // be moved here; the entity card is shifted to the nearest free window and
    // the phrase is dropped with a typed reason only when no window exists.
    let before_occlusion = items.len();
    items = resolve_entity_text_overlaps(request, items, &mut decisions);
    record_drops(
        &mut intake,
        "occluded_by_entity_card",
        before_occlusion,
        items.len(),
    );
    // A date spoken in the same sentence as an entity mention is a property of
    // that card, not a second window: it hangs from the admitted card and its
    // standalone `TIMELINE_DATE_CARD` leaves the plan. Running after admission
    // keeps the date when the card lost its budget, and after the numeric
    // dedup keeps the card free to shadow a duplicate phrase first.
    let before_date_attachments = items.len();
    attach_dates_to_entities(&mut items, request, &mut decisions);
    record_drops(
        &mut intake,
        "date_attached",
        before_date_attachments,
        items.len(),
    );
    // Gap-aware pacing (ITCLOSE-05): primary admission is score-ordered, so
    // copy clusters where the transcript is dense and leaves long deserts.
    // The second pass promotes candidates that already carry certified word
    // timing and fit inside an uncovered interval. It runs after every dedup
    // and occlusion pass so a promoted card is not removed again, and before
    // the layout phases so the sealed plan is measured, not a transient set.
    let (paced_items, unpromoted, gap_promotions) =
        close_gaps(request, items, rejected, &mut decisions);
    items = paced_items;
    if gap_promotions > 0 {
        intake.gap_promoted += gap_promotions;
    }
    assign_entity_media(request, &mut items)?;
    // One state for every automatic phrase lane. Seeded from the items that
    // already carry an entrance, it makes recipes, pins and earlier lanes all
    // count as used; the split pass later reuses the same set instead of a
    // second local one. The state lives only for this compile call, so a replay
    // reproduces the same draws.
    motion_selection.observe_items(&items, &request.canvas.phrase_motion_families);
    // The short-phrase entrance is decided before coalescing: a phrase that
    // already carries a lane motion is chainable on its own terms, and the
    // renderer must never receive an IMPORTANT_PHRASE with an empty motion_id.
    assign_short_phrase_motions(&mut items, request, &mut motion_selection)?;
    // The long lane rotates one pool instead of per-length buckets, but the
    // rule is the same: the motion is decided before coalescing so the chain
    // segments that reach the renderer each carry their own entrance.
    assign_long_phrase_motions(&mut items, request, &mut motion_selection)?;
    // Date and metric cards rotate the same three certified families and use
    // the same plan-wide no-repeat rule. Without this pass each card was an
    // independent hash: two dates could show the same gesture and a short run
    // could never reach the typewriter family.
    assign_numeric_motions(&mut items, request);
    cascade(&mut items, request);
    // Overlap resolution is the last layout phase: it must see the final
    // admitted and cascaded set, never the pre-budget candidates. A map can
    // shorten an earlier map or shift/drop a colliding card, so items and the
    // intake accounting are re-sealed together afterwards.
    // Grouping already owns map windows before admission; overlap resolution
    // sees the final grouped item and its pin schedule here.
    reanchor_metrics_after_dates(request, &mut items);
    let before_overlap = items.len();
    items = resolve_overlaps(request, items, &mut decisions);
    record_drops(&mut intake, "overlap", before_overlap, items.len());
    // Exact date/number directives are hard editorial constraints. If ordinary
    // overlap resolution removed a required date card, restore it from the
    // certified spoken word boundary before the declared sequence is fused.
    for scene in &request.scenes {
        candidates::append_missing_exact_date_candidates(&mut items, scene, request);
    }
    let scene_ends = request
        .scenes
        .iter()
        .map(|scene| {
            (
                scene.id.clone(),
                scene.timeline_start_us.saturating_add(scene.duration_us),
            )
        })
        .collect::<BTreeMap<String, i64>>();
    items = coalesce_chained_overlays(items, request, &scene_ends);
    // Plain photos remain independent render items: the renderer used to draw
    // a chain's generic image segments as a simultaneous deck of cards
    // (verified on the r13 cut, three city photos stacked at 31 s). Captioned
    // entity cards are the exception: they carry an authored centered viewport
    // and a below-portrait caption before coalescing, so they fuse into one
    // image_chain. `normalize_image_presentation` only touches standalone
    // images, so the final chain segments keep their pinned geometry.
    normalize_image_presentation(request, &mut items)?;
    let image_windows = request
        .scenes
        .iter()
        .map(|scene| {
            (
                scene.id.clone(),
                [
                    scene.timeline_start_us,
                    scene.timeline_start_us.saturating_add(scene.duration_us),
                ],
            )
        })
        .collect::<BTreeMap<String, [i64; 2]>>();
    items = sequence_scene_image_windows(&image_windows, items);
    let before_leaks = items.len();
    items = append_light_leak_items(request, items);
    // Leaks are derived render items, not budget candidates, but the sealed
    // intake contract still requires every planned item to be accounted for.
    let added_leaks = items.len().saturating_sub(before_leaks) as i64;
    if added_leaks > 0 {
        intake.candidates += added_leaks;
        *intake
            .candidates_by_kind
            .entry("light_leak".to_string())
            .or_default() += added_leaks;
    }
    let before_presentation = items.len();
    items = apply_presentation(
        items,
        &request.plan.plan_id,
        &request.canvas.editorial_bullet_styles,
    );
    // The presentation split can create fragments after the phrase lanes ran.
    // They receive an entrance from the certified pool for their own length;
    // explicit ids are left untouched. The selection state is the same one the
    // lanes used, so a split fragment cannot repeat a gesture already assigned
    // earlier in the plan.
    assign_split_fragment_motions(&mut items, request, &mut motion_selection)?;
    apply_entity_badge_color(&mut items, &request.canvas.entity_badge_color);
    // The long-copy split turns one admitted phrase into multiple render
    // items. They are derived items, not new candidates, but the sealed
    // intake contract still requires every planned item to be accounted for.
    let added_by_presentation = items.len().saturating_sub(before_presentation) as i64;
    if added_by_presentation > 0 {
        intake.candidates += added_by_presentation;
        *intake
            .candidates_by_kind
            .entry("text_phrase".to_string())
            .or_default() += added_by_presentation;
    }
    // Coalescing re-lays a chain's segments after the map resolver has run, so
    // its window can cover an independently placed overlay. Reserve it here,
    // before the scene clamp, so the renderer can never hide the chain behind
    // a later image (or another chain) in the final composite.
    let before_chain_overlap = items.len();
    items =
        resolve_chain_overlaps_with_scene_ends_and_decisions(items, &scene_ends, &mut decisions);
    record_drops(
        &mut intake,
        "chain_overlap",
        before_chain_overlap,
        items.len(),
    );
    // A coalesced chain may absorb one copy of a phrase while a duplicate
    // candidate remains outside it. Resolve against the sealed segment windows.
    let before_chain_phrase_dedup = items.len();
    items = drop_phrases_duplicated_by_chain_segments(items, &mut decisions);
    record_drops(
        &mut intake,
        "duplicate_chain_phrase",
        before_chain_phrase_dedup,
        items.len(),
    );
    // Coalescing and the presentation pass can both extend a container past
    // its scene window (a fused chain lays segments out sequentially). The
    // seal is the last owner of the scene invariant, so clamp here instead of
    // letting `validate_for` reject the whole plan after the fact.
    items = clip_items_to_scene_bounds(items, request, &mut decisions);
    // QA gate: no entity card may overlap another centered text card. The
    // resolver above prevents this; fail closed if a later phase reintroduces
    // the condition (ITCLOSE-09).
    assert_no_entity_text_overlap(&items)?;
    stamp_missing_origins(&mut items);
    name_items_for_review(&mut items);
    // There is no post-plan promotion pass: a card that has a verified portrait
    // was built as `entity_image` by `append_entity_cards` and passed the same
    // admission, coalescing and clipping as every other item.
    finalize_intake(&mut intake, &items);
    let coverage = measure_coverage(
        request,
        validated.budgets().phrase_overlays,
        &items,
        gap_promotions,
    );
    let phrase_shortfall = build_phrase_shortfall(
        request,
        validated.budgets().phrase_overlays,
        &decisions,
        &unpromoted,
        &items,
    );
    let plan = seal(
        &validated,
        items,
        intake,
        recap.placements,
        decisions,
        coverage,
        phrase_shortfall,
    );
    let compiled = EditorialPlanV2Compiled {
        ok: true,
        schema_version: EDITORIAL_PLAN_V2_SCHEMA_VERSION.to_string(),
        plan,
    };
    compiled.validate_for(request)?;
    Ok(compiled)
}

fn clip_items_to_scene_bounds(
    items: Vec<PlanItemV2>,
    request: &EditorialPlanV2Request,
    decisions: &mut Vec<PlanDecisionV2>,
) -> Vec<PlanItemV2> {
    let windows: BTreeMap<&str, (i64, i64)> = request
        .scenes
        .iter()
        .map(|scene| {
            (
                scene.id.trim(),
                (
                    scene.timeline_start_us,
                    scene.timeline_start_us.saturating_add(scene.duration_us),
                ),
            )
        })
        .collect();
    let plan_end_us = windows.values().map(|(_, end)| *end).max().unwrap_or(0);
    items
        .into_iter()
        .filter_map(|mut item| {
            let Some(&(scene_start, scene_end)) = windows.get(item.scene_id.trim()) else {
                return Some(item);
            };
            if scene_end <= scene_start {
                return Some(item);
            }
            // A map carries the presentation window the resolver already
            // bounded to the plan; clipping it back to its scene would undo
            // the camera minimum (and make the tail clamp meaningless).
            let allowed_end = if item.kind.trim().eq_ignore_ascii_case("map") && plan_end_us > 0 {
                plan_end_us
            } else {
                scene_end
            };
            let (start_us, end_us) = item.window_us();
            let clipped_start = start_us.max(scene_start);
            let clipped_end = end_us.min(allowed_end);
            if clipped_end <= clipped_start {
                push_decision(decisions, STAGE_CLIP, REASON_CLIPPED_OUT, &item);
                return None;
            }
            item.start_us = clipped_start;
            item.duration_us = clipped_end - clipped_start;
            item.start_ms = clipped_start / 1_000;
            item.end_ms = (clipped_end + 999) / 1_000;
            if !clamp_chain_segments(&mut item, scene_start, scene_end) {
                push_decision(decisions, STAGE_CLIP, REASON_CLIPPED_OUT, &item);
                return None;
            }
            Some(item)
        })
        .collect()
}

/// Clamps a chain's segments to the scene and drops any segment that cannot
/// hold a readable window. A chain with fewer than two readable segments is no
/// longer a chain: it is dropped rather than rendered as a one-frame flash.
/// Returns false when the caller must drop the whole item.
fn clamp_chain_segments(item: &mut PlanItemV2, scene_start: i64, scene_end: i64) -> bool {
    let chain_item = crate::editorial_plan_v2::is_chain_kind(&item.kind);
    let (start_us, end_us, chain_count) = {
        let Some(params) = item.params.as_mut().and_then(Value::as_object_mut) else {
            return true;
        };
        let Some(original) = params
            .get("chain_segments")
            .and_then(Value::as_array)
            .cloned()
        else {
            return true;
        };
        let original_motions = params
            .get("chain_motions")
            .and_then(Value::as_array)
            .cloned();
        let mut kept = Vec::with_capacity(original.len());
        let mut kept_indices = Vec::with_capacity(original.len());
        for (index, segment) in original.iter().enumerate() {
            let Some(object) = segment.as_object() else {
                continue;
            };
            let Some(start_us) = object.get("start_us").and_then(Value::as_i64) else {
                continue;
            };
            let Some(duration_us) = object.get("duration_us").and_then(Value::as_i64) else {
                continue;
            };
            let clipped_start = start_us.max(scene_start);
            let clipped_end = start_us.saturating_add(duration_us).min(scene_end);
            let clipped_duration = clipped_end.saturating_sub(clipped_start);
            if clipped_duration <= 0 || (chain_item && clipped_duration < MIN_CHAIN_SEGMENT_US) {
                continue;
            }
            let mut object = object.clone();
            object.insert("start_us".to_string(), json!(clipped_start));
            object.insert("duration_us".to_string(), json!(clipped_duration));
            kept.push(Value::Object(object));
            kept_indices.push(index);
        }
        if chain_item && kept.len() < 2 {
            return false;
        }
        let kept_motions: Option<Vec<Value>> = original_motions.map(|motions| {
            kept_indices
                .iter()
                .filter_map(|index| motions.get(*index).cloned())
                .collect()
        });
        let start_us = kept
            .iter()
            .filter_map(|segment| segment.get("start_us").and_then(Value::as_i64))
            .min()
            .unwrap_or(item.start_us);
        let end_us = kept
            .iter()
            .filter_map(|segment| {
                let start = segment.get("start_us").and_then(Value::as_i64)?;
                let duration = segment.get("duration_us").and_then(Value::as_i64)?;
                start.checked_add(duration)
            })
            .max()
            .unwrap_or(start_us);
        let chain_count = kept.len();
        params.insert("chain_segments".to_string(), Value::Array(kept));
        if let Some(motions) = kept_motions {
            params.insert("chain_motions".to_string(), Value::Array(motions));
        }
        (start_us, end_us, chain_count)
    };
    if chain_item {
        if let Some(params) = item.params.as_mut().and_then(Value::as_object_mut) {
            params.insert("chain_count".to_string(), json!(chain_count));
        }
        item.start_us = start_us;
        item.duration_us = end_us.saturating_sub(start_us);
        item.start_ms = start_us / 1_000;
        item.end_ms = end_us.saturating_add(999) / 1_000;
    }
    true
}

fn seal(
    request: &ValidatedRequest<'_>,
    mut items: Vec<PlanItemV2>,
    intake: IntakeV2,
    recap_placements: i64,
    decisions: Vec<PlanDecisionV2>,
    coverage: CoverageV2,
    phrase_shortfall: PhraseShortfallV2,
) -> FinalPlanV2 {
    // Render keys are derived state, never planner input. The seal clears
    // them; Go recomputes a SHA-256 key from the finished document.
    for item in &mut items {
        item.render_key.clear();
    }
    let seal = request.seal();
    let scene_end_ms = request
        .scenes
        .iter()
        .map(|scene| (scene.timeline_start_us + scene.duration_us) / 1000)
        .max()
        .unwrap_or(0);
    let duration_ms = (seal.audio_duration_us / 1000).max(scene_end_ms);
    let recap_cards = count_marked_items(&items, "recap");
    let chart_cards = count_marked_items(&items, "chart");
    let chart_placements = count_chart_placements(request);
    FinalPlanV2 {
        schema_version: EDITORIAL_PLAN_V2_SCHEMA_VERSION.to_string(),
        plan_id: request.plan.plan_id.clone(),
        video_id: request.plan.video_id.clone(),
        project_id: request.plan.project_id.clone(),
        language: request.language.clone(),
        width: request.plan.width,
        height: request.plan.height,
        fps_num: request.plan.fps_num,
        fps_den: request.plan.fps_den,
        duration_ms,
        background: seal.background.clone(),
        items,
        recap_placements,
        recap_cards,
        chart_placements,
        chart_cards,
        timed_scenes: request
            .scenes
            .iter()
            .filter(|scene| scene.duration_us > 0)
            .count() as i64,
        intake,
        decisions,
        output_profile_id: seal.output_profile_id.clone(),
        coverage: Some(coverage),
        phrase_shortfall: Some(phrase_shortfall),
        editorial_compositions: micro_summary::build_local_micro_summaries(request),
    }
}

/// Counts the grounded numeric comparisons the chart lane can render, with the
/// same rules as `ChartPlacementsForScenes`: 2..6 strict values in one scene
/// and a window of at least two seconds. The items themselves are generated
/// by the chart lane; this is the placement count the sealed plan reports.
fn count_chart_placements(request: &EditorialPlanV2Request) -> i64 {
    let mut placements = 0_i64;
    for scene in &request.scenes {
        let Some(annotations) = scene.annotations.as_ref() else {
            continue;
        };
        let numbers = if annotations.chart_numbers.is_empty() {
            &annotations.numbers
        } else {
            &annotations.chart_numbers
        };
        let mut windows: Vec<(i64, i64)> = Vec::new();
        for number in numbers {
            if number.text.trim().is_empty() || number.start_us < 0 || number.duration_us <= 0 {
                continue;
            }
            if parse_chart_value(&number.text).is_none() {
                continue;
            }
            windows.push((
                number.start_us,
                number.start_us.saturating_add(number.duration_us),
            ));
            if windows.len() >= 6 {
                break;
            }
        }
        if windows.len() < 2 {
            continue;
        }
        let start = windows.iter().map(|window| window.0).min().unwrap_or(0);
        let end = windows.iter().map(|window| window.1).max().unwrap_or(0);
        if end > start && end - start >= 2_000_000 {
            placements += 1;
        }
    }
    placements
}

#[cfg(test)]
mod tests;
#[cfg(test)]
#[path = "visual_recipes_tests.rs"]
mod visual_recipes_tests;
