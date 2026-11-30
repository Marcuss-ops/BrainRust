use super::budget::SemanticResourceBudget;
use super::*;
use crate::analyze_script_with_scene_cache;
use crate::cache::scene::SceneCache;
use std::collections::HashMap;

impl Worker {
    /// A memory-only worker. Tests and embedders keep this behaviour.
    pub fn new(cache_entries: usize) -> Self {
        Self::with_disk(cache_entries, None)
    }

    /// A worker with an optional persistent store behind the memory cache.
    pub fn with_disk(cache_entries: usize, disk: Option<Arc<DiskCache>>) -> Self {
        Self::with_caches(cache_entries, disk, None)
    }

    fn with_caches(
        cache_entries: usize,
        disk: Option<Arc<DiskCache>>,
        scene_cache: Option<Arc<SceneCache>>,
    ) -> Self {
        Self {
            cache: Arc::new(Mutex::new(ManifestCache::new(cache_entries))),
            disk,
            scene_cache,
            in_flight: Mutex::new(HashMap::new()),
            disk_open_error: None,
            scene_open_error: None,
            budget: SemanticResourceBudget::observed(),
        }
    }

    /// The shipping worker: memory cache plus the persistent caches when the
    /// operator configured `SEMANTIC_CACHE_DIR`. The scene cache is opened
    /// once here, not on every request.
    pub fn from_env() -> Self {
        // A configured store that cannot be opened keeps its reason: the
        // worker still runs, but `health` must not present the degraded cache
        // as a deliberate memory-only configuration.
        let (disk, disk_open_error) = match DiskCache::from_env_result() {
            Ok(disk) => (disk.map(Arc::new), None),
            Err(reason) => (None, Some(reason)),
        };
        let (scene_cache, scene_open_error) = match SceneCache::from_env_result() {
            Ok(cache) => (cache.map(Arc::new), None),
            Err(reason) => (None, Some(reason)),
        };
        Self {
            cache: Arc::new(Mutex::new(ManifestCache::new(CACHE_ENTRIES))),
            disk,
            scene_cache,
            in_flight: Mutex::new(HashMap::new()),
            disk_open_error,
            scene_open_error,
            // Installed once, before any request: the Rayon pool and the ONNX
            // thread limit are process-global, not per-call settings.
            budget: SemanticResourceBudget::resolve().install(),
        }
    }

