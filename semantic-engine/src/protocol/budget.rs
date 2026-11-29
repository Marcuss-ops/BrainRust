//! One authority for the concurrency a persistent worker actually uses.
//!
//! NDJSON workers, Rayon scene threads and ONNX intra-op threads used to be
//! resolved independently, so each layer could assume it owned the machine.
//! This module resolves them once, installs the values that must be global,
//! and lets `health` report what is actually running.
//!
//! It deliberately does not change a performance default without a
//! measurement: the ONNX bound keeps the model crate's default unless
//! `BRAINRUST_ORT_THREADS` sets it explicitly. `health` reports the effective
//! values so the measurement matrix in BR-AUDIT-17 can choose a default later
//! instead of guessing one now.

use std::num::NonZeroUsize;

pub const NDJSON_WORKERS_ENV: &str = "SEMANTIC_ENGINE_WORKERS";
pub const SCENE_THREADS_ENV: &str = "SEMANTIC_SCENE_THREADS";
pub const RAYON_THREADS_ENV: &str = "RAYON_NUM_THREADS";

/// The effective concurrency of one worker process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SemanticResourceBudget {
    pub cpus: usize,
    pub ndjson_workers: usize,
    pub scene_threads: usize,
    pub ort_threads: usize,
}

impl SemanticResourceBudget {
    /// What this process uses right now, without installing anything. Used by
    /// embedders and tests that construct a worker directly.
    pub fn observed() -> Self {
        let cpus = available_cpus();
        Self {
            cpus,
            ndjson_workers: ndjson_stdio::default_workers().min(cpus),
            scene_threads: rayon::current_num_threads().max(1),
            ort_threads: visualner::ner_ort_threads(),
        }
    }

    /// Resolves the operator's configuration. Requested values above the CPU
    /// budget are clamped: oversubscribing the host adds latency and memory,
    /// not throughput.
    pub fn resolve() -> Self {
        let cpus = available_cpus();
        let workers = std::env::var(NDJSON_WORKERS_ENV).ok();
        let scene = std::env::var(SCENE_THREADS_ENV).ok();
        let rayon_env = std::env::var(RAYON_THREADS_ENV).ok();
        Self {
            cpus,
            ndjson_workers: workers_setting(workers.as_deref(), cpus),
            scene_threads: scene_threads_setting(scene.as_deref().or(rayon_env.as_deref()), cpus),
            ort_threads: visualner::ner_ort_threads(),
        }
    }

    /// Installs the process-global parts exactly once, before any request is
    /// served. An existing Rayon pool is left alone: a test or embedder that
    /// installed its own pool first keeps it.
    pub fn install(mut self) -> Self {
        let _ = rayon::ThreadPoolBuilder::new()
            .num_threads(self.scene_threads)
            .build_global();
        self.scene_threads = rayon::current_num_threads().max(1);
        self.ort_threads = visualner::set_ner_ort_threads(self.ort_threads);
        self
    }
}

fn available_cpus() -> usize {
    std::thread::available_parallelism()
        .map(NonZeroUsize::get)
        .unwrap_or(1)
}

fn workers_setting(configured: Option<&str>, cpus: usize) -> usize {
    let requested = configured
        .and_then(|value| value.trim().parse::<usize>().ok())
        .filter(|workers| *workers > 0);
    match requested {
        Some(workers) => workers.min(cpus.max(1)),
        None => ndjson_stdio::default_workers().min(cpus.max(1)),
    }
    .max(1)
}

fn scene_threads_setting(configured: Option<&str>, cpus: usize) -> usize {
    configured
        .and_then(|value| value.trim().parse::<usize>().ok())
        .filter(|threads| *threads > 0)
        .unwrap_or(cpus.max(1))
        .clamp(1, cpus.max(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requested_concurrency_is_clamped_to_the_cpu_budget() {
        assert_eq!(workers_setting(Some("32"), 4), 4);
        assert_eq!(workers_setting(Some("3"), 8), 3);
        assert_eq!(
            workers_setting(Some("0"), 8),
            ndjson_stdio::default_workers().min(8)
        );
        assert_eq!(
            workers_setting(None, 2),
            ndjson_stdio::default_workers().min(2)
        );
        assert_eq!(workers_setting(None, 1), 1);

        assert_eq!(scene_threads_setting(Some("64"), 4), 4);
        assert_eq!(scene_threads_setting(Some("2"), 8), 2);
        assert_eq!(scene_threads_setting(Some("garbage"), 8), 8);
        assert_eq!(scene_threads_setting(None, 3), 3);
    }

    #[test]
    fn observed_budget_reports_effective_values() {
        let budget = SemanticResourceBudget::observed();
        assert!(budget.cpus >= 1);
        assert!(budget.ndjson_workers >= 1 && budget.ndjson_workers <= budget.cpus);
        assert!(budget.scene_threads >= 1);
        assert!((1..=visualner::MAX_ORT_THREADS).contains(&budget.ort_threads));
    }
}
