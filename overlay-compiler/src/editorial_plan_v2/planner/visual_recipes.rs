//! Lowering of `visual_recipe` / `visual_payload` onto templates the renderer
//! already certified.
//!
//! A recipe is not a new item kind. Each one either enriches the item that
//! already represents the fact (a number card gains its subject, a quote gains
//! its author, a phrase gains the archival-source entrance) or reorders items
//! that already exist (route pins). That keeps admission, overlap, budgets and
//! the Go seal unaware of the recipe vocabulary, and it makes a recipe that
//! cannot find its grounded item a no-op instead of a duplicate card.
//!
//! Timing always comes from an existing annotation or entity occurrence: the
//! payload carries the fact, never a window, so a recipe cannot invent one.

use super::super::request::SceneAnnotationsV2;
use super::*;

/// Applies every recipe of one scene, in producer priority order, to the items
/// appended for that scene only. `first` is the index where this scene started
/// contributing items. The legacy pair is consumed as the first element; a
/// producer that sends both forms does not apply the same fact twice.
#[cfg(test)]
pub(super) fn apply_visual_recipes(
    items: &mut Vec<PlanItemV2>,
    scene: &SceneV2,
    annotations: &SceneAnnotationsV2,
    request: &EditorialPlanV2Request,
    first: usize,
) {
    let mut selection = MotionSelectionState::default();
    apply_visual_recipes_with_state(items, scene, annotations, request, first, &mut selection);
}

/// The planner entry point: recipes draw from the plan-scoped selection state,
/// so a recipe cannot repeat a gesture another lane already spent (and the
/// lanes that run later see the recipe's picks as used). The wrapper above
/// exists only for tests that exercise one scene in isolation.
pub(super) fn apply_visual_recipes_with_state(
    items: &mut Vec<PlanItemV2>,
    scene: &SceneV2,
    annotations: &SceneAnnotationsV2,
    request: &EditorialPlanV2Request,
    first: usize,
    selection: &mut MotionSelectionState,
) {
    let recipe = annotations.visual_recipe.trim();
    let mut skip_first_listed = false;
    if !recipe.is_empty() {
        apply_visual_recipe(
            items,
            scene,
            recipe,
            annotations.visual_payload.as_ref(),
            request,
            first,
            selection,
        );
        skip_first_listed = annotations.visual_recipes.first().is_some_and(|spec| {
            spec.recipe.trim() == recipe && spec.payload == annotations.visual_payload
        });
    }
    for spec in annotations
        .visual_recipes
        .iter()
        .skip(usize::from(skip_first_listed))
    {
        apply_visual_recipe(
            items,
            scene,
            spec.recipe.trim(),
            spec.payload.as_ref(),
            request,
            first,
            selection,
        );
    }
}

fn apply_visual_recipe(
    items: &mut Vec<PlanItemV2>,
    scene: &SceneV2,
    recipe: &str,
    payload: Option<&Value>,
    request: &EditorialPlanV2Request,
    first: usize,
    selection: &mut MotionSelectionState,
) {
    let Some(payload) = payload else {
        return;
    };
    match recipe {
        "counter_odometer" => {
            apply_counter_odometer(items, scene, payload, request, first, selection)
        }
        "role_lower_third" => {
            append_role_lower_third(items, scene, payload, request);
        }
        "quote_attribution" => apply_quote_attribution(items, payload, first),
        "source_highlight" => apply_source_highlight(items, payload, first, request, selection),
        "route_map" => apply_route_order(items, payload, first),
        "relative_time_jump" => {
            apply_relative_time_jump(items, scene, payload, request, first, selection);
        }
        "cause_effect_card" => append_cause_effect_card(items, scene, payload, request, selection),
        "process_stepper" => append_process_stepper(items, scene, payload, request, selection),
        "entity_attribute_list" => append_entity_attribute_list(items, scene, payload, request),
        // TICKET-48 decision: these three stay validated-but-inert. Each needs
        // a layout the renderer does not certify, they fired in 3, 1 and 0 of
        // the 1,173 archived scenes, and rejecting them at validation would
        // fail a whole plan over a grounded fact. Go does not forward them.
        "relationship_graph" | "choropleth_value_map" | "lifespan_timeline" => {}
        // Unreachable for a validated request; validation owns the closed set.
        _ => {}
    }
}

