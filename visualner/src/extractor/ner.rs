//! Optional local GLiNER2.5 named-entity recognition.
//!
//! UDPipe remains responsible for lemmas and syntax. GLiNER contributes
//! source-grounded entity spans; if its model files are absent or fail to
//! load, the deterministic extractor continues to run.

use super::values::Candidate;
use gliner25_rs::{BoundaryConfig, BoundaryEngine, BoundaryParams, ExecutionMode, SchemaTask};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender, SyncSender};
use std::sync::OnceLock;
use std::time::Duration;

/// Requests that may wait for the single model thread before `send` blocks.
/// A bounded queue turns overload into backpressure instead of unbounded RSS.
pub const DEFAULT_QUEUE_CAPACITY: usize = 32;
/// Hard ceiling for an explicitly configured queue.
pub const MAX_QUEUE_CAPACITY: usize = 4_096;
/// A zero-shot inference that has not answered within this window is treated
/// as a failure. Without it a hung model blocks the caller forever.
pub const DEFAULT_INFERENCE_TIMEOUT_MS: u64 = 120_000;
/// ONNX intra-op threads for the GLiNER sessions. `gliner25-rs` defaults to 4;
/// naming the value keeps the worker's resource report truthful before a model
/// is loaded, and keeps the limit explicit instead of implicit in a crate.
pub const DEFAULT_ORT_THREADS: usize = 4;
/// Ceiling for an explicit request: more intra-op threads cannot help a
/// zero-shot model and only oversubscribe the host.
pub const MAX_ORT_THREADS: usize = 16;

/// Budget-resolved ONNX thread count. Written once by the worker before the
/// model thread starts, so it cannot race with session creation.
static ORT_THREADS: OnceLock<usize> = OnceLock::new();

const ENTITY_LABELS: [&str; 11] = [
    "person",
    "organization",
    "location",
    "book",
    "television program",
    "play",
    "award",
    "historical event",
    "facility",
    "product",
    "brand",
];

static NER_WORKER: OnceLock<Result<SyncSender<ModelRequest>, String>> = OnceLock::new();
/// Requests accepted but not yet answered by the model thread (queued plus
/// in inference). Decremented by the worker thread, so a timed-out request
/// still counts until the model actually finishes: that backlog is real.
static NER_QUEUED: AtomicUsize = AtomicUsize::new(0);
static NER_TIMEOUTS: AtomicU64 = AtomicU64::new(0);
static NER_LAST_QUEUE_WAIT_MICROS: AtomicU64 = AtomicU64::new(0);
static NER_LAST_RUN_MICROS: AtomicU64 = AtomicU64::new(0);
static NER_QUEUE_WAIT_MICROS_TOTAL: AtomicU64 = AtomicU64::new(0);
static NER_RUN_MICROS_TOTAL: AtomicU64 = AtomicU64::new(0);
static NER_QUEUE_SAMPLES: AtomicU64 = AtomicU64::new(0);
static NER_RUN_SAMPLES: AtomicU64 = AtomicU64::new(0);

struct ModelRequest {
    source: String,
    language: String,
    enqueued_at: std::time::Instant,
    response: Sender<Result<Vec<Candidate>, String>>,
}

/// Returns NER candidates only when a local model is installed or explicitly
/// requested. This keeps CI and model-free deployments deterministic and
/// avoids downloading weights as a side effect of ordinary extraction.
pub(super) fn candidates(source: &str, language: &str) -> Result<(bool, Vec<Candidate>), String> {
    if model_disabled() {
        return Ok((false, Vec::new()));
    }
    let model_dir = model_dir();
    let explicit = std::env::var("BRAINRUST_NER_MODEL")
        .is_ok_and(|value| value.eq_ignore_ascii_case("gliner25"));
    if !explicit && !has_local_model(&model_dir) {
        return Ok((false, Vec::new()));
    }
    if !has_local_model(&model_dir) {
        return Err(format!(
            "GLiNER2.5 is enabled but no model manifest exists under {}; set GLINER25_MODEL_DIR or install the model",
            model_dir.display()
        ));
    }
    let worker = worker(&model_dir)?;
    let (response, result) = mpsc::channel();
    // Count before sending: the worker owns the decrement, so a request that
    // times out stays visible as backlog until the model actually answers.
    NER_QUEUED.fetch_add(1, Ordering::Relaxed);
    if worker
        .send(ModelRequest {
            source: source.to_string(),
            language: language.to_string(),
            enqueued_at: std::time::Instant::now(),
            response,
        })
        .is_err()
    {
        NER_QUEUED.fetch_sub(1, Ordering::Relaxed);
        return Err("GLiNER2.5 worker stopped unexpectedly".to_string());
    }
    Ok((true, receive_candidates(result, inference_timeout())?))
}

