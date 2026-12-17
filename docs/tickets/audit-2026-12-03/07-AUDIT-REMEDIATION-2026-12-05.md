# BR-NEW-12 — Bonifica dei finding dell'audit 2026-12-05

- **Priorità:** P1
- **Stato:** VERIFICATO (2026-12-05; aggiornato 2026-12-16); push in `4a0815d`,
  BR-NEW-09 chiuso il 2026-12-07; restano parità cross-repo e conferma CI di
  BR-NEW-07.
- **Owner:** workspace `BrainRust` (`semantic-engine`, `overlay-compiler`,
  `semantic-core`, `visualner`, `tools`)
- **Origine:** audit read-only del 2026-12-05 sul worktree `d0fe623` + wave
  BR-NEW-10/11.

## Correzioni applicate

| Finding | Correzione | Evidenza |
| --- | --- | --- |
| Due policy per il mutex avvelenato | `Worker::lock_in_flight` recupera il guard, azzera il veleno e rimuove la chiave; `FlightGuard` usa quella funzione | `semantic-engine/src/protocol.rs::FlightGuard::drop`; test `a_poisoned_in_flight_lock_is_recovered_and_cleared` |
| Contratto chain divergente dalla doc | La doc dichiara `previous_settled_png_blurred` e il blur 12; le stringhe sono costanti uniche usate dal producer | `overlay-compiler/.../coalesce/cumulative.rs`; `docs/operations/editorial-chains.md`; test `the_operations_note_matches_the_emitted_contract_values` |
| `chain_mode` ri-derivato dai params | `apply_chain_camera` riceve il flag dalla richiesta; `cumulative_enabled` è l'unico lettore del knob | `planner/coalesce.rs`; `coalesce/cumulative.rs` |
| `TIMELINE_DATE_CARD` literal | Costante `TEMPLATE_TIMELINE_DATE_CARD` in `editorial_plan_v2`; i moduli di produzione la importano | `overlay-compiler/src/editorial_plan_v2/mod.rs` |
| Normalizzazione BCP-47 duplicata | `semantic_core::text::base_language` sostituisce le ~35 copie, incluso il fallback `"en"` irraggiungibile | `semantic-core/src/text.rs`; `lexicon/cues.rs` |
| Probe di debug | Rimossi `semantic-engine/tests/zz_probe.rs` e `visualner/tests/zz_analysis_probe.rs` (untracked, nessuna asserzione) | `git status` |
| `allow_work_subject` ignorato nel fallback | Il fallback avverbio propaga il flag; un test copre WORK ammesso e rifiutato | `semantic-engine/src/events/proximity.rs`; `events_tests.rs::the_adverb_fallback_honours_allow_work_subject` |
| Richiesta serializzata due volte | `request_body` produce i byte una volta; `fingerprint_body` e `DiskCache::key_from_body` li riusano | `cache/fingerprint.rs`; `protocol/worker.rs` |
| Chiavi cache fail-closed | `request_body`/`request_fingerprint`/`DiskCache::key` restituiscono `Result`; nessun `unwrap_or_default()` | `cache/fingerprint.rs`; `cache/disk.rs` |
| Risposta con `manifest:null` | `from_utf8` è un invariante esplicito, non un fallback silenzioso | `semantic-engine/src/protocol.rs` |
| Gate che duplicano conoscenza | `is_test_path` vive in `tools/rust_metrics.py`; il report O(n²) del census gira solo con `--report` | `tools/structural_budget.py`; `tools/dead_code_census.py` |
| Probe con path assoluto personale | `zz_ner_probe` usa `GLINER25_MODEL_DIR` o `$HOME`, come i test del modello | `visualner/tests/zz_ner_probe.rs` |
| Ratchet strutturale | `analyze` è tornato sotto i limiti congelati estraendo `serve_canonical_projection`; `disk.rs` resta sotto 800 LOC | `structural_budget.py --check` → `ok (286 production files)` |

## Criteri non raggiungibili in questa sessione

1. **Push e cinque run CI verdi** (BR-NEW-07): richiedono autorizzazione al
   push, non presente.
2. **Parità golden `refactored` col binario release**: il consumer Go non è
   disponibile in questo checkout.
3. **Benchmark e RSS 50/200 scene** (BR-NEW-09): richiedono un corpus e una
   misura dedicata; nessun numero è stato prodotto.
4. **Contratto `probe_file` con campi opzionali**: cambiare `duration_sec`/
   `fps` a `Option` è una modifica wire che richiede l'allineamento Go.

`search_queries` non è più un criterio non raggiungibile: il file passa
20/20 su questo albero, quindi il debito TICKET-50/51 non si riproduce più.

Aggiornamento 2026-12-16: il cut è pushato su `main` in `4a0815d`; il benchmark
a 50/200 scene è in BR-NEW-09 (chiuso 2026-12-07). Restano la parità golden
`refactored` col binario release e le cinque run CI verdi pubbliche.

## Verifica eseguita

```sh
cargo fmt --all -- --check                    # RC 0
cargo check --workspace --all-targets --locked # RC 0 (14m 17s, target condiviso)
cargo clippy --workspace --all-targets --locked -- -D warnings # RC 0
cargo test -p semantic-engine --lib poisoned   # 2 passed
cargo test -p semantic-engine --lib the_adverb_fallback # 1 passed
cargo test -p overlay-compiler --lib cumulative # 8 passed
cargo test -p semantic-core --lib base_language # 2 passed
cargo test -p semantic-engine --test search_queries # 20 passed (0 failed)
python3 tools/structural_budget.py --check     # RC 0, 286 production files
python3 -m unittest discover -s tools -p 'test_*.py' # 7 passed
python3 tools/dead_code_census.py --check      # RC 0, 0 frozen, 3 documented allows
```

I test sopra coprono ogni correzione con effetti runtime (lock, avverbio,
contratto chain, normalizzazione lingua). Il gate strutturale è tornato verde
dopo aver riportato `analyze` e `disk.rs` sotto i limiti congelati, senza
alzare `LIMITS`. La suite lib completa di `semantic-engine` (233 test) è
passata su questo stesso albero (`RC=0`).
