//! Per-scene cache for the pure phase of script analysis.
//!
//! Phase 1 is scene-local and independent of the cross-scene identity registry:
//! UDPipe/tokenisation, local NER, dates/numbers/places and the retained
//! temporal facts. It is the expensive half of `analyze_script`, and the same
//! scene text appears in a replay or in two jobs that share a paragraph.
//!
//! The key is SHA-256 over the scene text, the language, the analyzer
//! versions, the effective script context, the reference date and the entity
//! safety cap, widened with the same runtime identity as the manifest cache.
//! A disk entry outlives the process that wrote it, so a change to an embedded
//! lexicon, a model file, the GLiNER configuration or the binary must miss
//! even when the hand-written analyzer labels did not move.
//!
//! Phase 2 (identity registration, coreference, discourse, linker, visual
//! consolidation) is deliberately NOT cached here: it depends on the registry
//! built from every earlier scene, so caching it per scene could leak
//! cross-script coreference.
//!
//! Reads are fail-closed: a truncated file, a payload for another key or
//! language, or an unknown format is a miss and the entry is removed. Writes
//! are atomic (`*.part` then rename), so a concurrent reader never observes a
//! partial scene.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use semantic_core::text::lowercase_hex;
use semantic_core::{AnalyzerVersions, TemporalFact};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::cache_identity;
use super::disk::CACHE_DIR_ENV;

/// Bumped whenever the scene payload shape changes.
const SCENE_CACHE_FORMAT: u32 = 2;
const KEY_PREFIX: &str = "scene-";
/// Optional byte budget for the scene directory.
pub const SCENE_CACHE_BYTES_ENV: &str = "SEMANTIC_SCENE_CACHE_MAX_BYTES";
/// Default bound: 512 MiB of serialized scene drafts.
pub const DEFAULT_SCENE_CACHE_BYTES: u64 = 512 * 1024 * 1024;
const PRUNE_EVERY_WRITES: u64 = 64;

/// Configured-but-unopenable scene caches observed in this process. This is the
/// counter that distinguishes a degraded cache from a disabled one.
static SCENE_CACHE_OPEN_ERRORS: AtomicU64 = AtomicU64::new(0);

/// Number of scene-cache open failures since process start.
pub fn open_errors() -> u64 {
    SCENE_CACHE_OPEN_ERRORS.load(Ordering::Relaxed)
}
const STALE_PART_AGE: Duration = Duration::from_secs(60 * 60);

/// Phase-1 output for one scene. `analysis.tokens` carries the token stream
/// phase 2 needs; the cache stores it beside the analysis because the wire
/// `Analysis` serializer deliberately skips tokens.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LocalSceneDraft {
    pub scene_id: String,
    pub analysis: visualner::Analysis,
    pub temporal_facts: Vec<TemporalFact>,
}

#[derive(Serialize)]
struct PayloadRef<'a> {
    cache_format: u32,
    key: &'a str,
    language: &'a str,
    draft: &'a LocalSceneDraft,
    tokens: &'a [visualner::AnalyzedToken],
}

#[derive(Deserialize)]
struct Payload {
    cache_format: u32,
    key: String,
    language: String,
    draft: LocalSceneDraft,
    tokens: Vec<visualner::AnalyzedToken>,
}

/// Effective state of a configured scene cache. The manifest/disk cache has
/// the same counters; without them a broken scene store is indistinguishable
/// from a deliberately disabled one (BR-AUDIT-30's defect, repeated here).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SceneCacheStats {
    pub max_bytes: u64,
    pub writes: u64,
    pub read_errors: u64,
    pub write_errors: u64,
    pub invalid_entries: u64,
    pub prunes: u64,
}

/// Content-addressed scene store rooted at `<SEMANTIC_CACHE_DIR>/scenes`.
pub struct SceneCache {
    root: PathBuf,
    max_bytes: u64,
    writes: AtomicU64,
    read_errors: AtomicU64,
    write_errors: AtomicU64,
    invalid_entries: AtomicU64,
    prunes: AtomicU64,
    /// Single-flight guard: with `par_iter`, several workers can cross a
    /// `PRUNE_EVERY_WRITES` boundary while an earlier scan is still running.
    /// Only one scan at a time is allowed; the next boundary retries.
    pruning: AtomicBool,
}