/// Waits for one inference result with a deadline. A timeout is reported as an
/// error and counted, never retried automatically: retrying a saturated model
/// would only lengthen the queue.
fn receive_candidates(
    receiver: mpsc::Receiver<Result<Vec<Candidate>, String>>,
    timeout: Duration,
) -> Result<Vec<Candidate>, String> {
    match receiver.recv_timeout(timeout) {
        Ok(result) => result,
        Err(RecvTimeoutError::Timeout) => {
            NER_TIMEOUTS.fetch_add(1, Ordering::Relaxed);
            Err(format!(
                "GLiNER2.5 inference produced no response within {} ms",
                timeout.as_millis()
            ))
        }
        Err(RecvTimeoutError::Disconnected) => {
            Err("GLiNER2.5 worker dropped its response".to_string())
        }
    }
}

/// Non-invasive NER state for the worker health response. Reading it never
/// spawns the model thread and never loads weights.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NerStatus {
    /// `disabled`, `enabled` (explicitly requested) or `auto`.
    pub mode: &'static str,
    /// A GLiNER manifest exists under the resolved model directory.
    pub model_installed: bool,
    /// Resolved model directory (for deployment diagnostics).
    pub model_dir: String,
    /// The model thread has been started successfully in this process.
    pub worker_started: bool,
    /// Bound on accepted-but-unanswered requests.
    pub queue_capacity: usize,
    /// Requests currently queued or in inference.
    pub queued_requests: usize,
    /// Requests abandoned because the deadline expired.
    pub timeouts: u64,
    /// Microseconds the last request waited in the queue before inference.
    pub last_queue_wait_micros: u64,
    /// Microseconds the last inference actually ran.
    pub last_run_micros: u64,
    /// Cumulative queue wait and run time, with their sample counts.
    pub queue_wait_micros_total: u64,
    pub run_micros_total: u64,
    pub queued_samples: u64,
    pub run_samples: u64,
}

pub fn status() -> NerStatus {
    let model_dir = model_dir();
    NerStatus {
        mode: requested_mode(),
        model_installed: has_local_model(&model_dir),
        model_dir: model_dir.to_string_lossy().into_owned(),
        worker_started: matches!(NER_WORKER.get(), Some(Ok(_))),
        queue_capacity: queue_capacity(),
        queued_requests: NER_QUEUED.load(Ordering::Relaxed),
        timeouts: NER_TIMEOUTS.load(Ordering::Relaxed),
        last_queue_wait_micros: NER_LAST_QUEUE_WAIT_MICROS.load(Ordering::Relaxed),
        last_run_micros: NER_LAST_RUN_MICROS.load(Ordering::Relaxed),
        queue_wait_micros_total: NER_QUEUE_WAIT_MICROS_TOTAL.load(Ordering::Relaxed),
        run_micros_total: NER_RUN_MICROS_TOTAL.load(Ordering::Relaxed),
        queued_samples: NER_QUEUE_SAMPLES.load(Ordering::Relaxed),
        run_samples: NER_RUN_SAMPLES.load(Ordering::Relaxed),
    }
}

/// Effective ONNX intra-op thread count for the GLiNER sessions.
pub fn ner_ort_threads() -> usize {
    *ORT_THREADS
        .get_or_init(|| ort_threads_setting(std::env::var("BRAINRUST_ORT_THREADS").ok().as_deref()))
}

/// Installs the budget-resolved value before the model thread starts. A second
/// call returns the value already in force, because the sessions may exist.
pub fn set_ner_ort_threads(threads: usize) -> usize {
    let threads = threads.clamp(1, MAX_ORT_THREADS);
    match ORT_THREADS.set(threads) {
        Ok(()) => threads,
        Err(_) => ner_ort_threads(),
    }
}

fn ort_threads_setting(value: Option<&str>) -> usize {
    value
        .and_then(|value| value.trim().parse::<usize>().ok())
        .filter(|threads| *threads > 0)
        .unwrap_or(DEFAULT_ORT_THREADS)
        .clamp(1, MAX_ORT_THREADS)
}