/// Word window for a payload surface. The planner has certified word timing,
/// so a recipe can anchor its card without the producer inventing a window.
fn phrase_window(scene: &SceneV2, phrase: &str) -> Option<(i64, i64)> {
    let timing = scene.voiceover.as_ref()?.timing.as_ref()?;
    let query: Vec<String> = normalize(phrase)
        .split_whitespace()
        .map(str::to_string)
        .collect();
    if query.is_empty() {
        return None;
    }
    let mut tokens: Vec<(String, usize)> = Vec::new();
    for (index, word) in timing.words.iter().enumerate() {
        for token in normalize(&word.text).split_whitespace() {
            tokens.push((token.to_string(), index));
        }
    }
    if query.len() > tokens.len() {
        return None;
    }
    for start in 0..=tokens.len().saturating_sub(query.len()) {
        if query
            .iter()
            .enumerate()
            .all(|(offset, token)| tokens[start + offset].0 == *token)
        {
            let first = &timing.words[tokens[start].1];
            let last = &timing.words[tokens[start + query.len() - 1].1];
            return Some((
                scene.timeline_start_us + first.start_us,
                scene.timeline_start_us + last.end_us,
            ));
        }
    }
    None
}

/// `relative_time_jump`: a resolved date plus its spoken delta. It enriches the
/// date card the numeric lane already built, and only appends a card when the
/// scene has no date item at all. The second line is bounded like
/// `counter_odometer`, so a malformed label cannot become a wall of text.
fn apply_relative_time_jump(
    items: &mut Vec<PlanItemV2>,
    scene: &SceneV2,
    payload: &Value,
    request: &EditorialPlanV2Request,
    first: usize,
    selection: &mut MotionSelectionState,
) {
    let delta = text(payload, "delta_label");
    let resolved = text(payload, "resolved_date");
    if delta.is_empty() || resolved.is_empty() {
        return;
    }
    let date_pool = date_motion_pool(request);
    if delta.chars().count() > 18 || resolved.chars().count() > 24 {
        return;
    }
    let resolved_norm = normalize(resolved);
    let year_norm = normalize(resolved.get(..4).unwrap_or(resolved));
    let surface_norm = normalize(text(payload, "surface"));
    let existing = items.iter_mut().skip(first).find(|item| {
        if item.kind != "number" {
            return false;
        }
        let value = normalize(&item.text);
        value == resolved_norm
            || (!resolved_norm.is_empty() && value.contains(&resolved_norm))
            || (year_norm.len() == 4 && value.contains(&year_norm))
            || (!surface_norm.is_empty() && value == surface_norm)
    });
    if let Some(item) = existing {
        if item.text.contains('\n') || item.text.trim().is_empty() {
            return;
        }
        item.text = format!("{}\n{delta}", item.text.trim());
        item.template_id = crate::editorial_plan_v2::TEMPLATE_TIMELINE_DATE_CARD.to_string();
        if item.motion_id.trim().is_empty() {
            if let Some(motion) = choose_from_pool(
                selection,
                &date_pool,
                request,
                &scene.id,
                &item.id,
                "recipe_relative_time_jump",
            ) {
                item.motion_id = motion;
                mark_motion_origin(item, ORIGIN_AUTO);
            }
        }
        return;
    }
    let Some((start_us, end_us)) = phrase_window(scene, text(payload, "surface")) else {
        return;
    };
    let duration = (end_us - start_us).max(2_200_000);
    let mut item = scene_item(
        format!("{}-recipe-relative-time", scene.id),
        scene,
        "number",
        crate::editorial_plan_v2::TEMPLATE_TIMELINE_DATE_CARD,
        start_us,
        duration,
        format!("{resolved}\n{delta}"),
    );
    item.params = Some(json!({"position": "center", "style": "date"}));
    if let Some(motion) = choose_from_pool(
        selection,
        &date_pool,
        request,
        &scene.id,
        &item.id,
        "recipe_relative_time_jump",
    ) {
        item.motion_id = motion;
        mark_motion_origin(&mut item, ORIGIN_AUTO);
    }
    items.push(item);
}

