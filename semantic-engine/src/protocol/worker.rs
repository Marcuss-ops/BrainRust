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
            #[cfg(test)]
            analysis_calls: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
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
            #[cfg(test)]
            analysis_calls: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
        }
    }

    /// Takes the manifest-cache lock under the ONE policy this worker has: a
    /// poisoned lock is recovered and its invariants repaired, never degraded
    /// to a silent cache miss (BR-NEW-04).
    fn lock_cache(&self) -> std::sync::MutexGuard<'_, ManifestCache> {
        match self.cache.lock() {
            Ok(guard) => guard,
            Err(poisoned) => {
                let mut guard = poisoned.into_inner();
                guard.repair_invariants();
                self.cache.clear_poison();
                guard
            }
        }
    }

    /// Takes the in-flight map under the same poison policy as every other
    /// lock in this worker: recover the guard and clear the poison. A poisoned
    /// lock must never make the guard silently skip `map.remove`, which would
    /// leave a completed flight keyed forever and turn every later request for
    /// that script into a cached `analysis aborted` error.
    pub(super) fn lock_in_flight(&self) -> std::sync::MutexGuard<'_, HashMap<String, Arc<Flight>>> {
        match self.in_flight.lock() {
            Ok(guard) => guard,
            Err(poisoned) => {
                let guard = poisoned.into_inner();
                self.in_flight.clear_poison();
                guard
            }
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
        let started = std::time::Instant::now();
        let mut response = self.dispatch(&envelope, line);
        let elapsed = started.elapsed();
        attach_request_trace(&mut response, envelope.request_id.as_deref(), elapsed);
        if std::env::var_os("BRAINRUST_TRACE").is_some() {
            // Structured one-line trace: id, operation, duration. No request
            // text and no user path ever reach the log (BR-RES-08).
            eprintln!(
                "{{ \"request_id\": \"{}\", \"operation\": \"{}\", \"elapsed_micros\": {} }}",
                envelope.request_id.as_deref().unwrap_or("-"),
                envelope.operation,
                elapsed.as_micros()
            );
        }
        response
    }

    fn dispatch(&self, envelope: &Envelope, line: &str) -> String {
        match envelope.operation.as_str() {
            "health" => self.health_line(),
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

    fn health_line(&self) -> String {
        let lexicon = semantic_core::lexicon::provenance();
        let models = visualner::model_status();
        let ner = visualner::ner_status();
        // The cache lock is only taken for this read: health never holds
        // it across analysis work, so it cannot delay a request.
        let cache = self.lock_cache();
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
                "last_queue_wait_micros": ner.last_queue_wait_micros,
                "last_run_micros": ner.last_run_micros,
                "queue_wait_micros_total": ner.queue_wait_micros_total,
                "run_micros_total": ner.run_micros_total,
                "queued_samples": ner.queued_samples,
                "run_samples": ner.run_samples,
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
            "disk_cache": self.disk_cache_status(),
            "scene_cache": self.scene_cache_status(),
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

    fn disk_cache_status(&self) -> Option<serde_json::Value> {
        self.disk.as_ref().map(|disk| {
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
        })
    }

    fn scene_cache_status(&self) -> Option<serde_json::Value> {
        self.scene_cache.as_ref().map(|scene| {
            let stats = scene.stats();
            json!({
                "max_bytes": stats.max_bytes,
                "writes": stats.writes,
                "read_errors": stats.read_errors,
                "write_errors": stats.write_errors,
                "invalid_entries": stats.invalid_entries,
                "prunes": stats.prunes,
            })
        })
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
        // One encoding serves both identities: the FNV fingerprint for the
        // wire and flight key, and the SHA-256 key for the persistent store.
        // A serialization failure is an encode error, never an empty body that
        // would make every request share one cache entry.
        let (body, fingerprint, key, fingerprint_micros) =
            match analysis_identity(&request, &analyzers, version) {
                Ok(identity) => identity,
                Err(err) => return error_response(ErrorCode::Encode, &err),
            };
        let cache_started = std::time::Instant::now();
        if let Some((manifest, encoded)) = self.lock_cache().get_encoded(&key) {
            trace_analysis_stages(
                fingerprint_micros,
                cache_started.elapsed().as_micros() as u64,
                0,
                0,
            );
            return manifest_response_bytes(&encoded, manifest.as_ref(), true);
        }
        let cache_lookup_micros = cache_started.elapsed().as_micros() as u64;
        // The canonical entry lives under the bare fingerprint (the v3 key) and
        // is version-independent. A v4 caller that missed its own representation
        // re-projects those bytes instead of running the analysis again.
        if version != semantic_core::ManifestVersion::V3 {
            if let Some(response) = self.serve_canonical_projection(&fingerprint, &key, version) {
                return response;
            }
        }

        // The disk key is a wider hash of the same request bytes and stays
        // version-independent: the store always holds the canonical v3
        // manifest, and a v4 hit is re-projected before it is served.
        let disk_key = self
            .disk
            .as_ref()
            .map(|_| DiskCache::key_from_body(&body, request.language.trim()));
        if let Some(response) =
            self.serve_disk_cache(disk_key.as_deref(), &fingerprint, &key, version)
        {
            return response;
        }

        // The closure runs only for the leader. It stores the result before
        // completing the flight, so a waiter wakes after the caches are
        // populated and a subsequent request is a normal cache hit.
        //
        // The flight key is the analysis identity (`fingerprint`), not the wire
        // identity: a v3 and a v4 request for the same script share one
        // analysis and differ only in the encoder applied afterwards.
        let reused = std::cell::Cell::new(false);
        let analysis_started = std::time::Instant::now();
        let (result, leader) = self.run_single_flight(&fingerprint, || {
            self.analyze_canonical(&request, &fingerprint, disk_key.as_deref(), &reused)
        });
        let analysis_micros = analysis_started.elapsed().as_micros() as u64;
        let (manifest, canonical_v3) = match result {
            Ok(outcome) => outcome,
            Err(message) => return error_response(ErrorCode::Execution, &message),
        };
        let encode_started = std::time::Instant::now();
        let encoded = match Self::encode_manifest(manifest.as_ref(), version, Some(&canonical_v3)) {
            Ok(encoded) => encoded,
            Err(err) => return error_response(ErrorCode::Encode, &err),
        };
        trace_analysis_stages(
            fingerprint_micros,
            cache_lookup_micros,
            analysis_micros,
            encode_started.elapsed().as_micros() as u64,
        );
        // The key carries the version, so the leader and a waiter of another
        // version each store their own representation, never the other's.
        self.lock_cache()
            .insert_encoded(key, Arc::clone(&manifest), Arc::clone(&encoded));
        let cached = !leader || reused.get();
        manifest_response_bytes(&encoded, manifest.as_ref(), cached)
    }

    /// Serves a v4 request from the canonical v3 entry without re-analysing.
    /// `None` means no canonical entry exists yet; `key` stays owned by the
    /// caller for the miss path. The lookup guard is released before the
    /// insert takes the same lock (no self-deadlock).
    fn serve_canonical_projection(
        &self,
        fingerprint: &str,
        key: &str,
        version: semantic_core::ManifestVersion,
    ) -> Option<String> {
        let (manifest, canonical) = self.lock_cache().peek_encoded(fingerprint)?;
        let encoded = match Self::encode_manifest(manifest.as_ref(), version, Some(&canonical)) {
            Ok(encoded) => encoded,
            Err(err) => return Some(error_response(ErrorCode::Encode, &err)),
        };
        self.lock_cache().insert_encoded(
            key.to_string(),
            Arc::clone(&manifest),
            Arc::clone(&encoded),
        );
        Some(manifest_response_bytes(&encoded, manifest.as_ref(), true))
    }

    /// Tries the persistent store; a hit is re-encoded for the wire version,
    /// published in memory and returned. `None` means no usable disk entry.
    fn serve_disk_cache(
        &self,
        disk_key: Option<&str>,
        fingerprint: &str,
        key: &str,
        version: semantic_core::ManifestVersion,
    ) -> Option<String> {
        let disk = self.disk.as_ref()?;
        let disk_key = disk_key?;
        let manifest = disk.load(disk_key, fingerprint)?;
        let encoded = match Self::encode_manifest(manifest.as_ref(), version, None) {
            Ok(encoded) => encoded,
            Err(err) => return Some(error_response(ErrorCode::Encode, &err)),
        };
        // A poisoned manifest mutex is recovered, not treated as a disabled
        // cache: silently skipping the store made a panic in another thread
        // look like a legitimate miss (BR-RES-07).
        self.lock_cache().insert_encoded(
            key.to_string(),
            Arc::clone(&manifest),
            Arc::clone(&encoded),
        );
        Some(manifest_response_bytes(&encoded, manifest.as_ref(), true))
    }

    /// The leader half of the single flight: reuse a canonical entry if a
    /// previous flight already published one, otherwise run the analysis once
    /// and publish the canonical v3 entry **before** the flight completes.
    ///
    /// `reused` reports the leader found an entry published by an earlier
    /// flight, which makes its response a cache hit even though it led this
    /// flight. The canonical key is the bare fingerprint, so a caller of either
    /// wire version can find the result (BR-NEW-01).
    fn analyze_canonical(
        &self,
        request: &semantic_core::ScriptRequest,
        fingerprint: &str,
        disk_key: Option<&str>,
        reused: &std::cell::Cell<bool>,
    ) -> FlightResult {
        // A caller can miss the cache, then reach the flight map only after the
        // previous leader stored its result and removed the entry. Re-check the
        // canonical entry under the leader slot, independent of the requested
        // wire version, so that window cannot duplicate the analysis.
        if let Some((manifest, canonical)) = self.lock_cache().peek_encoded(fingerprint) {
            reused.set(true);
            return Ok((manifest, canonical));
        }
        #[cfg(test)]
        self.analysis_calls
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let manifest = Arc::new(analyze_script_with_scene_cache(
            request,
            self.scene_cache.as_deref(),
        )?);
        // Canonical v3 bytes are produced exactly once per analysis: the disk
        // store always keeps v3, the memory cache publishes them under the bare
        // fingerprint, and a v3 response reuses this buffer.
        let canonical_v3: Arc<[u8]> = Arc::from(
            serde_json::to_vec(manifest.as_ref())
                .map_err(|err| format!("encode manifest: {err}"))?,
        );
        if let (Some(disk), Some(disk_key)) = (self.disk.as_ref(), disk_key) {
            disk.store_bytes(disk_key, &canonical_v3);
        }
        // Publish before `run_single_flight` completes the flight: any caller
        // that arrives after the entry is removed but before its own insert
        // finds this canonical entry, for either wire version.
        self.lock_cache().insert_encoded(
            fingerprint.to_string(),
            Arc::clone(&manifest),
            Arc::clone(&canonical_v3),
        );
        Ok((manifest, canonical_v3))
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
            let mut map = self.lock_in_flight();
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
        let mut map = self.lock_in_flight();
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

/// Request bytes, analysis fingerprint and wire cache key in one step. A
/// serialization failure is an encode error, never an empty body that would
/// make every request share one cache entry.
fn analysis_identity(
    request: &semantic_core::ScriptRequest,
    analyzers: &semantic_core::AnalyzerVersions,
    version: semantic_core::ManifestVersion,
) -> Result<(Vec<u8>, String, String, u64), String> {
    let fingerprint_started = std::time::Instant::now();
    let body = request_body(request, analyzers)?;
    // The fingerprint identifies the analysis; the version suffix keeps the
    // in-memory cache from serving v3 bytes to a v4 caller. v3 keeps the
    // historical key (empty suffix), so existing entries stay valid.
    let fingerprint = fingerprint_body(&body);
    let fingerprint_micros = fingerprint_started.elapsed().as_micros() as u64;
    let key = format!("{fingerprint}{}", version.cache_suffix());
    Ok((body, fingerprint, key, fingerprint_micros))
}

/// Adds the additive trace fields only when the caller supplied a request_id;
/// a response without an id stays byte-identical to the historical one. The
/// fields are spliced right after the opening brace instead of parsing and
/// re-encoding the whole envelope: parsing a 500-byte health response doubled
/// the request cost in the BR-RES-13 overhead measurement.
fn attach_request_trace(
    response: &mut String,
    request_id: Option<&str>,
    elapsed: std::time::Duration,
) {
    let Some(id) = request_id else {
        return;
    };
    if !response.starts_with('{') {
        return;
    }
    let escaped = serde_json::to_string(id).unwrap_or_else(|_| "null".to_string());
    let insertion = format!(
        "\"request_id\":{escaped},\"elapsed_micros\":{},",
        elapsed.as_micros() as u64
    );
    response.insert_str(1, &insertion);
}

/// Stage timings are diagnostic only: emitted on stderr when BRAINRUST_TRACE
/// is set, never injected into the JSON response, so golden responses stay
/// byte-identical.
fn trace_analysis_stages(
    fingerprint_micros: u64,
    cache_lookup_micros: u64,
    analysis_micros: u64,
    encode_micros: u64,
) {
    if std::env::var_os("BRAINRUST_TRACE").is_none() {
        return;
    }
    eprintln!(
        "{{ \"stage\": \"analyze_script\", \"fingerprint_micros\": {fingerprint_micros}, \"cache_lookup_micros\": {cache_lookup_micros}, \"analysis_micros\": {analysis_micros}, \"encode_micros\": {encode_micros} }}"
    );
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

    fn analyze_line(text: &str, version: Option<&str>) -> String {
        let mut request = serde_json::json!({
            "operation": "analyze_script",
            "language": "it",
            "scenes": [{"scene_id": "s1", "text": text}]
        });
        if let Some(version) = version {
            request["manifest_version"] = serde_json::json!(version);
        }
        request.to_string()
    }

    fn analysis_count(worker: &Worker) -> usize {
        worker
            .analysis_calls
            .load(std::sync::atomic::Ordering::SeqCst)
    }

    /// BR-NEW-01: the leader publishes the canonical entry before the flight is
    /// completed and removed. A mixed v3/v4 batch against a memory-only worker
    /// must therefore run the analyzer exactly once: the v4 caller re-projects
    /// the canonical bytes instead of starting a second analysis.
    #[test]
    fn mixed_version_concurrent_requests_share_one_analysis_without_disk() {
        let worker = Worker::new(64);
        let text = "Corrado Augias visitò un museo storico.";
        let line_v3 = analyze_line(text, None);
        let line_v4 = analyze_line(text, Some("semantic_manifest.v4"));
        let start = std::sync::Barrier::new(8);
        std::thread::scope(|scope| {
            for index in 0..8 {
                let start = &start;
                let worker = &worker;
                let line = if index % 2 == 0 { &line_v3 } else { &line_v4 };
                scope.spawn(move || {
                    start.wait();
                    let response: serde_json::Value =
                        serde_json::from_str(&worker.handle_line(line)).expect("analyze response");
                    assert_eq!(response["ok"], true, "{response}");
                });
            }
        });
        assert_eq!(
            analysis_count(&worker),
            1,
            "a v3/v4 pair must share one analysis even though the disk cache is off"
        );
    }

    /// The v3-then-v4 sequence hits the cross-version fast path (not the
    /// single flight). It must re-project the canonical entry and release the
    /// lookup guard before inserting the v4 representation.
    #[test]
    fn a_v4_request_after_v3_reprojects_the_canonical_entry() {
        let worker = Worker::new(8);
        let text = "Corrado Augias visitò un museo storico.";
        let v3: serde_json::Value =
            serde_json::from_str(&worker.handle_line(&analyze_line(text, None)))
                .expect("v3 response");
        assert_eq!(v3["cached"], false);
        let v4: serde_json::Value = serde_json::from_str(
            &worker.handle_line(&analyze_line(text, Some("semantic_manifest.v4"))),
        )
        .expect("v4 response");
        assert_eq!(v4["cached"], true);
        assert_eq!(v4["manifest"]["schema_version"], "semantic_manifest.v4");
        assert_eq!(
            analysis_count(&worker),
            1,
            "the v4 projection must reuse the v3 analysis"
        );
    }

    /// BR-NEW-04: a panic while holding the cache mutex must not turn the next
    /// request into a silent miss. The lock is recovered, the accounting is
    /// repaired and the warm entry is still served as a hit.
    #[test]
    fn a_poisoned_cache_lock_is_recovered_instead_of_becoming_a_silent_miss() {
        let worker = Worker::new(8);
        let line = analyze_line("Il comune di Garlasco ha 42 abitanti.", None);
        let first: serde_json::Value =
            serde_json::from_str(&worker.handle_line(&line)).expect("first response");
        assert_eq!(first["cached"], false);

        let cache = Arc::clone(&worker.cache);
        std::thread::spawn(move || {
            let _guard = cache.lock().expect("cache lock");
            panic!("poison the cache mutex");
        })
        .join()
        .ok();

        let second: serde_json::Value =
            serde_json::from_str(&worker.handle_line(&line)).expect("second response");
        assert_eq!(second["ok"], true);
        assert_eq!(
            second["cached"], true,
            "the recovered cache must serve the warm entry"
        );
        let (hits, _) = worker.lock_cache().stats();
        assert_eq!(
            hits, 1,
            "the lookup must count as a hit, not skip the cache"
        );
        assert!(
            worker.cache.lock().is_ok(),
            "recovery clears the poison so later requests take the normal path"
        );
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
                                Err::<(Arc<SemanticManifest>, Arc<[u8]>), String>(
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

    /// The in-flight map follows the same poison policy as the manifest cache:
    /// recover the guard, clear the poison, and let the next request use the
    /// map instead of silently skipping its removal (BR-NEW-04).
    #[test]
    fn a_poisoned_in_flight_lock_is_recovered_and_cleared() {
        let worker = Worker::new(8);
        worker.lock_in_flight().insert(
            "same-key".to_string(),
            Arc::new(crate::protocol::Flight::new()),
        );

        std::thread::scope(|scope| {
            let handle = scope.spawn(|| {
                let _guard = worker.in_flight.lock().expect("in-flight lock");
                panic!("poison the in-flight mutex");
            });
            let _ = handle.join();
        });

        let mut map = worker.lock_in_flight();
        assert!(
            map.remove("same-key").is_some(),
            "the recovered guard must still remove the flight key"
        );
        drop(map);
        assert!(
            worker.in_flight.lock().is_ok(),
            "recovery clears the poison so later requests take the normal path"
        );
    }
}