fn queue_capacity() -> usize {
    queue_capacity_setting(std::env::var("BRAINRUST_NER_QUEUE").ok().as_deref())
}

fn queue_capacity_setting(value: Option<&str>) -> usize {
    value
        .and_then(|value| value.trim().parse::<usize>().ok())
        .filter(|capacity| *capacity > 0)
        .unwrap_or(DEFAULT_QUEUE_CAPACITY)
        .clamp(1, MAX_QUEUE_CAPACITY)
}

fn inference_timeout() -> Duration {
    timeout_setting(std::env::var("BRAINRUST_NER_TIMEOUT_MS").ok().as_deref())
}

fn timeout_setting(value: Option<&str>) -> Duration {
    let millis = value
        .and_then(|value| value.trim().parse::<u64>().ok())
        .filter(|millis| *millis > 0)
        .unwrap_or(DEFAULT_INFERENCE_TIMEOUT_MS)
        .min(60 * 60 * 1_000);
    Duration::from_millis(millis)
}

fn requested_mode() -> &'static str {
    match std::env::var("BRAINRUST_NER_MODEL") {
        Ok(value) if is_disabled_value(&value) => "disabled",
        Ok(value) if value.eq_ignore_ascii_case("gliner25") => "enabled",
        _ => "auto",
    }
}

fn is_disabled_value(value: &str) -> bool {
    matches!(
        value.to_ascii_lowercase().as_str(),
        "off" | "none" | "disabled"
    )
}

fn worker(model_dir: &std::path::Path) -> Result<&'static SyncSender<ModelRequest>, String> {
    // Library embedders (including test harnesses) may reach the model
    // without a binary `main` that calls `configure_ner_runtime`. Resolving
    // the bundled runtime here keeps model detection automatic and prevents
    // a worker thread from panicking on a missing ONNX Runtime dylib.
    configure_runtime();
    let model_dir = model_dir.to_path_buf();
    // The whole initialization (channel + thread spawn) runs inside
    // `get_or_init`, so concurrent callers cannot spawn two model loaders.
    get_or_init_result(&NER_WORKER, || spawn_worker(model_dir))
}

/// Starts one worker thread and returns its request sender. Extracted from
/// `worker()` so the error path can be tested without touching the global.
fn spawn_worker(model_dir: PathBuf) -> Result<SyncSender<ModelRequest>, String> {
    // Bounded on purpose: the model runs one request at a time, so accepting
    // an unbounded backlog only grows memory and latency.
    let (requests, incoming) = mpsc::sync_channel::<ModelRequest>(queue_capacity());
    std::thread::Builder::new()
        .name("visualner-gliner25".to_string())
        .spawn(move || {
            // A missing runtime or a corrupt model must become an error for
            // the caller, not a dead worker that looks like a dropped request.
            let mut model =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| load_model(&model_dir)))
                    .unwrap_or_else(|_| Err("GLiNER2.5 runtime failed to load".to_string()));
            while let Ok(request) = incoming.recv() {
                let dequeued_at = std::time::Instant::now();
                let queue_wait_micros =
                    dequeued_at.duration_since(request.enqueued_at).as_micros() as u64;
                NER_LAST_QUEUE_WAIT_MICROS.store(queue_wait_micros, Ordering::Relaxed);
                NER_QUEUE_WAIT_MICROS_TOTAL.fetch_add(queue_wait_micros, Ordering::Relaxed);
                NER_QUEUE_SAMPLES.fetch_add(1, Ordering::Relaxed);
                let run_started = std::time::Instant::now();
                let candidates = model
                    .as_mut()
                    .map_err(|error| error.clone())
                    .and_then(|model| {
                        extract_candidates(model, &request.source, &request.language)
                    });
                let run_micros = run_started.elapsed().as_micros() as u64;
                NER_LAST_RUN_MICROS.store(run_micros, Ordering::Relaxed);
                NER_RUN_MICROS_TOTAL.fetch_add(run_micros, Ordering::Relaxed);
                NER_RUN_SAMPLES.fetch_add(1, Ordering::Relaxed);
                let _ = request.response.send(candidates);
                // Released only after the answer, so the counter reflects the
                // real backlog including an inference that overran its deadline.
                NER_QUEUED.fetch_sub(1, Ordering::Relaxed);
            }
        })
        .map(|_| requests)
        .map_err(|error| format!("could not start GLiNER2.5 worker: {error}"))
}