impl SceneCache {
    /// Opens the scene cache under the same directory as the manifest cache.
    /// Unset configuration disables it; analysis never fails over a cache.
    pub fn from_env() -> Option<Self> {
        Self::from_env_result().ok().flatten()
    }

    /// Like [`SceneCache::from_env`], but keeps the reason a configured store
    /// could not be opened. Silently returning `None` made an I/O failure look
    /// like a deliberate memory-only deployment, which hides a real incident
    /// (the same defect BR-AUDIT-30 fixed for the manifest cache).
    pub fn from_env_result() -> Result<Option<Self>, String> {
        let Some(root) = std::env::var_os(CACHE_DIR_ENV) else {
            return Ok(None);
        };
        if root.is_empty() {
            return Ok(None);
        }
        let max_bytes = std::env::var(SCENE_CACHE_BYTES_ENV)
            .ok()
            .and_then(|value| value.trim().parse::<u64>().ok())
            .filter(|bytes| *bytes > 0)
            .unwrap_or(DEFAULT_SCENE_CACHE_BYTES);
        Self::from_root_result(PathBuf::from(root), max_bytes)
    }

    /// The testable core of [`SceneCache::from_env_result`]: an explicitly
    /// supplied root is opened, or the reason is returned and counted.
    pub fn from_root_result(root: PathBuf, max_bytes: u64) -> Result<Option<Self>, String> {
        match Self::open(root.join("scenes"), max_bytes) {
            Ok(cache) => Ok(Some(cache)),
            Err(error) => {
                SCENE_CACHE_OPEN_ERRORS.fetch_add(1, Ordering::Relaxed);
                Err(format!(
                    "{CACHE_DIR_ENV} is set but the scene cache cannot be opened: {error}"
                ))
            }
        }
    }

    /// Opens (creating if needed) `root` and prunes it to `max_bytes`.
    pub fn open(root: PathBuf, max_bytes: u64) -> io::Result<Self> {
        fs::create_dir_all(&root)?;
        let cache = Self {
            root,
            max_bytes,
            writes: AtomicU64::new(0),
            read_errors: AtomicU64::new(0),
            write_errors: AtomicU64::new(0),
            invalid_entries: AtomicU64::new(0),
            prunes: AtomicU64::new(0),
            pruning: AtomicBool::new(false),
        };
        cache.prune();
        Ok(cache)
    }

    /// Counters for the health response. A cache miss caused by a missing
    /// entry is normal and is not counted; an unreadable file, a corrupt
    /// payload or a failed write is.
    pub fn stats(&self) -> SceneCacheStats {
        SceneCacheStats {
            max_bytes: self.max_bytes,
            writes: self.writes.load(Ordering::Relaxed),
            read_errors: self.read_errors.load(Ordering::Relaxed),
            write_errors: self.write_errors.load(Ordering::Relaxed),
            invalid_entries: self.invalid_entries.load(Ordering::Relaxed),
            prunes: self.prunes.load(Ordering::Relaxed),
        }
    }

    /// Digest of the script-wide name context. Computed once per script and
    /// reused by every scene, so the per-scene key never re-serializes the
    /// whole context.
    pub fn context_digest(context: &visualner::ScriptContext) -> String {
        let mut hasher = Sha256::new();
        hasher.update(b"scene-context");
        hasher.update(
            serde_json::to_vec(&(
                &context.person_name_tokens,
                &context.person_names,
                &context.person_aliases,
                &context.person_surnames,
            ))
            .unwrap_or_default(),
        );
        lowercase_hex(&hasher.finalize())
    }

