use super::*;

pub(crate) fn append_editorial(
    items: &mut Vec<PlanItemV2>,
    scene: &SceneV2,
    editorial: &crate::editorial_plan_v2::response::EditorialPlanV2Response,
) {
    let Some(phrases) = editorial.scene_phrases.get(&scene.id) else {
        return;
    };
    let title = phrases
        .iter()
        .find(|phrase| phrase.presentation_role == "scene_title");
    // The editorial projection can return several grounded scene bullets.
    // Selecting only the first one per scene discarded the rest before
    // admission, so raising phrase/image budgets could not create the
    // requested overlay density. Keep the candidates and let the canonical
    // run and per-scene budgets make the selection.
    let bullets = phrases
        .iter()
        .filter(|phrase| phrase.presentation_role == "scene_bullet");
    let chapter = phrases
        .iter()
        .find(|phrase| phrase.presentation_role == "chapter_bullet");
    // The authored chapter title opens the chapter. It is editorial
    // authorship, so it is a card of its own even when it is a two-word
    // title: the short-phrase word floor does not apply to it.
    let chapter_title = phrases
        .iter()
        .find(|phrase| phrase.presentation_role == crate::CHAPTER_TITLE_ROLE);
    let mut selected = Vec::new();
    selected.extend(title);
    selected.extend(bullets);
    selected.extend(chapter);
    selected.extend(chapter_title);
    for (ordinal, phrase) in selected.into_iter().enumerate() {
        if phrase.presentation_role != crate::CHAPTER_TITLE_ROLE
            && !scene.short_phrase_overlay
            && word_count(&phrase.text) < 3
        {
            // Go filters every phrase lane through `phrasesAtLeastThreeWords`
            // after the editorial projection. A two-word title is not a
            // renderable block overlay unless the scene explicitly owns the
            // short-phrase lane.
            continue;
        }
        let role = phrase.presentation_role.as_str();
        let mut item = scene_item(
            format!("{}-editorial-{ordinal}", scene.id),
            scene,
            "text_phrase",
            "IMPORTANT_PHRASE",
            phrase.start_us,
            phrase.duration_us,
            phrase.text.clone(),
        );
        item.params = Some(json!({
            "editorial_role": role,
            "editorial_candidate": phrase.candidate,
            "priority": phrase.score,
            // The projection grounded this phrase on certified transcript
            // timing, so the gap-aware pacing pass may promote it into a
            // desert. An unanchored phrase is never placed at a guess.
            "timing_anchor": if scene_has_word_timing(scene) {
                "word_timing"
            } else {
                "none"
            },
        }));
        items.push(item);
    }
}

/// True for the candidates the chapter lane owns. A `chapter_only` scene keeps
/// only these; every other lane is suppressed there.
pub(crate) fn is_chapter_item(item: &PlanItemV2) -> bool {
    item.params
        .as_ref()
        .and_then(|params| params.get("editorial_role"))
        .and_then(Value::as_str)
        .is_some_and(|role| matches!(role, "chapter_title" | "chapter_bullet"))
}

pub(crate) fn append_annotations(
    items: &mut Vec<PlanItemV2>,
    scene: &SceneV2,
    annotations: &crate::editorial_plan_v2::request::SceneAnnotationsV2,
    request: &EditorialPlanV2Request,
) {
    for (index, phrase) in annotations.phrases.iter().enumerate() {
        if !phrase.presentation_role.is_empty() {
            continue; // editorial projection owns title/bullet candidates
        }
        if !scene.short_phrase_overlay && word_count(&phrase.text) < 3 {
            continue;
        }
        items.push(text_item(
            scene,
            "phrase",
            index,
            phrase,
            "text_phrase",
            "IMPORTANT_PHRASE",
        ));
    }
    for (index, keyword) in annotations.keywords.iter().enumerate() {
        items.push(text_item(
            scene,
            "word",
            index,
            keyword,
            "important_word",
            "IMPORTANT_WORD",
        ));
    }
    for (index, quote) in annotations.quotes.iter().enumerate() {
        items.push(text_item(scene, "quote", index, quote, "quote", "QUOTE"));
    }
    for (index, brand) in annotations.brand_texts.iter().enumerate() {
        items.push(text_item(
            scene,
            "brand",
            index,
            brand,
            "brand_text",
            "logo_default",
        ));
    }
    for (index, number) in annotations.numbers.iter().enumerate() {
        if let Some(item) = number_item(scene, index, number, request) {
            items.push(item);
        }
    }
    for (index, number) in annotations.chart_numbers.iter().enumerate() {
        let mut item = text_item(scene, "chart-number", index, number, "number", "NUMBER");
        if let Some(params) = item.params.as_mut().and_then(Value::as_object_mut) {
            params.insert("chart".to_string(), json!(true));
        }
        items.push(item);
    }
    for (index, image) in annotations.images.iter().enumerate() {
        append_image(items, scene, "image", index, image, "IMAGE_OVERLAY");
    }
    for (index, product) in annotations.products.iter().enumerate() {
        append_image(items, scene, "product", index, product, "PRODUCT");
    }
    for (index, logo) in annotations.logos.iter().enumerate() {
        append_image(items, scene, "logo", index, logo, "LOGO");
    }
    for (index, map) in annotations.maps.iter().enumerate() {
        append_map(items, scene, index, map);
    }
}