/// `cause_effect_card`: one certified phrase card with both grounded slots.
/// The card is skipped when an existing phrase already names both members, so
/// the recipe never duplicates the sentence it explains.
fn append_cause_effect_card(
    items: &mut Vec<PlanItemV2>,
    scene: &SceneV2,
    payload: &Value,
    request: &EditorialPlanV2Request,
    selection: &mut MotionSelectionState,
) {
    let cause = text(payload, "cause_text");
    let effect = text(payload, "effect_text");
    if cause.is_empty() || effect.is_empty() {
        return;
    }
    if cause.chars().count() > 48 || effect.chars().count() > 48 {
        return;
    }
    let cause_norm = normalize(cause);
    let effect_norm = normalize(effect);
    if items.iter().any(|item| {
        item.kind == "text_phrase"
            && normalize(&item.text).contains(&cause_norm)
            && normalize(&item.text).contains(&effect_norm)
    }) {
        return;
    }
    let evidence = text(payload, "cause_evidence");
    let Some((start_us, end_us)) =
        phrase_window(scene, evidence).or_else(|| phrase_window(scene, cause))
    else {
        return;
    };
    let mut item = scene_item(
        format!("{}-recipe-cause-effect", scene.id),
        scene,
        "text_phrase",
        "IMPORTANT_PHRASE",
        start_us,
        (end_us - start_us).max(2_500_000),
        format!("CAUSA: {cause}\n→ EFFETTO: {effect}"),
    );
    let frames = item_duration_frames(&item, request);
    item.motion_id = choose_recipe_motion(
        selection,
        request,
        &scene.id,
        &item.id,
        "recipe_cause_effect",
        &item.text,
        frames,
    )
    .unwrap_or_default();
    item.params = Some(json!({"priority": 0.8, "presentation_role": "cause_effect"}));
    mark_motion_origin(&mut item, ORIGIN_AUTO);
    mark_recipe_phrase_selection(&mut item, request);
    items.push(item);
}

/// `process_stepper`: one numbered phrase per grounded step, each anchored to
/// the words that state it. A step with no certified window is dropped rather
/// than placed on an invented beat; the existing coalescer can fuse the cards
/// into the certified `PHRASE_CHAIN` when they are close enough.
fn append_process_stepper(
    items: &mut Vec<PlanItemV2>,
    scene: &SceneV2,
    payload: &Value,
    request: &EditorialPlanV2Request,
    selection: &mut MotionSelectionState,
) {
    let Some(steps) = payload.get("steps").and_then(Value::as_array) else {
        return;
    };
    if !(2..=6).contains(&steps.len()) {
        return;
    }
    for (index, step) in steps.iter().enumerate() {
        let label = step
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        let evidence = step
            .get("evidence")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .unwrap_or(label);
        if label.is_empty() {
            continue;
        }
        let label: String = label.chars().take(64).collect();
        if items
            .iter()
            .any(|item| item.kind == "text_phrase" && normalize(&item.text) == normalize(&label))
        {
            continue;
        }
        let Some((start_us, end_us)) =
            phrase_window(scene, evidence).or_else(|| phrase_window(scene, &label))
        else {
            continue;
        };
        let mut item = scene_item(
            format!("{}-recipe-step-{}", scene.id, index + 1),
            scene,
            "text_phrase",
            "IMPORTANT_PHRASE",
            start_us,
            (end_us - start_us).max(1_800_000),
            format!("{}. {label}", index + 1),
        );
        let frames = item_duration_frames(&item, request);
        item.motion_id = choose_recipe_motion(
            selection,
            request,
            &scene.id,
            &item.id,
            "recipe_process_step",
            &item.text,
            frames,
        )
        .unwrap_or_default();
        item.params = Some(json!({"priority": 0.79, "presentation_role": "process_step"}));
        mark_motion_origin(&mut item, ORIGIN_AUTO);
        mark_recipe_phrase_selection(&mut item, request);
        items.push(item);
    }
}

fn text<'a>(payload: &'a Value, key: &str) -> &'a str {
    payload
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
}

/// Case- and punctuation-insensitive form used only to match two surfaces that
/// the producer and the renderer may have quoted slightly differently.
fn normalize(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut space = false;
    for ch in value.chars() {
        if ch.is_alphanumeric() {
            if space && !out.is_empty() {
                out.push(' ');
            }
            out.extend(ch.to_lowercase());
            space = false;
        } else {
            space = true;
        }
    }
    out
}