    /// SHA-256 over every input that can change the phase-1 draft: text,
    /// language, analyzer versions, the script-context digest, reference date,
    /// safety cap and the runtime identity (build, lexicon, UDPipe, GLiNER,
    /// overrides).
    pub fn key(
        text: &str,
        language: &str,
        analyzers: &AnalyzerVersions,
        context_digest: &str,
        reference_date: Option<&str>,
        safety_cap: usize,
    ) -> String {
        let mut hasher = Sha256::new();
        hasher.update(SCENE_CACHE_FORMAT.to_le_bytes());
        hasher.update(language.as_bytes());
        hasher.update([0u8]);
        hasher.update(text.as_bytes());
        hasher.update([0u8]);
        // `AnalyzerVersions` has a stable serde shape; the JSON bytes are only
        // an internal key component, never a wire value.
        hasher.update(serde_json::to_vec(analyzers).unwrap_or_default());
        hasher.update([0u8]);
        // The context is derived from every scene, not from this scene alone:
        // two scripts that share a scene but state different people must not
        // share the cached mentions.
        hasher.update(context_digest.as_bytes());
        hasher.update([0u8]);
        match reference_date {
            Some(date) => {
                hasher.update(b"date:");
                hasher.update(date.as_bytes());
            }
            None => hasher.update(b"date:none"),
        }
        hasher.update([0u8]);
        hasher.update(safety_cap.to_le_bytes());
        hasher.update([0u8]);
        hasher.update(cache_identity(language).as_bytes());
        format!("{KEY_PREFIX}{}", lowercase_hex(&hasher.finalize()))
    }

    /// Returns the stored draft when every check holds, otherwise `None`.
    pub fn load(&self, key: &str, language: &str) -> Option<LocalSceneDraft> {
        let path = self.path(key);
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) => {
                // A missing entry is a normal cache miss, not an incident.
                if error.kind() != io::ErrorKind::NotFound {
                    self.read_errors.fetch_add(1, Ordering::Relaxed);
                }
                return None;
            }
        };
        let payload: Payload = match serde_json::from_slice(&bytes) {
            Ok(payload) => payload,
            Err(_) => {
                self.invalid_entries.fetch_add(1, Ordering::Relaxed);
                let _ = fs::remove_file(&path);
                return None;
            }
        };
        if payload.cache_format != SCENE_CACHE_FORMAT
            || payload.key != key
            || payload.language != language
        {
            self.invalid_entries.fetch_add(1, Ordering::Relaxed);
            return None;
        }
        let mut draft = payload.draft;
        draft.analysis.tokens = payload.tokens;
        visit(&path);
        Some(draft)
    }

    /// Writes one scene atomically, then enforces the byte budget periodically.
    /// Errors degrade the cache, never the request.
    pub fn store(&self, key: &str, language: &str, draft: &LocalSceneDraft) {
        let payload = PayloadRef {
            cache_format: SCENE_CACHE_FORMAT,
            key,
            language,
            draft,
            tokens: &draft.analysis.tokens,
        };
        let Ok(encoded) = serde_json::to_vec(&payload) else {
            self.write_errors.fetch_add(1, Ordering::Relaxed);
            return;
        };
        let path = self.path(key);
        if !self.write_atomic(&path, &encoded) {
            self.write_errors.fetch_add(1, Ordering::Relaxed);
            return;
        }
        let writes = self.writes.fetch_add(1, Ordering::Relaxed) + 1;
        if writes.is_multiple_of(PRUNE_EVERY_WRITES) && !self.pruning.swap(true, Ordering::AcqRel) {
            self.prune();
            self.pruning.store(false, Ordering::Release);
        }
    }

    fn write_atomic(&self, path: &Path, bytes: &[u8]) -> bool {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or_default();
        let part = self.root.join(format!(
            ".{}.{}.{}.part",
            path.file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default(),
            std::process::id(),
            nanos
        ));
        if fs::write(&part, bytes).is_err() {
            let _ = fs::remove_file(&part);
            return false;
        }
        if fs::rename(&part, path).is_err() {
            let _ = fs::remove_file(&part);
            return false;
        }
        true
    }

    fn path(&self, key: &str) -> PathBuf {
        self.root.join(format!("{key}.json"))
    }

    /// Removes stale part files and the oldest entries until the byte budget
    /// holds. A failed scan keeps the evidence already on disk.
    fn prune(&self) {
        self.prunes.fetch_add(1, Ordering::Relaxed);
        let Ok(entries) = fs::read_dir(&self.root) else {
            return;
        };
        let now = SystemTime::now();
        let mut files: Vec<(PathBuf, u64, SystemTime)> = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(metadata) = entry.metadata() else {
                continue;
            };
            if !metadata.is_file() {
                continue;
            }
            let name = path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("");
            if name.ends_with(".part") {
                let stale = metadata
                    .modified()
                    .ok()
                    .and_then(|modified| now.duration_since(modified).ok())
                    .is_some_and(|age| age > STALE_PART_AGE);
                if stale {
                    let _ = fs::remove_file(&path);
                }
                continue;
            }
            if !name.starts_with(KEY_PREFIX) {
                continue;
            }
            files.push((
                path,
                metadata.len(),
                metadata.modified().unwrap_or(UNIX_EPOCH),
            ));
        }
        let mut total: u64 = files.iter().map(|(_, size, _)| *size).sum();
        if total <= self.max_bytes {
            return;
        }
        files.sort_by_key(|(_, _, modified)| *modified);
        for (path, size, _) in files {
            if total <= self.max_bytes {
                break;
            }
            if fs::remove_file(&path).is_ok() {
                total = total.saturating_sub(size);
            }
        }
    }
}