/// Runs `init` once and returns either the initialized value or the cached
/// initialization error to every caller. Extracted so the single-execution
/// guarantee is testable without touching the process-global worker.
fn get_or_init_result<T>(
    cell: &OnceLock<Result<T, String>>,
    init: impl FnOnce() -> Result<T, String>,
) -> Result<&T, String> {
    match cell.get_or_init(init) {
        Ok(value) => Ok(value),
        Err(error) => Err(error.clone()),
    }
}

fn extract_candidates(
    model: &mut BoundaryEngine,
    source: &str,
    language: &str,
) -> Result<Vec<Candidate>, String> {
    let labels = ENTITY_LABELS
        .iter()
        .map(|label| (*label).to_string())
        .collect();
    let tasks = [SchemaTask::Entities(labels)];
    let mut params = BoundaryParams::default();
    let (global_threshold, location_threshold, organization_threshold) = effective_thresholds();
    // The engine drops mentions below `params.threshold`, so it must see the
    // most permissive class threshold; the per-class filter below applies the
    // stricter value afterwards.
    params.threshold = global_threshold.min(organization_threshold);

    let output = model
        .extract_long_with(source, &tasks, &params, Default::default())
        .map_err(|error| format!("GLiNER2.5 inference failed: {error}"))?;

    Ok(output
        .mentions
        .into_iter()
        .filter_map(|mention| {
            let kind = entity_kind(&mention.field)?;
            let threshold = match kind {
                "LOCATION" => location_threshold,
                "ORG" => organization_threshold,
                _ => global_threshold,
            };
            if mention.score < threshold {
                return None;
            }
            let text = source.get(mention.char_start..mention.char_end)?;
            if !has_name_shape(text, language) {
                return None;
            }
            Some(Candidate {
                text: text.to_string(),
                start: mention.char_start,
                end: mention.char_end,
                entity_type: Some(kind.to_string()),
            })
        })
        .collect())
}

/// The thresholds the extractor actually applies. Organizations carry the
/// weakest zero-shot signal: synthetic company names such as "Büro Steinbach"
/// land around 0.5 while person and location mentions are usually well above
/// 0.8. A single flat threshold either loses those organizations or lets
/// common nouns through.
fn effective_thresholds() -> (f32, f32, f32) {
    let global = threshold_from_env("BRAINRUST_NER_THRESHOLD", 0.80);
    let location = threshold_from_env("BRAINRUST_NER_LOCATION_THRESHOLD", 0.90);
    let organization = threshold_from_env("BRAINRUST_NER_ORG_THRESHOLD", global.min(0.50));
    (global, location, organization)
}

/// Identity of the GLiNER runtime for the persistent cache key. It covers the
/// mode, whether a model is installed, the content digest of the selected
/// model variant and the effective thresholds. Cached once per process: the
/// model and the environment are fixed for the lifetime of the worker.
pub fn ner_cache_identity() -> String {
    static IDENTITY: OnceLock<String> = OnceLock::new();
    IDENTITY
        .get_or_init(|| {
            let mode = requested_mode();
            let dir = model_dir();
            let installed = has_local_model(&dir);
            // Hash every installed variant, not just the first one: the
            // loader may select fp32/fp16 by hardware, and the identity must
            // follow the content that is actually available.
            let mut variants: Vec<String> = ["fp32_25", "fp16_25", "fp16"]
                .iter()
                .map(|variant| dir.join(variant))
                .filter(|path| path.join("boundary_manifest.json").is_file())
                .map(|path| {
                    let name = path
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    format!(
                        "{name}:{}",
                        semantic_core::content_fingerprint::directory_fingerprint(
                            &path,
                            b"visualner-gliner-model"
                        )
                    )
                })
                .collect();
            variants.sort();
            let model = if variants.is_empty() {
                "absent".to_string()
            } else {
                variants.join(",")
            };
            let (global, location, organization) = effective_thresholds();
            format!(
                "mode={mode};installed={installed};model={model};thresholds={global:.6}/{location:.6}/{organization:.6}"
            )
        })
        .clone()
}