/// A counter card is the same annotation the numeric lane already built, with
/// the metric subject as a second line. Matching the existing number item is
/// what prevents a second overlay for the same value.
fn apply_counter_odometer(
    items: &mut [PlanItemV2],
    scene: &SceneV2,
    payload: &Value,
    request: &EditorialPlanV2Request,
    first: usize,
    selection: &mut MotionSelectionState,
) {
    let subject = text(payload, "subject_label");
    if subject.is_empty() || subject.chars().count() > 32 {
        return;
    }
    let Some(value) = payload.get("value").and_then(Value::as_f64) else {
        return;
    };
    let Some(item) = items
        .iter_mut()
        .skip(first)
        .find(|item| item.kind == "number" && numeric_surface_matches(&item.text, value))
    else {
        return;
    };
    // A second recipe for the same value enriches the same card again unless
    // the already-rendered two-line form is left alone.
    if item.text.contains('\n') {
        return;
    }
    let value_line = item.text.trim();
    if value_line.is_empty() || value_line.chars().count() > 18 {
        return;
    }
    item.text = format!("{value_line}\n{subject}");
    item.template_id = "METRIC_STAT_CARD".to_string();
    // An explicit entrance wins: the recipe enriches the card, it does not
    // re-animate a motion the producer pinned (ANIMRAND-09).
    if item.motion_id.trim().is_empty() {
        let metric_pool = metric_motion_pool(request);
        if let Some(motion) = choose_from_pool(
            selection,
            &metric_pool,
            request,
            &scene.id,
            &item.id,
            "recipe_counter_odometer",
        ) {
            item.motion_id = motion;
            mark_motion_origin(item, ORIGIN_AUTO);
        }
    }
    let mut params = item
        .params
        .take()
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default();
    params.insert("position".to_string(), json!("center"));
    params.insert("style".to_string(), json!("stat"));
    params.insert("font_size_px".to_string(), json!(110.0));
    item.params = Some(Value::Object(params));
}

/// The first number in a rendered numeric surface. Currency symbols and
/// thousands separators are ignored; the comparison is exact enough to bind a
/// recipe to its own annotation and loose enough not to care about locale.
fn numeric_surface_matches(surface: &str, value: f64) -> bool {
    let raw: String = surface
        .chars()
        .filter(|ch| ch.is_ascii_digit() || matches!(ch, '.' | ',' | '-'))
        .collect();
    if raw.is_empty() {
        return false;
    }
    // The same digits can be grouped Italian-style (1.234,5) or English-style
    // (1,234.5); try both readings instead of assuming the plan's locale.
    let variants = [
        raw.clone(),
        raw.replace('.', "").replace(',', "."),
        raw.replace(',', ""),
    ];
    variants
        .iter()
        .filter_map(|candidate| candidate.parse::<f64>().ok())
        .any(|parsed| (parsed - value).abs() < 1e-6)
}

/// A role card is the one recipe that owns a new item: it is a lower third,
/// which is a certified template the producer simply never emitted. Timing is
/// the person's own occurrence in the canonical entity timeline.
fn append_role_lower_third(
    items: &mut Vec<PlanItemV2>,
    scene: &SceneV2,
    payload: &Value,
    request: &EditorialPlanV2Request,
) {
    let person = text(payload, "person_label");
    let role = text(payload, "role_surface");
    if person.is_empty() || role.is_empty() {
        return;
    }
    if person.chars().count() > 48 || role.chars().count() > 48 {
        return;
    }
    if items
        .iter()
        .any(|item| item.kind == "lower_third" && normalize(&item.text) == normalize(person))
    {
        return;
    }
    let organization = text(payload, "organization_label");
    let role_line = if organization.is_empty() {
        role.to_string()
    } else {
        format!("{role}, {organization}")
    };
    let person_id = text(payload, "person_id");
    let Some((start_us, duration_us)) = entity_window(scene, request, person, person_id) else {
        return;
    };
    let mut item = scene_item(
        format!("{}-recipe-lower-third", scene.id),
        scene,
        "lower_third",
        "LOWER_THIRD",
        start_us,
        duration_us,
        format!("{person}\n{role_line}"),
    );
    item.params = Some(json!({
        "position": "lower_third",
        "priority": 0.86,
    }));
    items.push(item);
}