/// Refresh the modification stamp so `prune` evicts by least-recent use.
fn visit(path: &Path) {
    if let Ok(file) = fs::OpenOptions::new().write(true).open(path) {
        let _ = file.set_modified(SystemTime::now());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use visualner::AnalyzedToken;

    fn temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("brainrust-{label}-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    /// BR-RES-07: a configured cache that cannot be opened keeps its reason
    /// and increments the counter. `None` (not configured) and `Err` (broken)
    /// are now distinguishable.
    #[test]
    fn a_configured_but_unopenable_scene_cache_is_not_silent() {
        let dir = temp_dir("scene-open-error");
        let blocker = dir.join("blocked");
        fs::write(&blocker, b"not a directory").expect("blocker file");
        let before = open_errors();
        let error = match SceneCache::from_root_result(blocker, 1 << 20) {
            Ok(_) => panic!("a regular file cannot host the scene cache"),
            Err(error) => error,
        };
        assert!(error.contains(CACHE_DIR_ENV), "{error}");
        assert!(open_errors() > before, "the failure must be counted");
        assert!(SceneCache::from_root_result(dir.clone(), 1 << 20)
            .expect("a directory opens")
            .is_some());
        let _ = fs::remove_dir_all(&dir);
    }

    fn scene_key(text: &str, language: &str, analyzers: &AnalyzerVersions) -> String {
        let context = visualner::ScriptContext::default();
        let digest = SceneCache::context_digest(&context);
        SceneCache::key(text, language, analyzers, &digest, None, 10)
    }

    fn draft(scene_id: &str) -> LocalSceneDraft {
        LocalSceneDraft {
            scene_id: scene_id.to_string(),
            analysis: visualner::Analysis {
                entities: Vec::new(),
                tokens: vec![AnalyzedToken {
                    text: "alpha".to_string(),
                    lemma: None,
                    upos: None,
                    features: None,
                    dependency: None,
                    id: None,
                    head: None,
                    sentence_id: None,
                    start: 0,
                    end: 5,
                }],
                sentence_spans: vec![semantic_core::SentenceSpan {
                    start_byte: 0,
                    end_byte: 5,
                }],
                relations: Vec::new(),
                lower_thirds: Vec::new(),
                bullets: Vec::new(),
                chart_points: Vec::new(),
                temporal_facts: Vec::new(),
                numeric_facts: Vec::new(),
            },
            temporal_facts: Vec::new(),
        }
    }

    #[test]
    fn scene_key_changes_with_text_language_and_analyzers() {
        let analyzers = crate::analyzer_versions();
        let base = scene_key("alpha", "it", &analyzers);
        assert_ne!(base, scene_key("alpha beta", "it", &analyzers));
        assert_ne!(base, scene_key("alpha", "en", &analyzers));
        let mut changed = analyzers.clone();
        changed.visualner = "visualner.changed".to_string();
        assert_ne!(base, scene_key("alpha", "it", &changed));
    }

    #[test]
    fn scene_key_changes_with_context_reference_date_and_safety_cap() {
        let analyzers = crate::analyzer_versions();
        let mut context = visualner::ScriptContext::default();
        let base_digest = SceneCache::context_digest(&context);
        let base = SceneCache::key("alpha", "it", &analyzers, &base_digest, None, 10);
        assert_ne!(
            base,
            SceneCache::key(
                "alpha",
                "it",
                &analyzers,
                &base_digest,
                Some("2026-11-26"),
                10
            )
        );
        assert_ne!(
            base,
            SceneCache::key("alpha", "it", &analyzers, &base_digest, None, 11)
        );
        context
            .person_surnames
            .insert("rossi".to_string(), "Mario Rossi".to_string());
        let surname_digest = SceneCache::context_digest(&context);
        assert_ne!(base_digest, surname_digest);
        let with_surname = SceneCache::key("alpha", "it", &analyzers, &surname_digest, None, 10);
        assert_ne!(base, with_surname);
        context.person_name_tokens.insert("mario".to_string());
        assert_ne!(
            surname_digest,
            SceneCache::context_digest(&context),
            "a new name token must move the context digest"
        );
    }

    #[test]
    fn scene_round_trip_preserves_tokens_and_rejects_wrong_language() {
        let root = temp_dir("scene-cache");
        let cache = SceneCache::open(root.clone(), 1 << 20).expect("cache");
        let analyzers = crate::analyzer_versions();
        let key = scene_key("alpha", "it", &analyzers);
        let stored = draft("s1");
        cache.store(&key, "it", &stored);
        let loaded = cache.load(&key, "it").expect("hit");
        assert_eq!(loaded.analysis.tokens, stored.analysis.tokens);
        assert_eq!(
            loaded.analysis.sentence_spans,
            stored.analysis.sentence_spans
        );
        assert!(cache.load(&key, "en").is_none());
        fs::remove_dir_all(root).expect("cleanup");
    }

    #[test]
    fn changed_key_is_a_miss() {
        let root = temp_dir("scene-cache-miss");
        let cache = SceneCache::open(root.clone(), 1 << 20).expect("cache");
        let analyzers = crate::analyzer_versions();
        let key = scene_key("alpha", "it", &analyzers);
        cache.store(&key, "it", &draft("s1"));
        assert!(cache
            .load(&scene_key("beta", "it", &analyzers), "it")
            .is_none());
        fs::remove_dir_all(root).expect("cleanup");
    }

    #[test]
    fn corrupt_and_mismatched_entries_are_counted_as_invalid() {
        let root = temp_dir("scene-cache-invalid");
        let cache = SceneCache::open(root.clone(), 1 << 20).expect("cache");
        let analyzers = crate::analyzer_versions();
        let key = scene_key("alpha", "it", &analyzers);

        fs::write(cache.path(&key), b"{").expect("corrupt entry");
        assert!(cache.load(&key, "it").is_none());
        assert_eq!(cache.stats().invalid_entries, 1);

        cache.store(&key, "it", &draft("s1"));
        assert!(cache.load(&key, "en").is_none());
        assert_eq!(cache.stats().invalid_entries, 2);
        fs::remove_dir_all(root).expect("cleanup");
    }

    #[test]
    fn read_and_write_failures_are_counted_instead_of_silent() {
        let root = temp_dir("scene-cache-errors");
        let cache = SceneCache::open(root.clone(), 1 << 20).expect("cache");
        let analyzers = crate::analyzer_versions();
        let key = scene_key("alpha", "it", &analyzers);

        // Replace the cache directory with a regular file: every subsequent
        // read and write fails with ENOTDIR.
        fs::remove_dir_all(&root).expect("remove cache dir");
        fs::write(&root, b"not a directory").expect("blocker");

        assert!(cache.load(&key, "it").is_none());
        assert_eq!(cache.stats().read_errors, 1);
        cache.store(&key, "it", &draft("s1"));
        assert_eq!(cache.stats().write_errors, 1);

        fs::remove_file(&root).expect("cleanup file");
    }

    #[test]
    fn opening_and_pruning_report_their_counters() {
        let root = temp_dir("scene-cache-stats");
        let cache = SceneCache::open(root.clone(), 1 << 20).expect("cache");
        let stats = cache.stats();
        assert_eq!(stats.max_bytes, 1 << 20);
        assert_eq!(stats.writes, 0);
        assert!(stats.prunes >= 1, "open performs one prune");
        fs::remove_dir_all(root).expect("cleanup");
    }
}
