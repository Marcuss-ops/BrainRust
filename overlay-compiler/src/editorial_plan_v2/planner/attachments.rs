//! Date attachments (ED-12/ED-14).
//!
//! A date the transcript states in the same sentence as an entity mention is a
//! property of that entity, not a separate editorial beat. Rendering it as its
//! own `TIMELINE_DATE_CARD` made the fact compete for a window and could show
//! the same date twice: once on the card, once standalone. The planner hangs
//! the value on the admitted entity card and removes the standalone card; a
//! date whose sentence carries no entity card keeps its own window.
//!
//! The match is textual, never temporal: the entity occurrence the producer
//! grounds in `entity_timeline` carries the rune span of its mention in
//! `scene.text`, so "same sentence" is decided on the certified surface both
//! values were extracted from.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{json, Value};

use super::super::request::{EditorialPlanV2Request, EntityOccurrenceV2, SceneV2};
use super::super::response::{PlanDecisionV2, PlanItemV2};
use super::candidates::normalized_overlay_surface;
use super::coalesce::{chain_family, cumulative_mode_enabled, is_timeline_date_card};
use super::decisions::{push_decision, REASON_DATE_ATTACHED, STAGE_DEDUP};

/// The cards an attachment can hang from. A chain container is not a card: its
/// segments are, and the attachment travels with the segment's `params`.
fn attachment_owner(item: &PlanItemV2) -> bool {
    item.kind.trim() == "entity_image" || chain_family(&item.kind) == "card"
}

/// Moves every admitted date card whose value shares a sentence with an entity
/// card onto that card. Returns how many standalone cards were removed.
///
/// This runs after admission so a date is never lost to a card that lost its
/// budget: the standalone card survives exactly when no attachment exists.
pub(super) fn attach_dates_to_entities(
    items: &mut Vec<PlanItemV2>,
    request: &EditorialPlanV2Request,
    decisions: &mut Vec<PlanDecisionV2>,
) -> usize {
    // A cumulative chain needs the date as its own animated segment. Folding
    // it into the image attachment loses the date's authored entrance timing
    // and prevents the renderer from snapshotting image -> image+date.
    if cumulative_mode_enabled(&request.canvas.animation_counts) {
        return 0;
    }
    let sentences: BTreeMap<&str, Vec<(usize, usize)>> = request
        .scenes
        .iter()
        .map(|scene| (scene.id.as_str(), sentence_spans(&scene.text)))
        .collect();
    let texts: BTreeMap<&str, &str> = request
        .scenes
        .iter()
        .map(|scene| (scene.id.as_str(), scene.text.as_str()))
        .collect();
    let owners = sentence_owners(items, request, &sentences);
    if owners.is_empty() {
        return 0;
    }
    let mut pending: Vec<(usize, Value)> = Vec::new();
    let mut attached: BTreeSet<(usize, String)> = BTreeSet::new();
    let mut dropped: BTreeSet<usize> = BTreeSet::new();
    for (index, item) in items.iter().enumerate() {
        if !is_timeline_date_card(item) {
            continue;
        }
        if request.canvas.animation_directives.iter().any(|directive| {
            directive.as_object().is_some_and(|directive| {
                directive.get("mode").and_then(Value::as_str) == Some("exact")
                    && directive.get("target").and_then(Value::as_str) == Some("date")
                    && directive
                        .get("scene_ref")
                        .and_then(Value::as_str)
                        .is_some_and(|scene| scene.trim() == item.scene_id.trim())
                    && directive
                        .get("content")
                        .and_then(Value::as_str)
                        .is_some_and(|content| {
                            content.trim().eq_ignore_ascii_case(item.text.trim())
                        })
            })
        }) {
            // An exact date owns a visible motion and may also be a member of
            // an authored chain. Attaching it to an entity card would erase
            // the leaf that the sealed animation contract is required to see.
            continue;
        }
        let Some(scene_text) = texts.get(item.scene_id.as_str()) else {
            continue;
        };
        let Some(spans) = sentences.get(item.scene_id.as_str()) else {
            continue;
        };
        let Some(owner) = date_sentences(scene_text, spans, &item.text)
            .into_iter()
            .find_map(|sentence| owners.get(&(item.scene_id.clone(), sentence)).copied())
        else {
            continue;
        };
        let value = normalized_overlay_surface(&item.text);
        if value.is_empty() {
            continue;
        }
        // A duplicate candidate for the same fact is removed too: the value is
        // already attached, so a second card would be the duplicate ED-14
        // forbids. Pending attachments count as attached, because the cards are
        // written back only after the scan.
        let known = attached.contains(&(owner, value.clone()))
            || has_date_attachment(&items[owner], &value);
        if !known {
            let ordinal = date_attachments(&items[owner])
                + pending.iter().filter(|(held, _)| *held == owner).count()
                + 1;
            let scene = request
                .scenes
                .iter()
                .find(|scene| scene.id == item.scene_id);
            pending.push((owner, date_attachment(&items[owner], item, scene, ordinal)));
            attached.insert((owner, value));
        }
        dropped.insert(index);
    }
    for index in &dropped {
        if let Some(item) = items.get(*index) {
            push_decision(decisions, STAGE_DEDUP, REASON_DATE_ATTACHED, item);
        }
    }
    for (owner, attachment) in pending {
        if let Some(item) = items.get_mut(owner) {
            push_attachment(item, attachment);
        }
    }
    let mut seen = 0usize;
    items.retain(|_| {
        let keep = !dropped.contains(&seen);
        seen += 1;
        keep
    });
    dropped.len()
}

