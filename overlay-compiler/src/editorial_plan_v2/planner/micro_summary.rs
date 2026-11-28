//! Local, source-grounded micro-summary selection.
//!
//! This is a planner decision, not a renderer heuristic: it groups only
//! adjacent timed phrase candidates from one scene and emits a validated
//! `editorial_composition.v1` progressive-summary sidecar.

use serde_json::{json, Value};

use super::super::request::{EditorialPlanV2Request, SceneV2, TimedAnnotationV2};

const MAX_POINTS: usize = 3;
const MAX_POINT_WORDS: usize = 12;
const MAX_GAP_US: i64 = 2_500_000;
const MAX_GROUP_SPAN_US: i64 = 8_000_000;
const MIN_GROUP_SPAN_US: i64 = 1_500_000;

/// Emits at most one progressive summary for each scene. The summary points
/// are copied verbatim with their certified absolute timing; no wording or
/// timing is synthesized by this selector.
pub(super) fn build_local_micro_summaries(request: &EditorialPlanV2Request) -> Vec<Value> {
    request
        .scenes
        .iter()
        .filter_map(|scene| build_scene_summary(request, scene))
        .collect()
}

fn build_scene_summary(request: &EditorialPlanV2Request, scene: &SceneV2) -> Option<Value> {
    let annotations = scene.annotations.as_ref()?;
    let scene_start = scene.timeline_start_us;
    let scene_end = scene_start.checked_add(scene.duration_us)?;
    if scene.duration_us <= 0 {
        return None;
    }
    let mut candidates = annotations
        .phrases
        .iter()
        .filter(|phrase| eligible_phrase(phrase, scene_start, scene_end))
        .collect::<Vec<_>>();
    candidates.sort_by_key(|phrase| {
        (
            phrase.start_us,
            phrase.start_us.saturating_add(phrase.duration_us),
        )
    });

    for start in 0..candidates.len() {
        let first = candidates[start];
        let mut group = vec![first];
        let mut previous = first;
        for candidate in candidates.iter().skip(start + 1).copied() {
            if group.len() == MAX_POINTS {
                break;
            }
            let previous_end = previous.start_us.checked_add(previous.duration_us)?;
            let candidate_end = candidate.start_us.checked_add(candidate.duration_us)?;
            let gap = candidate.start_us.saturating_sub(previous_end);
            let span = candidate_end.saturating_sub(first.start_us);
            if candidate.start_us < previous_end
                || gap > MAX_GAP_US
                || span > MAX_GROUP_SPAN_US
                || !related_phrases(previous, candidate)
                || group
                    .iter()
                    .any(|member| duplicate_text(member.text.as_str(), candidate.text.as_str()))
            {
                break;
            }
            group.push(candidate);
            previous = candidate;
        }
        if group.len() < 2 {
            continue;
        }
        let last = *group.last()?;
        let end = last.start_us.checked_add(last.duration_us)?;
        let duration = end.checked_sub(first.start_us)?;
        if duration < MIN_GROUP_SPAN_US {
            continue;
        }
        let points = group
            .iter()
            .map(|phrase| {
                json!({
                    "text": phrase.text,
                    "start_us": phrase.start_us,
                    "duration_us": phrase.duration_us,
                })
            })
            .collect::<Vec<_>>();
        let member_id = format!("{}-micro-summary", scene.id);
        let composition = json!({
            "schema_version": crate::editorial_composition::SCHEMA_VERSION,
            "composition_id": format!("{}:{}:micro-summary", request.plan.plan_id, scene.id),
            "scene_id": scene.id,
            "window": {"start_us": scene_start, "duration_us": scene.duration_us},
            "members": [{
                "member_id": member_id,
                "kind": "summary",
                "start_us": first.start_us,
                "duration_us": duration,
                "z": 1,
                "reveal": crate::editorial_composition::REVEAL_PROGRESSIVE,
                "points": points,
            }],
        });
        if validate_emitted_composition(&composition) {
            return Some(composition);
        }
    }
    None
}

fn eligible_phrase(phrase: &TimedAnnotationV2, scene_start: i64, scene_end: i64) -> bool {
    let role = phrase.presentation_role.trim();
    let words = phrase.text.split_whitespace().count();
    phrase.score.is_finite()
        && phrase.score > 0.0
        && !matches!(role, "scene_title" | "chapter_title" | "chapter_bullet")
        && words > 0
        && words <= MAX_POINT_WORDS
        && phrase.duration_us > 0
        && phrase.start_us >= scene_start
        && phrase.start_us.saturating_add(phrase.duration_us) <= scene_end
        && !tokens(&phrase.text).is_empty()
}