    /// Handles one request line and returns exactly one response line.
    pub fn handle_line(&self, line: &str) -> String {
        let envelope: Envelope = match serde_json::from_str(line) {
            Ok(envelope) => envelope,
            Err(err) => {
                return error_response(ErrorCode::Decode, &format!("invalid request: {err}"))
            }
        };
        match envelope.operation.as_str() {
            "health" => {
                let lexicon = semantic_core::lexicon::provenance();
                let models = visualner::model_status();
                let ner = visualner::ner_status();
                // The cache lock is only taken for this read: health never holds
                // it across analysis work, so it cannot delay a request.
                let cache = self
                    .cache
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                let (hits, misses) = cache.stats();
                let (max_entries, max_bytes) = cache.capacity();
                json!({
                    "ok": true,
                    "schema_version": SCHEMA_VERSION,
                    "manifest_versions": semantic_core::PRODUCIBLE_SCHEMA_VERSIONS,
                    "entity_index_version": semantic_core::entity_linker::entity_index_version(),
                    "entity_index_entries": semantic_core::entity_linker::entity_index().entry_count(),
                    "entity_linker_version": semantic_core::entity_linker::linker_version(),
                    "entity_linker_weights_sha256": semantic_core::entity_linker::linker_weights_sha256(),
                    "lexicon": {
                        "version": lexicon.version,
                        "source": lexicon.source(),
                        "override_dir": lexicon.override_dir,
                        "tables_from_override": lexicon.overrides_loaded,
                        "tables_failed": lexicon.overrides_failed,
                    },
                    // Kept for older probes; `udpipe` is the diagnostic view.
                    "udpipe_model_slots": models.cached_slots,
                    "udpipe": {
                        "cached_slots": models.cached_slots,
                        "loaded_languages": models.loaded_languages,
                        "failed_languages": models.failed_languages,
                        "installed_languages": models.installed_languages,
                        "missing_languages": models.missing_languages,
                    },
                    "ner": {
                        "mode": ner.mode,
                        "model_installed": ner.model_installed,
                        "model_dir": ner.model_dir,
                        "worker_started": ner.worker_started,
                        // Effective queue/timeout values, not the requested
                        // ones: they are what a diagnosis has to reason about.
                        "queue_capacity": ner.queue_capacity,
                        "queued_requests": ner.queued_requests,
                        "timeouts": ner.timeouts,
                    },
                    "cache": {
                        "entries": cache.len(),
                        "bytes": cache.bytes(),
                        "hits": hits,
                        "misses": misses,
                        "max_entries": max_entries,
                        "max_bytes": max_bytes,
                        "disk_enabled": self.disk.is_some(),
                        "scene_cache_enabled": self.scene_cache.is_some(),
                    },
                    "disk_cache": self.disk.as_ref().map(|disk| {
                        let stats = disk.stats();
                        json!({
                            "bytes": stats.bytes,
                            "max_bytes": stats.max_bytes,
                            "entries": stats.entries,
                            "read_errors": stats.read_errors,
                            "write_errors": stats.write_errors,
                            "invalid_entries": stats.invalid_entries,
                            "load_micros": stats.load_micros,
                            "store_micros": stats.store_micros,
                        })
                    }),
                    "disk_unavailable_reason": &self.disk_open_error,
                    "scene_unavailable_reason": &self.scene_open_error,
                    "scene_cache_open_errors": crate::cache::scene::open_errors(),
                    // Effective concurrency, not the requested environment:
                    // a clamped value is the one that actually runs.
                    "resources": {
                        "cpus": self.budget.cpus,
                        "ndjson_workers": self.budget.ndjson_workers,
                        "rayon_threads": rayon::current_num_threads().max(1),
                        "ort_threads": visualner::ner_ort_threads(),
                    },
                })
                .to_string()
            }
            "analyze_script" => self.analyze(line),
            "lexicon_profile" => lexicon_profile_line(line),
            "quality_gate" => script_qa::protocol::handle_line(line),
            "localize_identities" => localize_identities_line(line),
            "split_sentences" => split_sentences(line),
            "select_phrases" => select_phrases_line(line),
            "align_phrases" => align_phrases_line(line),
            "subtitles_kernel" => subtitles_kernel_line(line),
            "compile_editorial_plan" => compile_editorial_plan_line(line),
            other => error_response(
                ErrorCode::UnsupportedOperation,
                &format!("unknown operation: {other}"),
            ),
        }
    }