/// One owner per (scene, sentence): the first admitted card in plan order owns
/// the sentence, so two cards in one sentence never both take the date.
fn sentence_owners(
    items: &[PlanItemV2],
    request: &EditorialPlanV2Request,
    sentences: &BTreeMap<&str, Vec<(usize, usize)>>,
) -> BTreeMap<(String, usize), usize> {
    let mut owners: BTreeMap<(String, usize), usize> = BTreeMap::new();
    for (index, item) in items.iter().enumerate() {
        if !attachment_owner(item) {
            continue;
        }
        let Some((start, end)) = entity_span(request, item) else {
            continue;
        };
        let Some(spans) = sentences.get(item.scene_id.as_str()) else {
            continue;
        };
        let Some(sentence) = containing_sentence(spans, start, end) else {
            continue;
        };
        owners
            .entry((item.scene_id.clone(), sentence))
            .or_insert(index);
    }
    owners
}

/// The typed `date` attachment the contract carries on an entity member.
fn date_attachment(
    owner: &PlanItemV2,
    card: &PlanItemV2,
    scene: Option<&SceneV2>,
    ordinal: usize,
) -> Value {
    let value = card.text.trim();
    let mut evidence = json!({ "text": value });
    let grounded = scene
        .and_then(|scene| scene.annotations.as_ref())
        .and_then(|annotations| {
            annotations
                .numbers
                .iter()
                .find(|number| number.text.trim().eq_ignore_ascii_case(value))
        });
    if let Some(annotation) = grounded {
        if let Some(object) = evidence.as_object_mut() {
            object.insert("start_us".to_string(), json!(annotation.start_us));
            object.insert("duration_us".to_string(), json!(annotation.duration_us));
        }
    }
    json!({
        "attachment_id": format!("{}-date-{ordinal}", owner.id.trim()),
        "role": "date",
        "value": value,
        "position": "auto",
        "evidence": evidence,
    })
}

fn push_attachment(item: &mut PlanItemV2, attachment: Value) {
    let params = item.params.get_or_insert_with(|| json!({}));
    let Some(object) = params.as_object_mut() else {
        return;
    };
    let entry = object
        .entry("attachments".to_string())
        .or_insert_with(|| json!([]));
    if let Some(list) = entry.as_array_mut() {
        list.push(attachment);
    }
}