/// A grouped person card lowers to the certified `LOWER_THIRD` template: the
/// name on the first line and the ontology-labeled attributes on the second.
/// One card per person, timed by that person's own occurrence; it never
/// competes with a role lower third for the same name.
fn append_entity_attribute_list(
    items: &mut Vec<PlanItemV2>,
    scene: &SceneV2,
    payload: &Value,
    request: &EditorialPlanV2Request,
) {
    let person = text(payload, "entity_label");
    let person_id = text(payload, "entity_id");
    let Some(lines) = payload.get("lines").and_then(Value::as_array) else {
        return;
    };
    let lines: Vec<&str> = lines
        .iter()
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|line| !line.is_empty() && line.chars().count() <= 48)
        .collect();
    if person.is_empty() || person.chars().count() > 48 || lines.len() < 2 || lines.len() > 6 {
        return;
    }
    let details = lines.join(" · ");
    if details.chars().count() > 96 {
        return;
    }
    if items.iter().any(|item| {
        item.kind == "lower_third" && normalize(&item.text).starts_with(&normalize(person))
    }) {
        return;
    }
    let Some((start_us, duration_us)) = entity_window(scene, request, person, person_id) else {
        return;
    };
    let mut item = scene_item(
        format!("{}-recipe-attribute-list", scene.id),
        scene,
        "lower_third",
        "LOWER_THIRD",
        start_us,
        duration_us,
        format!("{person}\n{details}"),
    );
    item.params = Some(json!({
        "position": "lower_third",
        "priority": 0.84,
    }));
    items.push(item);
}

/// Finds the person's spoken window: the canonical entity occurrence first,
/// then a phrase that names them. No match means no card.
fn entity_window(
    scene: &SceneV2,
    request: &EditorialPlanV2Request,
    person: &str,
    person_id: &str,
) -> Option<(i64, i64)> {
    let timeline = request.entity_timeline.as_ref()?;
    let occurrences = &timeline
        .scenes
        .iter()
        .find(|entry| entry.scene_id == scene.id)?
        .entities;
    let occurrence = occurrences.iter().find(|entity| {
        (!person_id.is_empty()
            && (entity.entity_id == person_id || entity.canonical_entity_id == person_id))
            || entity.name.eq_ignore_ascii_case(person)
    })?;
    let start = if occurrence.audio_end_us > occurrence.audio_start_us {
        occurrence.audio_start_us
    } else {
        occurrence
            .timeline_start_us
            .max(scene.timeline_start_us)
            .saturating_add(occurrence.local_start_us)
    };
    let end = if occurrence.audio_end_us > occurrence.audio_start_us {
        occurrence.audio_end_us
    } else {
        start.saturating_add(occurrence.local_end_us - occurrence.local_start_us)
    };
    let duration = (end - start).max(2_500_000);
    Some((start, duration))
}

/// Credits the quote item that already exists. Appending the speaker to a
/// duplicate quote card would show the line twice, so an unmatched quote is
/// left untouched.
fn apply_quote_attribution(items: &mut [PlanItemV2], payload: &Value, first: usize) {
    let quote = normalize(text(payload, "quote_text"));
    let author = text(payload, "author_label");
    if quote.is_empty() || author.is_empty() {
        return;
    }
    let role = text(payload, "role_surface");
    let Some(item) = items
        .iter_mut()
        .skip(first)
        .find(|item| item.kind == "quote" && surfaces_overlap(&normalize(&item.text), &quote))
    else {
        return;
    };
    let credit = if role.is_empty() {
        author.to_string()
    } else {
        format!("{author}, {role}")
    };
    if credit.chars().count() > 60 {
        return;
    }
    // A quote gains one attribution; a repeated recipe must not stack credits.
    if item.text.contains("\n— ") {
        return;
    }
    item.text = format!("{}\n— {credit}", item.text.trim());
}

fn surfaces_overlap(left: &str, right: &str) -> bool {
    !left.is_empty()
        && !right.is_empty()
        && (left == right || left.contains(right) || right.contains(left))
}

/// Pins the certified archival-source entrance on the phrase or quote that
/// names the outlet. No new card: the sentence the viewer already sees is the
/// one that gains the emphasis.
fn apply_source_highlight(
    items: &mut [PlanItemV2],
    payload: &Value,
    first: usize,
    request: &EditorialPlanV2Request,
    selection: &mut MotionSelectionState,
) {
    let source = normalize(text(payload, "source_label"));
    let highlight = normalize(text(payload, "highlight_text"));
    if source.is_empty() {
        return;
    }
    let Some(item) = items.iter_mut().skip(first).find(|item| {
        matches!(item.kind.as_str(), "text_phrase" | "quote")
            && (normalize(&item.text).contains(&source)
                || (!highlight.is_empty() && normalize(&item.text) == highlight))
    }) else {
        return;
    };
    // A highlight is an emphasis, not a fixed recipe id: draw from the
    // certified `phrase.documentary` group so two source hits in one run do not
    // repeat the same gesture (ANIMRAND-05). A pinned entrance still wins.
    if item.motion_id.trim().is_empty() {
        let pool: Vec<&str> = request
            .canvas
            .source_highlight_motions
            .iter()
            .map(String::as_str)
            .collect();
        if let Some(motion) = choose_from_pool(
            selection,
            &pool,
            request,
            &item.scene_id,
            &item.id,
            "recipe_source_highlight",
        ) {
            item.motion_id = motion;
            mark_motion_origin(item, ORIGIN_AUTO);
            mark_recipe_phrase_selection(item, request);
        }
    }
}

