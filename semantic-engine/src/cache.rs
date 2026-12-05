//! In-memory manifest cache for the persistent worker.
//!
//! A persistent worker sees the same script text again on replay and on
//! repeated jobs. Re-running the extractor is pure CPU for identical input, so
//! the manifest is memoized under the request **fingerprint** (FNV-1a over the
//! canonical language, scenes, editorial options, safety cap and analyzer
//! versions). Equal inputs hit; any change to the text, editorial inputs or an
//! analyzer version yields a different fingerprint and misses, so the cache
//! can never serve a result computed by a different request or extractor build.

pub mod disk;
mod fingerprint;
mod identity;
pub mod scene;

pub use fingerprint::request_fingerprint;
pub(crate) use fingerprint::{fingerprint_body, request_body};
pub(crate) use identity::cache_identity;

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use semantic_core::{AnalyzerVersions, ScriptRequest, SemanticManifest};

/// Default byte budget for the persistent worker. The entry cap still applies;
/// this budget bounds the total serialized manifest size.
pub const DEFAULT_MAX_BYTES: usize = 128 * 1024 * 1024;

struct CacheEntry {
    manifest: Arc<SemanticManifest>,
    /// Canonical wire encoding, produced once when the entry is inserted. The
    /// worker splices these bytes into the response instead of rebuilding a
    /// `serde_json::Value` tree for a manifest that can be megabytes.
    encoded: Arc<[u8]>,
    bytes: usize,
}

/// Bounded FIFO cache from request fingerprint to analyzed manifest.
///
/// FIFO (not LRU) keeps the eviction deterministic and the memory bounded: a
/// script batch is analysed once and replayed, so recency ordering adds book
/// keeping without changing which results are correct. The bound only stops a
/// long-lived worker from growing without limit; it never changes output.
///
/// Each entry holds both the decoded manifest and its canonical wire encoding.
/// The byte budget counts the encoding (the value the previous implementation
/// used); the decoded structures are also resident, so the real heap is larger
/// than the configured cap. The cap bounds growth, it is not an RSS limit.
pub struct ManifestCache {
    max_entries: usize,
    max_bytes: usize,
    entries: HashMap<String, CacheEntry>,
    order: VecDeque<String>,
    total_bytes: usize,
    hits: u64,
    misses: u64,
}

impl ManifestCache {
    /// A cache holding at most `max_entries` manifests. Zero disables caching.
    pub fn new(max_entries: usize) -> Self {
        Self::with_budget(max_entries, DEFAULT_MAX_BYTES)
    }

    /// A cache with both an entry cap and a total serialized-byte budget.
    /// Zero for either cap disables caching.
    pub fn with_budget(max_entries: usize, max_bytes: usize) -> Self {
        Self {
            max_entries,
            max_bytes,
            entries: HashMap::new(),
            order: VecDeque::new(),
            total_bytes: 0,
            hits: 0,
            misses: 0,
        }
    }

    /// Request-complete key used by the worker, including editorial options,
    /// scene context and caller-supplied embedding vectors. This is the same
    /// fingerprint recorded on the manifest; there is no second, weaker key.
    pub fn request_key(
        request: &ScriptRequest,
        analyzers: &AnalyzerVersions,
    ) -> Result<String, String> {
        crate::request_fingerprint(request, analyzers)
    }

    /// Returns the cached manifest for `key`, if present. The returned
    /// [`Arc`] shares the stored allocation: a cache hit must not deep-clone
    /// a manifest that can be megabytes of grounded facts.
    pub fn get(&mut self, key: &str) -> Option<Arc<SemanticManifest>> {
        self.get_encoded(key).map(|(manifest, _)| manifest)
    }

    /// Returns the manifest together with its canonical encoding, so the
    /// caller can answer a hit without re-serializing it.
    pub fn get_encoded(&mut self, key: &str) -> Option<(Arc<SemanticManifest>, Arc<[u8]>)> {
        if self.max_entries == 0 || self.max_bytes == 0 {
            return None;
        }
        match self.entries.get(key) {
            Some(entry) => {
                self.hits += 1;
                Some((Arc::clone(&entry.manifest), Arc::clone(&entry.encoded)))
            }
            None => {
                self.misses += 1;
                None
            }
        }
    }