fn attachments_of(item: &PlanItemV2) -> impl Iterator<Item = &Value> + '_ {
    item.params
        .as_ref()
        .and_then(|params| params.get("attachments"))
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
}

fn date_attachments(item: &PlanItemV2) -> usize {
    attachments_of(item)
        .filter(|attachment| attachment.get("role").and_then(Value::as_str) == Some("date"))
        .count()
}

fn has_date_attachment(item: &PlanItemV2, value: &str) -> bool {
    attachments_of(item).any(|attachment| {
        attachment.get("role").and_then(Value::as_str) == Some("date")
            && attachment
                .get("value")
                .and_then(Value::as_str)
                .is_some_and(|attached| normalized_overlay_surface(attached) == value)
    })
}

/// The grounded rune span of the mention a card renders. The occurrence that
/// covers the card's window wins; a scene-anchored occurrence is the fallback.
fn entity_span(request: &EditorialPlanV2Request, item: &PlanItemV2) -> Option<(usize, usize)> {
    let entity_id = item.entity_id.trim();
    if entity_id.is_empty() {
        return None;
    }
    let timeline = request.entity_timeline.as_ref()?;
    let scene = timeline
        .scenes
        .iter()
        .find(|scene| scene.scene_id == item.scene_id)?;
    let mut fallback: Option<&EntityOccurrenceV2> = None;
    for entity in &scene.entities {
        if entity.entity_id.trim() != entity_id {
            continue;
        }
        if entity.text_start < 0 || entity.text_end <= entity.text_start {
            continue;
        }
        let covers = item.start_us >= entity.audio_start_us && item.start_us < entity.audio_end_us;
        if covers {
            return Some((entity.text_start as usize, entity.text_end as usize));
        }
        fallback.get_or_insert(entity);
    }
    fallback.map(|entity| (entity.text_start as usize, entity.text_end as usize))
}

/// Half-open rune ranges of the sentences of a scene transcript. A terminator
/// closes the sentence it ends, so a span never straddles two sentences.
fn sentence_spans(text: &str) -> Vec<(usize, usize)> {
    let chars: Vec<char> = text.chars().collect();
    let mut spans = Vec::new();
    let mut start = 0usize;
    for (index, ch) in chars.iter().enumerate() {
        if matches!(ch, '.' | '!' | '?' | '\n') {
            spans.push((start, index + 1));
            start = index + 1;
        }
    }
    if start < chars.len() {
        spans.push((start, chars.len()));
    }
    spans
}

fn containing_sentence(spans: &[(usize, usize)], start: usize, end: usize) -> Option<usize> {
    if end <= start {
        return None;
    }
    spans
        .iter()
        .position(|(span_start, span_end)| start >= *span_start && end <= *span_end)
}

/// Every sentence a date surface is spoken in. The value must match on word
/// boundaries so `1955` never matches inside `11955`.
fn date_sentences(text: &str, spans: &[(usize, usize)], value: &str) -> BTreeSet<usize> {
    let mut hits = BTreeSet::new();
    let needle: Vec<char> = value
        .trim()
        .chars()
        .map(|ch| ch.to_lowercase().next().unwrap_or(ch))
        .collect();
    if needle.is_empty() {
        return hits;
    }
    let haystack: Vec<char> = text
        .chars()
        .map(|ch| ch.to_lowercase().next().unwrap_or(ch))
        .collect();
    if needle.len() > haystack.len() {
        return hits;
    }
    for start in 0..=haystack.len() - needle.len() {
        let end = start + needle.len();
        if haystack[start..end] != needle[..] {
            continue;
        }
        let after_boundary = haystack.get(end).is_none_or(|ch| !ch.is_alphanumeric());
        let before_boundary = start == 0 || !haystack[start - 1].is_alphanumeric();
        if !after_boundary || !before_boundary {
            continue;
        }
        if let Some(sentence) = containing_sentence(spans, start, end) {
            hits.insert(sentence);
        }
    }
    hits
}