/// Routes a grounded numeric surface to its certified presentation family.
///
/// Dates are capped at the owning scene and kept on screen for the same
/// five-second target as the Go planner; a date with less than two readable
/// seconds left is dropped before admission instead of consuming a slot.
/// `42`-style values use the metric card family. Chart numbers stay separate
/// candidates and are lowered by the chart lane.
/// Certified numeric presentation lanes. Template, motion lane and typography
/// travel together, so a new family is one variant instead of another
/// `is_date || is_metric` chain in the middle of the item builder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NumericLane {
    Date,
    Metric,
    Plain,
}

impl NumericLane {
    fn classify(annotation_type: &str, text: &str) -> Self {
        let family = annotation_type.trim().to_ascii_uppercase();
        if matches!(family.as_str(), "DATE" | "TIME") || looks_like_year(text) {
            Self::Date
        } else if matches!(
            family.as_str(),
            "NUMBER"
                | "NUM"
                | "CARDINAL"
                | "ORDINAL"
                | "MONEY"
                | "PERCENT"
                | "PERCENTAGE"
                | "METRIC"
                | "METRICS"
                | "STATISTIC"
                | "STATISTICS"
                | "QUANTITY"
        ) {
            Self::Metric
        } else {
            Self::Plain
        }
    }

    fn template_id(self) -> &'static str {
        match self {
            Self::Date => crate::editorial_plan_v2::TEMPLATE_TIMELINE_DATE_CARD,
            Self::Metric => "METRIC_STAT_CARD",
            Self::Plain => "NUMBER",
        }
    }

    /// `(animation_counts key, seed family)` for the seeded motion sampler.
    pub(crate) fn motion_lane(self) -> Option<(&'static str, &'static str)> {
        match self {
            Self::Date => Some(("timeline_date", "date_presentation")),
            Self::Metric => Some(("metric_stat", "metric_presentation")),
            Self::Plain => None,
        }
    }

    pub(crate) fn motion_pool(self, request: &EditorialPlanV2Request) -> Vec<&str> {
        match self {
            Self::Date => super::date_motion_pool(request),
            Self::Metric => super::metric_motion_pool(request),
            Self::Plain => Vec::new(),
        }
    }

    fn font_size(self) -> f64 {
        match self {
            Self::Date | Self::Metric => 140.0,
            Self::Plain => 112.0,
        }
    }
}

fn looks_like_year(text: &str) -> bool {
    let text = text.trim();
    text.len() == 4 && text.bytes().all(|byte| byte.is_ascii_digit())
}

/// A metric card that lives less than this is a flash, not a readable stat.
/// Keep it below the shortest grounded spoken spans so adjacent statistics do
/// not overlap after each is stretched to a generic 1.5-second hold.
const METRIC_MIN_HOLD_US: i64 = 600_000;

/// A date card needs at least this much screen time to be read. A date spoken
/// closer to the scene end is moved earlier inside the same scene instead of
/// being dropped: the audience has just heard the date, so hiding it loses the
/// fact. The move never crosses the scene boundary, so it cannot bleed into a
/// post-segment coda.
const DATE_CARD_MIN_HOLD_US: i64 = 2_000_000;

/// The preferred hold for a date card; the card is clamped to the scene end.
const DATE_CARD_TARGET_HOLD_US: i64 = 5_000_000;