fn related_phrases(left: &TimedAnnotationV2, right: &TimedAnnotationV2) -> bool {
    let left_tokens = tokens(&left.text);
    let right_tokens = tokens(&right.text);
    if left_tokens.is_empty() || right_tokens.is_empty() {
        return false;
    }
    let shared = left_tokens.intersection(&right_tokens).count();
    let union = left_tokens.union(&right_tokens).count();
    shared > 0 && (shared as f64 / union as f64) >= 0.20
}

fn duplicate_text(left: &str, right: &str) -> bool {
    let left = normalize(left);
    let right = normalize(right);
    !left.is_empty() && left == right
}

fn tokens(text: &str) -> std::collections::BTreeSet<String> {
    const STOPWORDS: &[&str] = &[
        "a", "an", "and", "as", "at", "by", "da", "dal", "dalla", "de", "del", "della", "di", "do",
        "el", "en", "for", "from", "gli", "ha", "il", "in", "is", "la", "le", "lo", "of", "on",
        "per", "the", "to", "un", "una", "und", "von", "with",
    ];
    normalize(text)
        .split_whitespace()
        .filter(|token| token.chars().count() > 2 && !STOPWORDS.contains(token))
        .map(str::to_string)
        .collect()
}

fn normalize(text: &str) -> String {
    text.chars()
        .flat_map(char::to_lowercase)
        .map(|character| {
            if character.is_alphanumeric() {
                character
            } else {
                ' '
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn validate_emitted_composition(value: &Value) -> bool {
    let Ok(raw) = serde_json::to_vec(value) else {
        return false;
    };
    let Ok(composition) = crate::editorial_composition::decode(&raw) else {
        return false;
    };
    let catalog = crate::editorial_composition::Catalog::from_value(&json!({
        "schema_version": crate::editorial_composition::CAPABILITIES_SCHEMA_VERSION,
        "catalog_revision": "brainrust-micro-summary-v1",
        "motions": [],
    }));
    catalog.is_ok_and(|catalog| composition.validate(&catalog).is_ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editorial_plan_v2::request::SceneAnnotationsV2;

    fn phrase(text: &str, start_us: i64, duration_us: i64, score: f64) -> TimedAnnotationV2 {
        TimedAnnotationV2 {
            text: text.to_string(),
            annotation_type: "PHRASE".to_string(),
            start_ms: start_us / 1000,
            end_ms: (start_us + duration_us) / 1000,
            start_us,
            duration_us,
            score,
            presentation_role: String::new(),
            editorial_candidate: String::new(),
        }
    }

    fn request_with_phrases(phrases: Vec<TimedAnnotationV2>) -> EditorialPlanV2Request {
        let mut request = super::super::tests::request();
        request.plan.plan_id = "micro-summary-plan".to_string();
        let mut scene: SceneV2 = serde_json::from_value(json!({
            "id": "scene-1",
            "timeline_start_us": 1_000_000,
            "duration_us": 12_000_000,
        }))
        .unwrap();
        scene.annotations = Some(SceneAnnotationsV2 {
            phrases,
            ..SceneAnnotationsV2::default()
        });
        request.scene_windows = [("scene-1".to_string(), [1_000_000, 13_000_000])]
            .into_iter()
            .collect();
        request.scenes = vec![scene];
        request
    }

    #[test]
    fn emits_valid_progressive_summary_for_local_related_phrases() {
        let request = request_with_phrases(vec![
            phrase("Japan population rose sharply", 1_500_000, 1_400_000, 0.92),
            phrase(
                "Japan population reached a record level",
                3_200_000,
                1_500_000,
                0.87,
            ),
            phrase(
                "Japan population reached a new record",
                5_100_000,
                1_900_000,
                0.83,
            ),
        ]);
        let summaries = build_local_micro_summaries(&request);
        assert_eq!(summaries.len(), 1);
        assert_eq!(summaries, build_local_micro_summaries(&request));
        let raw = serde_json::to_vec(&summaries[0]).unwrap();
        let composition = crate::editorial_composition::decode(&raw).unwrap();
        let catalog = crate::editorial_composition::Catalog::from_value(&json!({
            "schema_version": crate::editorial_composition::CAPABILITIES_SCHEMA_VERSION,
            "catalog_revision": "test",
            "motions": [],
        }))
        .unwrap();
        composition.validate(&catalog).unwrap();
        let crate::editorial_composition::Member::Summary(member) = &composition.members[0] else {
            panic!("expected summary member")
        };
        assert_eq!(member.points.len(), 3);
        assert_eq!(member.points[0].text, "Japan population rose sharply");
        assert_eq!(
            member.points[2].text,
            "Japan population reached a new record"
        );

        let compiled = super::super::compile_plan(&request).unwrap();
        assert_eq!(compiled.plan.editorial_compositions, summaries);
        let mut tampered = compiled;
        tampered.plan.editorial_compositions[0]["members"][0]["points"][0]["text"] =
            json!("invented unsupported claim");
        assert!(tampered.validate_for(&request).is_err());
    }

    #[test]
    fn rejects_unrelated_distant_duplicate_and_oversized_phrases() {
        let unrelated = request_with_phrases(vec![
            phrase("Japan population increased", 1_500_000, 1_000_000, 0.9),
            phrase("volcano erupted near Sicily", 3_000_000, 1_000_000, 0.9),
        ]);
        assert!(build_local_micro_summaries(&unrelated).is_empty());

        let distant = request_with_phrases(vec![
            phrase("Japan population increased", 1_500_000, 1_000_000, 0.9),
            phrase(
                "Japan population reached a record",
                5_000_002,
                1_000_000,
                0.9,
            ),
        ]);
        assert!(build_local_micro_summaries(&distant).is_empty());

        let duplicate = request_with_phrases(vec![
            phrase("Japan population increased", 1_500_000, 1_000_000, 0.9),
            phrase("JAPAN population increased!", 3_000_000, 1_000_000, 0.9),
        ]);
        assert!(build_local_micro_summaries(&duplicate).is_empty());

        let oversized = request_with_phrases(vec![
            phrase("Japan population increased", 1_500_000, 1_000_000, 0.9),
            phrase("Japan population showed a remarkably rapid and historically unprecedented increase across several decades", 3_000_000, 1_000_000, 0.9),
        ]);
        assert!(build_local_micro_summaries(&oversized).is_empty());

        let mut insufficient_scene = request_with_phrases(vec![
            phrase("Japan population increased", 1_100_000, 700_000, 0.9),
            phrase("Japan population reached a record", 2_000_001, 700_000, 0.9),
        ]);
        insufficient_scene.scenes[0].duration_us = 1_500_000;
        assert!(build_local_micro_summaries(&insufficient_scene).is_empty());
    }

    #[test]
    fn groups_related_italian_and_german_phrases() {
        for phrases in [
            vec![
                phrase(
                    "La popolazione giapponese cresce rapidamente",
                    1_500_000,
                    1_000_000,
                    0.9,
                ),
                phrase(
                    "La popolazione giapponese raggiunge un record",
                    3_000_000,
                    1_000_000,
                    0.9,
                ),
            ],
            vec![
                phrase(
                    "Die japanische Bevölkerung wuchs deutlich",
                    1_500_000,
                    1_000_000,
                    0.9,
                ),
                phrase(
                    "Japanische Bevölkerung erreichte einen Rekord",
                    3_000_000,
                    1_000_000,
                    0.9,
                ),
            ],
        ] {
            assert_eq!(
                build_local_micro_summaries(&request_with_phrases(phrases)).len(),
                1
            );
        }
    }

    #[test]
    fn only_groups_inside_the_same_scene_and_with_positive_scores() {
        let mut request = request_with_phrases(vec![
            phrase("Japan population increased", 1_500_000, 1_000_000, 0.9),
            phrase(
                "Japan population reached a record",
                3_000_000,
                1_000_000,
                0.0,
            ),
        ]);
        assert!(build_local_micro_summaries(&request).is_empty());
        request.scenes[0].annotations.as_mut().unwrap().phrases[1].score = 0.8;
        request.scenes[0].annotations.as_mut().unwrap().phrases[1].start_us = 13_000_000;
        assert!(build_local_micro_summaries(&request).is_empty());
    }
}