/// Pool compatible with a recipe card's visible copy: the certified bucket for
/// its word count, or the long-phrase pool for 6+ words. The planner never
/// invents a width-specific list here.
fn recipe_motion_pool<'a>(request: &'a EditorialPlanV2Request, text: &str) -> Vec<&'a str> {
    let words = word_count(text);
    if words == 0 {
        return Vec::new();
    }
    if words <= 5 {
        request
            .canvas
            .short_phrase_motions_by_word
            .get(&words.to_string())
            .map(|bucket| bucket.iter().map(String::as_str).collect())
            .unwrap_or_default()
    } else {
        request
            .canvas
            .long_phrase_motions
            .iter()
            .map(String::as_str)
            .collect()
    }
}

fn choose_recipe_motion(
    selection: &mut MotionSelectionState,
    request: &EditorialPlanV2Request,
    scene_id: &str,
    item_id: &str,
    family: &str,
    text: &str,
    frames: i64,
) -> Option<String> {
    let pool = drop_duration_incompatible(recipe_motion_pool(request, text), request, frames);
    choose_from_pool(selection, &pool, request, scene_id, item_id, family)
}

/// Draws a recipe entrance from the plan-scoped state: the same creative seed,
/// the same anti-repeat set and the same family balance as the phrase lanes.
/// A recipe is an automatic lane, so it must not keep its own independent
/// rotation (ANIMRAND-07, PHRASEMOT-04).
/// Stamps the same selection evidence as the phrase lanes on a recipe phrase.
/// Recipes share the plan state; the evidence makes their automatic choices
/// auditable and records the catalog they were drawn from.
fn mark_recipe_phrase_selection(item: &mut PlanItemV2, request: &EditorialPlanV2Request) {
    let policy = PhraseFamilyPolicy::parse(&request.canvas.phrase_motion_family_policy)
        .unwrap_or(PhraseFamilyPolicy::Auto);
    mark_motion_selection(
        item,
        &request.canvas.phrase_motion_families,
        policy,
        &request.canvas.animation_catalog_digest,
    );
}

fn choose_from_pool(
    selection: &mut MotionSelectionState,
    pool: &[&str],
    request: &EditorialPlanV2Request,
    scene_id: &str,
    item_id: &str,
    family: &str,
) -> Option<String> {
    let mut ordered: Vec<&str> = Vec::with_capacity(pool.len());
    let mut seen = BTreeSet::new();
    for id in pool.iter().copied() {
        if seen.insert(id) {
            ordered.push(id);
        }
    }
    if ordered.is_empty() {
        return None;
    }
    let seed = creative_seed(request);
    let start = seeded_index(&seed, scene_id, item_id, family, ordered.len()).unwrap_or(0);
    selection.choose(&ordered, start).map(str::to_string)
}

/// Route pins are the scene's existing map items, reordered to the waypoint
/// order the payload carries. `map_groups` later groups them in plan order, so
/// the order here is the pin order on screen.
fn apply_route_order(items: &mut [PlanItemV2], payload: &Value, first: usize) {
    let stops: Vec<String> = payload
        .get("stops")
        .and_then(Value::as_array)
        .map(|stops| {
            stops
                .iter()
                .filter_map(|stop| stop.get("name").and_then(Value::as_str))
                .map(normalize)
                .collect()
        })
        .unwrap_or_default();
    if stops.len() < 2 {
        return;
    }
    let mut positions: Vec<usize> = (first..items.len())
        .filter(|&index| items[index].kind == "map")
        .collect();
    if positions.len() < 2 {
        return;
    }
    let mut ordered: Vec<PlanItemV2> = positions
        .iter()
        .map(|&index| items[index].clone())
        .collect();
    ordered.sort_by_key(|item| {
        let label = item
            .map
            .as_ref()
            .and_then(|map| map.get("label"))
            .and_then(Value::as_str)
            .map(normalize)
            .unwrap_or_default();
        stops
            .iter()
            .position(|stop| *stop == label)
            .unwrap_or(usize::MAX)
    });
    for (position, item) in positions.drain(..).zip(ordered) {
        items[position] = item;
    }
}