/// Bare number words carry no quantitative context: the Italian "due" was
/// admitted as METRIC_STAT_CARD for 125 ms (ITCLOSE-05). A numeral with a unit
/// ("due milioni") or a digit is still a metric.
const ISOLATED_NUMERAL_WORDS: &[&str] = &[
    "zero",
    "uno",
    "una",
    "due",
    "tre",
    "quattro",
    "cinque",
    "sei",
    "sette",
    "otto",
    "nove",
    "dieci",
    "undici",
    "dodici",
    "tredici",
    "quattordici",
    "quindici",
    "sedici",
    "diciassette",
    "diciotto",
    "diciannove",
    "venti",
    "trenta",
    "quaranta",
    "cinquanta",
    "sessanta",
    "settanta",
    "ottanta",
    "novanta",
    "cento",
    "mille",
    "mila",
    "milione",
    "milioni",
    "miliardo",
    "miliardi",
    "primo",
    "prima",
    "secondo",
    "seconda",
    "terzo",
    "terza",
    "quarto",
    "quarta",
    "quinto",
    "quinta",
    "sesto",
    "settimo",
    "ottavo",
    "nono",
    "decimo",
];

fn isolated_lexical_numeral(text: &str) -> bool {
    let mut words = text.split_whitespace();
    let Some(word) = words.next() else {
        return false;
    };
    if words.next().is_some() {
        return false;
    }
    let normalized = word
        .trim_matches(|c: char| !c.is_alphanumeric())
        .to_lowercase();
    ISOLATED_NUMERAL_WORDS.contains(&normalized.as_str())
}

pub(crate) fn number_item(
    scene: &SceneV2,
    _index: usize,
    annotation: &TimedAnnotationV2,
    _request: &EditorialPlanV2Request,
) -> Option<PlanItemV2> {
    let lane = NumericLane::classify(&annotation.annotation_type, &annotation.text);
    let scene_end = scene.timeline_start_us.saturating_add(scene.duration_us);
    let mut start_us = annotation.start_us.max(scene.timeline_start_us);
    if lane == NumericLane::Date {
        // A date spoken in the last two seconds of a scene used to be dropped
        // before admission, so the fact disappeared from the video even though
        // the audience had just heard it. Move the card earlier inside the
        // same scene instead: it keeps a readable hold and never crosses the
        // scene boundary (where a post-segment coda may start).
        if scene_end.saturating_sub(start_us) < DATE_CARD_MIN_HOLD_US {
            let shifted = scene_end.saturating_sub(DATE_CARD_MIN_HOLD_US);
            if shifted < scene.timeline_start_us {
                return None;
            }
            start_us = shifted;
        }
    }
    if lane == NumericLane::Metric {
        if isolated_lexical_numeral(&annotation.text) {
            return None;
        }
        // The scene boundary is authoritative, like date cards: a metric that
        // starts near the end keeps the readable remainder instead of being
        // dropped. Below 600 ms the card is not readable at all.
        if scene_end.saturating_sub(start_us) < 600_000 {
            return None;
        }
    }
    let id = go_item_id(&scene.id, "number", &annotation.text);
    let mut item = scene_item(
        id.clone(),
        scene,
        "number",
        lane.template_id(),
        start_us,
        annotation.duration_us.max(0),
        annotation.text.clone(),
    );
    // A metric keeps a readable hold even when the annotation was a word
    // fragment. The old path copied annotation.duration_us raw, so "due" was
    // a 125 ms card; the floor is applied above, before the item is built.
    // Motion selection is a plan-wide rotation (see assign_numeric_motions):
    // choosing it here, one item at a time, let two date cards repeat the same
    // gesture and never guaranteed a typewriter entrance in a short run.
    if lane == NumericLane::Date {
        item.duration_us = item
            .duration_us
            .max(DATE_CARD_TARGET_HOLD_US)
            .min(scene_end.saturating_sub(item.start_us));
        item.end_ms = (item.start_us + item.duration_us + 999) / 1000;
    } else if lane == NumericLane::Metric {
        item.duration_us = item
            .duration_us
            .max(METRIC_MIN_HOLD_US)
            .min(scene_end.saturating_sub(item.start_us));
        item.end_ms = (item.start_us + item.duration_us + 999) / 1000;
    }
    item.params = Some(json!({
        "position": "center",
        "style": "stat",
        "priority": annotation.score,
        "font_size_px": lane.font_size(),
    }));
    Some(item)
}

#[cfg(test)]
mod numeric_lane_tests {
    use super::NumericLane;

    #[test]
    fn bare_four_digit_years_use_the_date_lane_even_when_tagged_as_numbers() {
        assert_eq!(NumericLane::Date, NumericLane::classify("NUMBER", "1989"));
        assert_eq!(NumericLane::Date, NumericLane::classify("NUMBER", " 1995 "));
        assert_eq!(NumericLane::Metric, NumericLane::classify("NUMBER", "95"));
        assert_eq!(
            NumericLane::Metric,
            NumericLane::classify("NUMBER", "2023 persone")
        );
    }
}

