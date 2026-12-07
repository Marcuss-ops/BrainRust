//! QA gate on the sealed plan: no centered text card may overlap an entity
//! card, no phrase may repeat an overlapping `phrase_chain` segment, and no two
//! overlapping phrase cards may say the same thing. The resolvers upstream
//! prevent all three; the gate catches later drift.

use super::*;

pub(crate) fn assert_no_entity_text_overlap(
    items: &[PlanItemV2],
) -> Result<(), EditorialPlanError> {
    reject_text_over_entity_card(items)?;
    reject_phrase_duplicating_chain_segment(items)?;
    reject_duplicate_phrase_cards(items)
}

fn normalized_text(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn is_important_phrase(item: &PlanItemV2) -> bool {
    item.kind == "text_phrase" && item.template_id == "IMPORTANT_PHRASE"
}

fn reject_text_over_entity_card(items: &[PlanItemV2]) -> Result<(), EditorialPlanError> {
    let cards: Vec<&PlanItemV2> = items.iter().filter(|item| is_entity_card(item)).collect();
    for text in items.iter().filter(|item| !is_entity_card(item)) {
        let Some(card) = cards.iter().find(|card| {
            card.scene_id == text.scene_id && {
                let (card_start, card_end) = card.window_us();
                entity_text_conflict(card_start, card_end, text)
            }
        }) else {
            continue;
        };
        return Err(EditorialPlanError::invalid(
            "plan.items",
            format!(
                "text item {:?} overlaps entity card {:?} in scene {:?}",
                text.id, card.id, text.scene_id
            ),
        ));
    }
    Ok(())
}

fn reject_phrase_duplicating_chain_segment(items: &[PlanItemV2]) -> Result<(), EditorialPlanError> {
    let segments: Vec<&Value> = items
        .iter()
        .filter(|item| matches!(item.kind.as_str(), "phrase_chain" | "mixed_chain"))
        .flat_map(|chain| {
            chain
                .params
                .as_ref()
                .and_then(|params| params.get("chain_segments"))
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
        })
        .collect();
    for phrase in items.iter().filter(|item| is_important_phrase(item)) {
        let normalized = normalized_text(&phrase.text);
        let (phrase_start, phrase_end) = phrase.window_us();
        let duplicate = segments.iter().any(|segment| {
            segment_duplicates_phrase(segment, &normalized, phrase_start, phrase_end)
        });
        if duplicate {
            return Err(EditorialPlanError::invalid(
                "plan.items",
                format!(
                    "phrase {:?} duplicates an overlapping phrase_chain segment",
                    phrase.id
                ),
            ));
        }
    }
    Ok(())
}

fn segment_duplicates_phrase(
    segment: &Value,
    normalized: &str,
    phrase_start: i64,
    phrase_end: i64,
) -> bool {
    if segment.get("kind").and_then(Value::as_str) != Some("text_phrase") {
        return false;
    }
    let text = segment
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let start = segment.get("start_us").and_then(Value::as_i64).unwrap_or(0);
    let end = start.saturating_add(
        segment
            .get("duration_us")
            .and_then(Value::as_i64)
            .unwrap_or(0),
    );
    !normalized.is_empty()
        && normalized_text(text) == normalized
        && phrase_start < end
        && start < phrase_end
}

fn reject_duplicate_phrase_cards(items: &[PlanItemV2]) -> Result<(), EditorialPlanError> {
    let phrases: Vec<&PlanItemV2> = items
        .iter()
        .filter(|item| is_important_phrase(item))
        .collect();
    for (index, phrase) in phrases.iter().enumerate() {
        let normalized = normalized_text(&phrase.text);
        let (start, end) = phrase.window_us();
        let duplicate = phrases[..index].iter().any(|previous| {
            previous.scene_id == phrase.scene_id
                && !normalized.is_empty()
                && normalized == normalized_text(&previous.text)
                && overlaps(start, end, previous.window_us())
        });
        if duplicate {
            return Err(EditorialPlanError::invalid(
                "plan.items",
                format!(
                    "phrase {:?} duplicates an overlapping phrase card",
                    phrase.id
                ),
            ));
        }
    }
    Ok(())
}

fn overlaps(start: i64, end: i64, window: (i64, i64)) -> bool {
    start < window.1 && window.0 < end
}
