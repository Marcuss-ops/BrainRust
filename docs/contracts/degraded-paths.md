# Degraded paths — declared outcome and observable counter

- **Ticket:** [BR-RES-07](../tickets/residuals-2026-11-29/07-RETRY-AND-FALSE-SUCCESS.md)
- **Date:** 2026-11-29

A path may degrade, but it may not *look like success*. Every row below states
what the code does when the sub-step fails, where that is visible, and which
test distinguishes the degraded case from the healthy one.

| Path | Failure mode | Declared outcome | Observable | Test |
| --- | --- | --- | --- | --- |
| Manifest disk cache open | `SEMANTIC_CACHE_DIR` set, directory cannot be created | Worker keeps running memory-only; opening keeps the reason | `health.disk_unavailable_reason`, `health.disk_cache.*_errors` | `cache::disk::tests` (BR-AUDIT-30) |
| Scene disk cache open | same directory, `<cache>/scenes` cannot be created | Analysis keeps running without phase-1 cache; the key is a miss, never a stale hit | `health.scene_unavailable_reason`, `health.scene_cache_open_errors` | `cache::scene::tests::a_configured_but_unopenable_scene_cache_is_not_silent` |
| Manifest/scene mutex poisoned | another thread panicked while holding the lock | Recovered with `PoisonError::into_inner`, invariants repaired (`repair_invariants`), poison cleared; the cache is still used. It is **not** silently skipped | none needed: no sub-step is skipped | `worker::tests::a_poisoned_cache_lock_is_recovered_instead_of_becoming_a_silent_miss`, `cache::tests::repair_restores_accounting_after_an_interrupted_insert` |
| GLiNER model missing | model file absent | Explicit error, never an empty entity list | error response + `health.ner.model_installed` | `visualner` NER tests (BR-AUDIT-03) |
| NER queue full / timeout | bounded queue saturated | Bounded wait, then an explicit timeout outcome | `health.ner.queued_requests`, `health.ner.timeouts` | worker NER tests (BR-AUDIT-31) |
| Role lexicon for an unsupported language | language not declared | Empty role list is the documented answer for *unsupported*, not for *broken* | — (no error by design) | `roles::tests::every_embedded_role_lexicon_parses` |
| Embedded role/event lexicon corrupt | invalid JSON in a compiled-in asset | Must fail the build/test, never return empty silently | test failure | same test + `events::lexicon` tests |
| Malformed NDJSON request | invalid JSON | `ErrorCode::Decode` response for that line; the process continues | response line | `protocol_tests` |
| Malformed `editorial_plan.v2` | deserialization error | `ErrorCode::Decode`, never an empty plan | response line | `protocol_tests` |
| Wrong `schema_version` | v2 sent as legacy | Explicit decode error, fail closed | response line | `protocol_tests` |
| Render output validation | missing/invalid artifact, wrong duration or non-finite FPS | `MuscleError` (`duration_matches`/`frame_rate_matches` fail closed on NaN and infinities), the job cannot report success | job error | `pipelinegen-muscles::probe::extradata_tests` |
| Copyright transform receipt | hash or probe of the published output fails | Response failure, no receipt attached (was: empty digest / `audio_present=false` reported as success) | error message | `transform_operations::receipt_tests` |
| Scene-cache read | truncated payload / other key | Treated as a miss and the entry removed (fail closed, recompute) | cache misses counter | `cache::scene::tests` |

## Retries

There are **no retry loops in the Rust workspace**: the only occurrence of the
word is the optional `retry` field of a proposal
(`semantic-engine/src/proposals.rs:56`), which is data, not control flow.
Transport retries live on the Go side (`refactored/pkg/retry`); BrainRust
answers one line at a time and fails closed. No deterministic retry exists to
remove, so none is removed and no retry library is added.

## Rule for new code

A fallback is allowed only if it declares one of:

1. an **error** propagated to the caller, or
2. a **degraded outcome** with a counter or a `health` field, or
3. an **intentional empty answer** documented for an unsupported input.

A bare `unwrap_or_default()` on a fallible sub-step is a defect unless the
empty value is one of the three cases above and is covered by a test.
