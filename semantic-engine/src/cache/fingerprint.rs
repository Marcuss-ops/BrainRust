//! Canonical request encoding and the wire-visible manifest fingerprint.
//!
//! The in-memory fingerprint and the on-disk cache key hash the same bytes, so
//! the two cannot disagree about what "the same request" means. This module
//! owns that encoding; [`super::disk`] adds its wider SHA-256 cache key on top
//! without re-serializing the request.

use semantic_core::{AnalyzerVersions, ScriptRequest};

/// Canonical bytes of every input that can change a manifest: language, scenes,
/// editorial options, safety cap, reference date and analyzer versions.
pub(crate) fn request_body(
    request: &ScriptRequest,
    analyzers: &AnalyzerVersions,
) -> Result<Vec<u8>, String> {
    // `embedding_ms` measures how long the caller spent producing vectors. It
    // is telemetry, not an input: hashing it gave every call a unique key and
    // turned both the manifest and the disk cache into a permanent miss.
    // Normalize it here, in the one place that owns canonical request bytes,
    // so a caller that still sends it cannot bypass the cache.
    let mut editorial = request.editorial.clone();
    if let Some(editorial) = editorial.as_mut() {
        editorial.request.embedding_ms = 0.0;
    }
    serde_json::to_vec(&(
        request.language.trim(),
        &request.scenes,
        &editorial,
        request.entity_safety_cap,
        &request.reference_date,
        analyzers,
    ))
    .map_err(|err| format!("encode request body: {err}"))
}

/// FNV-1a over body bytes already produced once. The worker uses this on the
/// hot path so the request is not serialized twice (fingerprint + disk key).
pub(crate) fn fingerprint_body(body: &[u8]) -> String {
    fnv1a_hex(body)
}

/// FNV-1a fingerprint over every input that can change a manifest.
///
/// This is the wire-visible `manifest.fingerprint` and stays a 64-bit FNV value
/// for contract compatibility; the persistent cache uses a wider SHA-256 key
/// over the same [`request_body`] bytes (see [`super::disk`]).
pub fn request_fingerprint(
    request: &ScriptRequest,
    analyzers: &AnalyzerVersions,
) -> Result<String, String> {
    Ok(fingerprint_body(&request_body(request, analyzers)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request_with_embedding_ms(ms: f64) -> ScriptRequest {
        serde_json::from_value(serde_json::json!({
            "language": "it",
            "scenes": [{"scene_id": "s1", "text": "Il testo della scena."}],
            "editorial": {
                "request": {
                    "transcript": "Il testo della scena.",
                    "embeddings": [],
                    "embedding_ms": ms
                },
                "scenes": [],
                "chapter_options": {}
            }
        }))
        .expect("valid ScriptRequest")
    }

    #[test]
    fn fingerprint_ignores_embedding_ms_wall_clock() {
        let analyzers = crate::analyzer_versions();
        let first = request_with_embedding_ms(12.34);
        let second = request_with_embedding_ms(987.65);

        assert_eq!(
            request_body(&first, &analyzers).expect("body"),
            request_body(&second, &analyzers).expect("body"),
            "embedding_ms must not change the canonical cache bytes"
        );
        assert_eq!(
            request_fingerprint(&first, &analyzers).expect("fingerprint"),
            request_fingerprint(&second, &analyzers).expect("fingerprint"),
            "two identical runs must share the manifest/disk cache key"
        );
    }

    #[test]
    fn fingerprint_still_changes_with_the_scene_text() {
        let analyzers = crate::analyzer_versions();
        let mut changed = request_with_embedding_ms(0.0);
        changed.scenes[0].text = "Un testo diverso.".to_string();

        assert_ne!(
            request_fingerprint(&request_with_embedding_ms(0.0), &analyzers).expect("fingerprint"),
            request_fingerprint(&changed, &analyzers).expect("fingerprint")
        );
    }
}

/// One FNV-1a 64 implementation for every manifest fingerprint.
fn fnv1a_hex(body: &[u8]) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in body {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}