    /// Looks up without touching the hit/miss counters. Used by the
    /// single-flight double-check, which is an internal retry rather than a
    /// caller-visible cache lookup.
    pub fn peek_encoded(&self, key: &str) -> Option<(Arc<SemanticManifest>, Arc<[u8]>)> {
        if self.max_entries == 0 || self.max_bytes == 0 {
            return None;
        }
        self.entries
            .get(key)
            .map(|entry| (Arc::clone(&entry.manifest), Arc::clone(&entry.encoded)))
    }

    /// Stores a manifest under `key`, evicting the oldest entries until both
    /// the entry cap and the serialized-byte budget hold. A manifest larger
    /// than the whole budget is not cached.
    pub fn insert(&mut self, key: String, manifest: Arc<SemanticManifest>) {
        let Ok(encoded) = serde_json::to_vec(manifest.as_ref()) else {
            return;
        };
        self.insert_encoded(key, manifest, Arc::from(encoded));
    }

    /// Stores a manifest together with the canonical encoding the worker
    /// already produced for the disk cache. Neither representation is rebuilt
    /// on a hit: the length is the memory budget and the bytes are the wire
    /// response.
    pub fn insert_encoded(
        &mut self,
        key: String,
        manifest: Arc<SemanticManifest>,
        encoded: Arc<[u8]>,
    ) {
        if self.max_entries == 0 || self.max_bytes == 0 {
            return;
        }
        let bytes = encoded.len();
        if bytes > self.max_bytes {
            return;
        }
        if let Some(previous) = self.entries.remove(&key) {
            self.total_bytes = self.total_bytes.saturating_sub(previous.bytes);
            self.order.retain(|existing| existing != &key);
        }
        self.entries.insert(
            key.clone(),
            CacheEntry {
                manifest,
                encoded,
                bytes,
            },
        );
        self.total_bytes = self.total_bytes.saturating_add(bytes);
        self.order.push_back(key);
        while self.entries.len() > self.max_entries || self.total_bytes > self.max_bytes {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            if let Some(entry) = self.entries.remove(&oldest) {
                self.total_bytes = self.total_bytes.saturating_sub(entry.bytes);
            }
        }
    }