    fn analyze(&self, line: &str) -> String {
        let envelope: AnalyzeScriptRequest = match serde_json::from_str(line) {
            Ok(request) => request,
            Err(err) => {
                return error_response(
                    ErrorCode::Decode,
                    &format!("invalid analyze_script request: {err}"),
                )
            }
        };
        // Version routing is explicit: an unknown version is a request error,
        // never a silent fallback to the v3 shape.
        let version =
            match semantic_core::ManifestVersion::parse(envelope.manifest_version.as_deref()) {
                Ok(version) => version,
                Err(err) => return error_response(ErrorCode::Decode, &err),
            };
        let request = envelope.request;
        let analyzers = analyzer_versions();
        // The fingerprint identifies the analysis; the version suffix keeps the
        // in-memory cache from serving v3 bytes to a v4 caller. v3 keeps the
        // historical key (empty suffix), so existing entries stay valid.
        let fingerprint = request_fingerprint(&request, &analyzers);
        let key = format!("{fingerprint}{}", version.cache_suffix());
        if let Some((manifest, encoded)) = self
            .cache
            .lock()
            .ok()
            .and_then(|mut cache| cache.get_encoded(&key))
        {
            return manifest_response_bytes(&encoded, manifest.as_ref(), true);
        }

        // The disk key is a wider hash of the same request bytes and stays
        // version-independent: the store always holds the canonical v3
        // manifest, and a v4 hit is re-projected before it is served.
        let disk_key = self
            .disk
            .as_ref()
            .map(|_| DiskCache::key(&request, &analyzers));
        if let (Some(disk), Some(disk_key)) = (self.disk.as_ref(), disk_key.as_deref()) {
            if let Some(manifest) = disk.load(disk_key, &fingerprint) {
                let encoded = match Self::encode_manifest(manifest.as_ref(), version, None) {
                    Ok(encoded) => encoded,
                    Err(err) => return error_response(ErrorCode::Encode, &err),
                };
                // A poisoned manifest mutex is recovered, not treated as a
                // disabled cache: silently skipping the store made a panic in
                // another thread look like a legitimate miss (BR-RES-07).
                let mut cache = self
                    .cache
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                cache.insert_encoded(key.clone(), Arc::clone(&manifest), Arc::clone(&encoded));
                return manifest_response_bytes(&encoded, manifest.as_ref(), true);
            }
        }

        // The closure runs only for the leader. It stores the result before
        // completing the flight, so a waiter wakes after the caches are
        // populated and a subsequent request is a normal cache hit.
        //
        // The flight key is the analysis identity (`fingerprint`), not the wire
        // identity: a v3 and a v4 request for the same script share one
        // analysis and differ only in the encoder applied afterwards.
        let reused = std::cell::Cell::new(false);
        let (result, leader) = self.run_single_flight(&fingerprint, || {
            // A caller can miss the cache, then reach the flight map only after
            // the previous leader stored its result and removed the entry. Re-check
            // under the leader slot so that window cannot duplicate the analysis.
            {
                let cache = self
                    .cache
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                if let Some((manifest, _encoded)) = cache.peek_encoded(&key) {
                    reused.set(true);
                    return Ok((manifest, None));
                }
            }
            let manifest = Arc::new(analyze_script_with_scene_cache(
                &request,
                self.scene_cache.as_deref(),
            )?);
            // Only the disk store needs the canonical v3 bytes: it always
            // keeps v3 and re-projects a v4 hit. A v4 request without the disk
            // store therefore skips the v3 serialization entirely, and a v3
            // request reuses these bytes instead of encoding a second copy.
            let canonical_v3 = match (self.disk.as_ref(), disk_key.as_deref()) {
                (Some(disk), Some(disk_key)) => {
                    let encoded = serde_json::to_vec(manifest.as_ref())
                        .map_err(|err| format!("encode manifest: {err}"))?;
                    disk.store_bytes(disk_key, &encoded);
                    Some(Arc::from(encoded))
                }
                _ => None,
            };
            Ok((manifest, canonical_v3))
        });
        let (manifest, canonical_v3) = match result {
            Ok(outcome) => outcome,
            Err(message) => return error_response(ErrorCode::Execution, &message),
        };
        let encoded = match Self::encode_manifest(manifest.as_ref(), version, canonical_v3.as_ref())
        {
            Ok(encoded) => encoded,
            Err(err) => return error_response(ErrorCode::Encode, &err),
        };
        // The key carries the version, so the leader and a waiter of another
        // version each store their own representation, never the other's.
        let mut cache = self
            .cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        cache.insert_encoded(key, Arc::clone(&manifest), Arc::clone(&encoded));
        let cached = !leader || reused.get();
        manifest_response_bytes(&encoded, manifest.as_ref(), cached)
    }

    /// Encode one manifest for the requested wire version. v3 is the canonical
    /// serde encoding; v4 is the normalized projection from
    /// `semantic_core::to_v4_value`.
    ///
    /// `canonical_v3` lets a caller reuse bytes that were already produced (the
    /// disk store needs them regardless); it never crosses a wire version.
    fn encode_manifest(
        manifest: &SemanticManifest,
        version: semantic_core::ManifestVersion,
        canonical_v3: Option<&Arc<[u8]>>,
    ) -> Result<Arc<[u8]>, String> {
        match version {
            semantic_core::ManifestVersion::V3 => match canonical_v3 {
                Some(encoded) => Ok(Arc::clone(encoded)),
                None => serde_json::to_vec(manifest)
                    .map(Arc::from)
                    .map_err(|err| format!("encode manifest: {err}")),
            },
            semantic_core::ManifestVersion::V4 => {
                let value = semantic_core::to_v4_value(manifest)?;
                serde_json::to_vec(&value)
                    .map(Arc::from)
                    .map_err(|err| format!("encode v4 manifest: {err}"))
            }
        }
    }