#[derive(Serialize)]
pub(crate) struct PresetSeed<'a> {
    pub(crate) job_fingerprint: &'a str,
    pub(crate) scene_id: &'a str,
    pub(crate) semantic_id: &'a str,
    pub(crate) preset_family: &'a str,
}

/// Mirrors Go's `DeterministicPresetSampler`: a SHA-256 over the stable JSON
/// seed maps its first eight bytes onto the candidate list. This is the one
/// sampler used by date cards, light leaks and every seeded presentation
/// choice; wall-clock time never participates.
/// Assigns the short-phrase entrance to every 1-5-word phrase that carries
/// none.
///
/// The lane used to be written by the Go producer and was retired with its
/// selectors, which left `motion_id` empty on the wire: the renderer then fell
/// back to the preset's single motion and every phrase looked identical. The
/// pin is authoritative; with no pin the item rotates the certified bucket for
/// its own word count, seeded by (plan, scene, item) so a replay picks the same
/// motion.
///
/// Editorial titles and bullets are part of the lane. They were left to a
/// separate pin contract, but production plans usually ship them WITHOUT a
/// motion pin, so the renderer fell back to the preset's single entrance and a
/// run of short editorial cards looked identical. Only a bullet pin that
/// actually names a motion keeps the item out of the rotation; a font-only pin
/// still receives its entrance here. A phrase longer than five words belongs
/// to the long lane.
pub(crate) fn assign_short_phrase_motions(
    items: &mut [PlanItemV2],
    request: &EditorialPlanV2Request,
    selection: &mut MotionSelectionState,
) -> Result<(), EditorialPlanError> {
    let canvas = &request.canvas;
    let pin = canvas.short_phrase_motion.trim();
    let policy = PhraseFamilyPolicy::parse(&canvas.phrase_motion_family_policy)?;
    // Sample independently for each phrase from the ONE creative seed and item
    // identity. The plan-wide state prevents repeats across lanes until the
    // pool is exhausted.
    let seed = creative_seed(request);
    for item in items.iter_mut() {
        if item.kind != "text_phrase" || item.template_id != "IMPORTANT_PHRASE" {
            continue;
        }
        if !item.motion_id.trim().is_empty() || has_pinned_bullet_motion(request, item) {
            continue;
        }
        let words = word_count(&item.text);
        if words == 0 || words > 5 {
            continue;
        }
        if !pin.is_empty() {
            item.motion_id = pin.to_string();
            selection.mark(pin, &canvas.phrase_motion_families);
            mark_motion_origin(item, ORIGIN_EXPLICIT);
            continue;
        }
        let bucket: Vec<&str> = canvas
            .short_phrase_motions_by_word
            .get(&words.to_string())
            .map(|bucket| bucket.iter().map(String::as_str).collect())
            .unwrap_or_default();
        // PHRASEMOT-05: the declared duration floor filters the bucket BEFORE
        // the family policy, so `strict` fails closed instead of silently
        // drawing from a different family.
        let bucket =
            drop_duration_incompatible(bucket, request, item_duration_frames(item, request));
        if bucket.is_empty() {
            continue;
        }
        let selected = select_phrase_pool(
            &bucket,
            &canvas.phrase_motion_family,
            &canvas.phrase_motion_families,
            policy,
        )?;
        let ordered = ordered_short_phrase_pool(
            &selected.motions,
            &seed,
            words,
            &canvas.phrase_motion_families,
        );
        // PHRASEMOT-05: a gesture the catalog declares only for this length
        // bucket fits better than the universal shared repertoire. It goes
        // first, deterministically; the shared gestures remain as complement
        // once the specific entries are spent, so variety never collapses.
        let specific = bucket_specific_ids(&canvas.short_phrase_motions_by_word, words);
        let ordered = prioritize_bucket_specific(ordered, &specific);
        let start = seeded_index(
            &seed,
            &item.scene_id,
            &item.id,
            &format!("short_phrase_{words}"),
            ordered.len(),
        )
        .unwrap_or(0);
        let motion = selection
            .choose_balanced_preferring(&ordered, &specific, &canvas.phrase_motion_families, start)
            .expect("non-empty short phrase pool");
        item.motion_id = motion.to_string();
        mark_motion_origin(item, ORIGIN_AUTO);
        mark_motion_selection(
            item,
            &canvas.phrase_motion_families,
            policy,
            &canvas.animation_catalog_digest,
        );
        if let Some(fallback) = selected.fallback.as_ref() {
            mark_family_fallback(item, fallback);
        }
    }
    Ok(())
}