/// Resolves the bundled ONNX Runtime for GLiNER and exports it for the
/// process. Call this once **before** starting worker threads.
///
/// `std::env::set_var` mutates process-global state; doing it from the model
/// thread could race with any other environment access. The binary calls this
/// from `main`, and library embedders that enable GLiNER must call it during
/// their single-threaded startup. When the variable is already set, or no
/// bundled library exists, this is a no-op.
pub fn configure_runtime() {
    static CONFIGURED: std::sync::OnceLock<()> = std::sync::OnceLock::new();
    CONFIGURED.get_or_init(|| {
        if std::env::var_os("ORT_DYLIB_PATH").is_some() {
            return;
        }
        let model_dir = model_dir();
        for name in ["libonnxruntime.so", "libonnxruntime.so.1.23.2"] {
            let candidate = model_dir.join(name);
            if candidate.is_file() {
                std::env::set_var("ORT_DYLIB_PATH", candidate);
                break;
            }
        }
    });
}

fn load_model(model_dir: &std::path::Path) -> Result<BoundaryEngine, String> {
    gliner25_rs::init("visualner-gliner25");
    let config = BoundaryConfig::new(model_dir)
        .with_execution(ExecutionMode::Standard)
        .with_intra_threads(ner_ort_threads());
    BoundaryEngine::new(config).map_err(|error| {
        let message = format!("GLiNER2.5 initialization failed: {error}");
        eprintln!("visualner: {message}");
        message
    })
}

fn threshold_from_env(name: &str, fallback: f32) -> f32 {
    std::env::var(name)
        .ok()
        .and_then(|value| value.parse::<f32>().ok())
        .filter(|value| (0.0..=1.0).contains(value))
        .unwrap_or(fallback)
}

fn model_disabled() -> bool {
    std::env::var("BRAINRUST_NER_MODEL").is_ok_and(|value| is_disabled_value(&value))
}

fn model_dir() -> PathBuf {
    if let Some(path) = std::env::var_os("GLINER25_MODEL_DIR") {
        return PathBuf::from(path);
    }
    if let Some(root) = std::env::var_os("VISUALNER_MODEL_DIR") {
        return PathBuf::from(root).join("gliner2.5-multi-v1-onnx");
    }
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".local/share/visualner/models/gliner2.5-multi-v1-onnx")
}

fn has_local_model(path: &std::path::Path) -> bool {
    ["fp32_25", "fp16_25", "fp16"]
        .iter()
        .any(|variant| path.join(variant).join("boundary_manifest.json").is_file())
}

fn entity_kind(label: &str) -> Option<&'static str> {
    match label {
        "person" => Some("PERSON"),
        "organization" => Some("ORG"),
        "location" => Some("LOCATION"),
        "book" | "television program" | "play" => Some("WORK"),
        "award" => Some("AWARD"),
        "historical event" => Some("EVENT"),
        "facility" => Some("FACILITY"),
        "product" => Some("PRODUCT"),
        "brand" => Some("BRAND"),
        "animal" | "species" => Some("ANIMAL"),
        "food" | "dish" => Some("FOOD"),
        "vehicle" => Some("VEHICLE"),
        "law" => Some("LAW"),
        "court case" => Some("COURT_CASE"),
        "norp" | "political group" => Some("NORP"),
        "disease" => Some("DISEASE"),
        "technology" | "software" => Some("TECHNOLOGY"),
        "artwork" => Some("ARTWORK"),
        "celestial body" => Some("CELESTIAL"),
        _ => None,
    }
}