    /// Runs `analyze` once per distinct `key`. Concurrent callers with the same
    /// key wait for the leader and receive the same result. The returned bool
    /// is `true` for the caller that actually ran the analysis.
    fn run_single_flight<F>(&self, key: &str, analyze: F) -> (FlightResult, bool)
    where
        F: FnOnce() -> FlightResult,
    {
        let (flight, leader) = {
            let mut map = self
                .in_flight
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            match map.get(key) {
                Some(flight) => (Arc::clone(flight), false),
                None => {
                    let flight = Arc::new(Flight::new());
                    map.insert(key.to_string(), Arc::clone(&flight));
                    (flight, true)
                }
            }
        };
        if !leader {
            return (flight.wait(), false);
        }
        let mut guard = FlightGuard {
            worker: self,
            key: key.to_string(),
            flight: Arc::clone(&flight),
            completed: false,
        };
        let result = analyze();
        flight.complete(result.clone());
        let mut map = self
            .in_flight
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        map.remove(key);
        guard.completed = true;
        (result, true)
    }

    /// Serves requests from stdin until end of input. Independent requests run
    /// on a bounded pool; the shared cache stays behind its mutex and the
    /// response lines keep input order. `SEMANTIC_ENGINE_WORKERS=1` restores
    /// serial processing.
    pub fn run_stdio(&self) -> io::Result<()> {
        ndjson_stdio::run_stdio_parallel(|line| self.handle_line(line), self.budget.ndjson_workers)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    fn test_request() -> ScriptRequest {
        ScriptRequest {
            language: "it".to_string(),
            scenes: vec![semantic_core::SceneInput {
                scene_id: "s1".to_string(),
                text: "Il comune di Garlasco ha 42 abitanti.".to_string(),
            }],
            editorial: None,
            entity_safety_cap: 0,
            reference_date: None,
        }
    }

    #[test]
    fn a_v3_request_reuses_the_canonical_bytes_instead_of_recopying_them() {
        let manifest = crate::analyze_script(&test_request()).expect("analysis");
        let canonical: Arc<[u8]> = Arc::from(serde_json::to_vec(&manifest).expect("encode"));

        let v3 = Worker::encode_manifest(
            &manifest,
            semantic_core::ManifestVersion::V3,
            Some(&canonical),
        )
        .expect("v3 encoding");
        assert!(
            Arc::ptr_eq(&v3, &canonical),
            "v3 must reuse the canonical buffer, not clone it"
        );

        let v4 = Worker::encode_manifest(
            &manifest,
            semantic_core::ManifestVersion::V4,
            Some(&canonical),
        )
        .expect("v4 encoding");
        assert!(!Arc::ptr_eq(&v4, &canonical));
        assert_ne!(v3.as_ref(), v4.as_ref(), "v4 is a distinct representation");
    }

    #[test]
    fn identical_concurrent_requests_share_one_analysis() {
        let worker = Worker::new(8);
        static CALLS: AtomicUsize = AtomicUsize::new(0);
        // Release every thread together: without the barrier a thread can start
        // after the leader already finished and legitimately become a new leader.
        let start = std::sync::Barrier::new(8);
        std::thread::scope(|scope| {
            let handles: Vec<_> = (0..8)
                .map(|_| {
                    let start = &start;
                    let worker = &worker;
                    scope.spawn(move || {
                        start.wait();
                        worker
                            .run_single_flight("same-key", || {
                                CALLS.fetch_add(1, Ordering::SeqCst);
                                std::thread::sleep(Duration::from_millis(500));
                                Err::<(Arc<SemanticManifest>, Option<Arc<[u8]>>), String>(
                                    "forced".to_string(),
                                )
                            })
                            .0
                    })
                })
                .collect();
            for handle in handles {
                match handle.join().expect("thread") {
                    Err(message) => assert_eq!(message, "forced"),
                    Ok(_) => panic!("expected the leader's error"),
                }
            }
        });
        assert_eq!(CALLS.load(Ordering::SeqCst), 1);
    }
}