    /// Re-establishes the accounting invariants after a panic interrupted a
    /// mutation while the lock was held.
    ///
    /// `insert_encoded` updates the map, the byte total and the eviction order
    /// in sequence; a panic between those steps can leave `total_bytes` stale,
    /// duplicate an order entry or leave an entry order-less. Recovering the
    /// mutex without repairing that state would keep serving a cache whose
    /// accounting disagrees with its contents (BR-NEW-04). The repair is cheap
    /// and runs only on the poisoned path.
    pub fn repair_invariants(&mut self) {
        for entry in self.entries.values_mut() {
            entry.bytes = entry.encoded.len();
        }
        self.total_bytes = self.entries.values().map(|entry| entry.bytes).sum();

        let mut repaired = VecDeque::with_capacity(self.order.len());
        for key in self.order.drain(..) {
            if self.entries.contains_key(&key) && !repaired.contains(&key) {
                repaired.push_back(key);
            }
        }
        let mut missing: Vec<String> = self
            .entries
            .keys()
            .filter(|key| !repaired.contains(key))
            .cloned()
            .collect();
        missing.sort();
        repaired.extend(missing);
        self.order = repaired;
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Serialized bytes currently held by the cache.
    pub fn bytes(&self) -> usize {
        self.total_bytes
    }

    /// Configured `(entry cap, byte budget)` for the health response.
    pub fn capacity(&self) -> (usize, usize) {
        (self.max_entries, self.max_bytes)
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Cache counters for observability.
    pub fn stats(&self) -> (u64, u64) {
        (self.hits, self.misses)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use semantic_core::SceneInput;

    fn manifest_with(language: &str, scenes: &[SceneInput]) -> SemanticManifest {
        crate::analyze_script(&semantic_core::ScriptRequest {
            language: language.to_string(),
            scenes: scenes.to_vec(),
            editorial: None,
            entity_safety_cap: 0,

            reference_date: None,
        })
        .expect("analysis succeeds")
    }

    fn scene(id: &str, text: &str) -> SceneInput {
        SceneInput {
            scene_id: id.to_string(),
            text: text.to_string(),
        }
    }

    fn request(language: &str, scenes: &[SceneInput]) -> ScriptRequest {
        ScriptRequest {
            language: language.to_string(),
            scenes: scenes.to_vec(),
            editorial: None,
            entity_safety_cap: 0,

            reference_date: None,
        }
    }

    fn cache_key(language: &str, scenes: &[SceneInput]) -> String {
        ManifestCache::request_key(&request(language, scenes), &analyzers()).expect("cache key")
    }

    /// The production labels are the only source of truth: a hand-copied
    /// fixture drifts silently and then tests a version the worker never emits.
    fn analyzers() -> AnalyzerVersions {
        crate::analyzer_versions()
    }

    #[test]
    fn same_key_hits_and_different_text_misses() {
        let mut cache = ManifestCache::new(8);
        let scenes = vec![scene("s1", "Alberto Stasi e Andrea Sempio sono due nomi.")];
        let key = cache_key("it", &scenes);
        assert!(cache.get(&key).is_none(), "cold cache must miss");

        let manifest = manifest_with("it", &scenes);
        cache.insert(key.clone(), Arc::new(manifest.clone()));

        let hit = cache.get(&key).expect("warm cache must hit");
        assert_eq!(hit.fingerprint, manifest.fingerprint);

        // Different text -> different fingerprint -> miss.
        let other = vec![scene("s1", "Testo completamente diverso.")];
        let other_key = cache_key("it", &other);
        assert_ne!(other_key, key);
        assert!(cache.get(&other_key).is_none());
    }

    #[test]
    fn analyzer_version_change_invalidates_the_key() {
        let scenes = vec![scene("s1", "Alberto Stasi è un nome.")];
        let v1 = analyzers();
        let v2 = AnalyzerVersions {
            semantic_core: "0.2.0".to_string(),
            ..v1.clone()
        };
        let request = request("it", &scenes);
        let k1 = ManifestCache::request_key(&request, &v1).expect("cache key");
        let k2 = ManifestCache::request_key(&request, &v2).expect("cache key");
        assert_ne!(k1, k2, "a version bump must not serve stale results");
    }

    #[test]
    fn fifo_eviction_keeps_the_cache_bounded() {
        let mut cache = ManifestCache::new(2);
        let a = vec![scene("a", "Primo.")];
        let b = vec![scene("b", "Secondo.")];
        let c = vec![scene("c", "Terzo.")];
        let ka = cache_key("it", &a);
        let kb = cache_key("it", &b);
        let kc = cache_key("it", &c);
        cache.insert(ka.clone(), Arc::new(manifest_with("it", &a)));
        cache.insert(kb.clone(), Arc::new(manifest_with("it", &b)));
        cache.insert(kc, Arc::new(manifest_with("it", &c)));
        assert_eq!(cache.len(), 2, "cap must be respected");
        assert!(cache.get(&ka).is_none(), "oldest entry evicted");
        assert!(cache.get(&kb).is_some());
    }

    #[test]
    fn byte_budget_evicts_old_entries_before_the_entry_cap() {
        let scenes_a = vec![scene("a", "Primo testo.")];
        let scenes_b = vec![scene("b", "Secondo testo.")];
        let manifest_a = manifest_with("it", &scenes_a);
        let manifest_b = manifest_with("it", &scenes_b);
        let size_a = serde_json::to_vec(&manifest_a).unwrap().len();
        let size_b = serde_json::to_vec(&manifest_b).unwrap().len();
        let budget = size_a.max(size_b) + 1;
        let mut cache = ManifestCache::with_budget(8, budget);
        let ka = cache_key("it", &scenes_a);
        let kb = cache_key("it", &scenes_b);
        cache.insert(ka.clone(), Arc::new(manifest_a));
        cache.insert(kb.clone(), Arc::new(manifest_b));
        assert_eq!(cache.len(), 1, "byte budget must evict before entry cap");
        assert!(cache.get(&ka).is_none());
        assert!(cache.get(&kb).is_some());
        assert!(cache.bytes() <= budget);
    }

    #[test]
    fn a_manifest_larger_than_the_byte_budget_is_not_cached() {
        let scenes = vec![scene("s1", "Testo.")];
        let key = cache_key("it", &scenes);
        let mut cache = ManifestCache::with_budget(8, 1);
        cache.insert(key.clone(), Arc::new(manifest_with("it", &scenes)));
        assert!(cache.is_empty());
        assert!(cache.get(&key).is_none());
    }

    #[test]
    fn zero_capacity_disables_caching() {
        let mut cache = ManifestCache::new(0);
        let scenes = vec![scene("s1", "Testo.")];
        let key = cache_key("it", &scenes);
        cache.insert(key.clone(), Arc::new(manifest_with("it", &scenes)));
        assert!(cache.get(&key).is_none());
        assert!(cache.is_empty());
    }

    #[test]
    fn editorial_inputs_participate_in_the_cache_key() {
        let scenes = vec![scene(
            "s1",
            "Il progetto contiene una prima fase e una verifica finale.",
        )];
        let mut lexical = ScriptRequest {
            language: "it".to_string(),
            scenes: scenes.clone(),
            editorial: None,
            entity_safety_cap: 0,

            reference_date: None,
        };
        let baseline = ManifestCache::request_key(&lexical, &analyzers()).expect("cache key");
        lexical.editorial = Some(
            serde_json::from_value(serde_json::json!({
                "request": {
                    "transcript": "Il progetto contiene una prima fase e una verifica finale.",
                    "language": "it",
                    "embeddings": [],
                    "lexical_only": true
                },
                "scenes": []
            }))
            .expect("valid editorial request"),
        );
        let editorial = ManifestCache::request_key(&lexical, &analyzers()).expect("cache key");
        assert_ne!(
            baseline, editorial,
            "editorial output must never reuse a semantic-only cache entry"
        );
    }

    #[test]
    fn replay_returns_a_byte_identical_manifest() {
        let scenes = vec![scene("s1", "Il 42% contro il 18% è nel fascicolo.")];
        let first = manifest_with("it", &scenes);
        let mut cache = ManifestCache::new(4);
        let key = cache_key("it", &scenes);
        cache.insert(key.clone(), Arc::new(first.clone()));
        let cached = cache.get(&key).unwrap();
        // The cached copy is byte-identical to a fresh analysis (idempotent).
        assert_eq!(
            serde_json::to_vec(cached.as_ref()).unwrap(),
            serde_json::to_vec(&first).unwrap()
        );
    }

    #[test]
    fn repair_restores_accounting_after_an_interrupted_insert() {
        let scenes = vec![scene("s1", "Testo condiviso.")];
        let key = cache_key("it", &scenes);
        let mut cache = ManifestCache::new(4);
        cache.insert(key.clone(), Arc::new(manifest_with("it", &scenes)));
        let expected_bytes = cache
            .entries
            .get(&key)
            .expect("inserted entry")
            .encoded
            .len();

        // Simulate a panic between `entries.insert` and the accounting/order
        // updates: a wrong total, a duplicated key and a ghost entry.
        cache.total_bytes = 0;
        cache.order.push_back(key.clone());
        cache.order.push_back("ghost".to_string());

        cache.repair_invariants();

        assert_eq!(cache.bytes(), expected_bytes);
        assert_eq!(cache.order, VecDeque::from([key.clone()]));
        assert_eq!(
            cache.entries.get(&key).expect("entry").bytes,
            expected_bytes
        );
        assert_eq!(cache.len(), 1);
    }

    #[test]
    fn cache_returns_the_shared_manifest_allocation() {
        let scenes = vec![scene("s1", "Testo condiviso.")];
        let key = cache_key("it", &scenes);
        let manifest = Arc::new(manifest_with("it", &scenes));
        let mut cache = ManifestCache::new(4);
        cache.insert(key.clone(), Arc::clone(&manifest));

        let hit = cache.get(&key).expect("warm cache must hit");
        assert!(
            Arc::ptr_eq(&manifest, &hit),
            "a cache hit must reuse the stored manifest allocation"
        );
    }
}