/// Reject lowercase common nouns returned by a zero-shot prompt while
/// retaining uncased writing systems and mixed-case names such as iPhone.
fn has_name_shape(text: &str, language: &str) -> bool {
    let profiles = &semantic_core::lexicon::lexicon().language_profiles;
    !profiles.is_cased(language) || text.chars().any(char::is_uppercase)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    #[test]
    fn a_silent_inference_times_out_instead_of_blocking_the_caller() {
        let (sender, receiver) = mpsc::channel();
        let error = receive_candidates(receiver, Duration::from_millis(20))
            .expect_err("a silent worker must not block the caller");
        assert!(error.contains("no response within 20 ms"), "{error}");
        drop(sender);
    }

    #[test]
    fn ort_thread_settings_are_bounded() {
        assert_eq!(ort_threads_setting(None), DEFAULT_ORT_THREADS);
        assert_eq!(ort_threads_setting(Some("0")), DEFAULT_ORT_THREADS);
        assert_eq!(ort_threads_setting(Some("2")), 2);
        assert_eq!(ort_threads_setting(Some("1000")), MAX_ORT_THREADS);
    }

    #[test]
    fn queue_capacity_and_deadline_settings_are_bounded() {
        assert_eq!(queue_capacity_setting(None), DEFAULT_QUEUE_CAPACITY);
        assert_eq!(queue_capacity_setting(Some("0")), DEFAULT_QUEUE_CAPACITY);
        assert_eq!(
            queue_capacity_setting(Some("not-a-number")),
            DEFAULT_QUEUE_CAPACITY
        );
        assert_eq!(queue_capacity_setting(Some("1")), 1);
        assert_eq!(queue_capacity_setting(Some("999999")), MAX_QUEUE_CAPACITY);

        assert_eq!(
            timeout_setting(None),
            Duration::from_millis(DEFAULT_INFERENCE_TIMEOUT_MS)
        );
        assert_eq!(
            timeout_setting(Some("0")),
            Duration::from_millis(DEFAULT_INFERENCE_TIMEOUT_MS)
        );
        assert_eq!(timeout_setting(Some("25")), Duration::from_millis(25));
        assert_eq!(
            timeout_setting(Some("999999999999")),
            Duration::from_millis(60 * 60 * 1_000)
        );
    }

    #[test]
    fn concurrent_initialization_runs_the_closure_once() {
        static CELL: OnceLock<Result<usize, String>> = OnceLock::new();
        static CALLS: AtomicUsize = AtomicUsize::new(0);
        std::thread::scope(|scope| {
            let handles: Vec<_> = (0..8)
                .map(|_| {
                    scope.spawn(|| {
                        get_or_init_result(&CELL, || {
                            CALLS.fetch_add(1, Ordering::SeqCst);
                            std::thread::sleep(Duration::from_millis(20));
                            Ok(42)
                        })
                        .copied()
                    })
                })
                .collect();
            for handle in handles {
                assert_eq!(handle.join().expect("thread"), Ok(42));
            }
        });
        assert_eq!(CALLS.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn worker_reports_a_model_load_failure_instead_of_an_empty_success() {
        let root = std::env::temp_dir().join(format!(
            "brainrust-ner-failure-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or_default()
        ));
        std::fs::create_dir_all(root.join("fp32_25")).expect("model dir");
        std::fs::write(root.join("fp32_25/boundary_manifest.json"), b"not-json").expect("manifest");
        let sender = spawn_worker(root.clone()).expect("worker starts");
        let (response, result) = mpsc::channel();
        sender
            .send(ModelRequest {
                source: "Alice met Bob".to_string(),
                language: "en".to_string(),
                enqueued_at: std::time::Instant::now(),
                response,
            })
            .expect("request");
        match result.recv().expect("response") {
            Err(message) => assert!(
                message.contains("GLiNER2.5"),
                "unexpected error message: {message}"
            ),
            Ok(candidates) => {
                panic!("a model load failure must not become an empty success: {candidates:?}")
            }
        }
        std::fs::remove_dir_all(root).expect("cleanup");
    }

    #[test]
    fn model_directory_fingerprint_changes_with_content() {
        let root = std::env::temp_dir().join(format!(
            "brainrust-ner-identity-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or_default()
        ));
        std::fs::create_dir_all(root.join("fp32_25")).expect("model dir");
        std::fs::write(root.join("fp32_25/boundary_manifest.json"), b"one").expect("manifest");
        let fingerprint = |root: &std::path::Path| {
            semantic_core::content_fingerprint::directory_fingerprint(
                root,
                b"visualner-gliner-model",
            )
        };
        let first = fingerprint(&root);
        std::fs::write(root.join("fp32_25/boundary_manifest.json"), b"two").expect("manifest");
        let second = fingerprint(&root);
        assert_ne!(first, second);
        assert_eq!(second, fingerprint(&root));
        std::fs::remove_dir_all(root).expect("cleanup");
    }

    #[test]
    fn additive_gliner_labels_project_to_typed_entity_kinds() {
        for (label, expected) in [
            ("animal", "ANIMAL"),
            ("species", "ANIMAL"),
            ("food", "FOOD"),
            ("vehicle", "VEHICLE"),
            ("law", "LAW"),
            ("court case", "COURT_CASE"),
            ("norp", "NORP"),
            ("disease", "DISEASE"),
            ("technology", "TECHNOLOGY"),
            ("artwork", "ARTWORK"),
            ("celestial body", "CELESTIAL"),
        ] {
            assert_eq!(entity_kind(label), Some(expected), "{label}");
        }
        assert_eq!(entity_kind("untyped"), None);
    }
}
