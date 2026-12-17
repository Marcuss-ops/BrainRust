# Audit 2026-12-03 — findings BR-NEW-01…05

**Origine:** audit architetturale esterno del 2026-12-03 su
`Marcuss-ops/BrainRust@78be68d` (`main`), metodo dell'audit 2026-11-29.
**Verifica locale:** 2026-12-03, worktree `BrainRust` sul commit `78be68d`.
**Stato:** 8 finding corretti e coperti da test · follow-up aperti (07, 08); 09 chiuso, 10/11 chiusi, 12 verificato. Cut pushato su `main` in `4a0815d` (2026-12-16).

**Committato il 2026-12-07:** `1a590d9af` — corsia di encode audio a segmenti
paralleli (8 file, incluso `render_audio_execution/segmented.rs`), misurata a
6,87 s su un master lineare da 19m10s. `cargo test -p pipelinegen-muscles
--test render_audio_plan -- --skip benchmark`: 8 passed. Il lavoro è tracciato
in `refactored/docs/tickets/pipeline-speed-optimization-2026-12-02/08-*` e
`refactored/docs/tickets/audit-lean-20261207/03-*`; è committato ma il binario
muscles non è ancora ridistribuito, quindi non compare tra i finding chiusi qui.

La verifica dei gate ha inoltre fatto emergere sei problemi che l'audit non
copriva: **BR-NEW-06** è stato chiuso in giornata, gli altri cinque hanno un
ticket dedicato qui sotto. Il workspace test non è quindi ancora verde: due
fallimenti pre-esistenti in `event_taxonomy_44` (BR-NEW-10/11) sono stati
chiusi il 2026-12-05; dal 2026-12-16 il workspace test completo passa (RC 0,
69 target).

Questa wave **non riapre** i ticket `residuals-2026-11-29` chiusi o parziali:
li aggiorna con l'evidenza nuova. BR-NEW-03 è integrato in
[BR-RES-05](../residuals-2026-11-29/05-FEATURE-ENVY-OWNERSHIP.md) e non ha un
ticket duplicato.

## Esito

| ID | Priorità | Titolo | Stato | Evidenza |
| --- | --- | --- | --- | --- |
| BR-NEW-01 | P1 | Single-flight: il flight viene rimosso prima che l'entry canonica sia in cache | CLOSED | `semantic-engine/src/protocol/worker.rs::analyze_canonical`; test `mixed_version_concurrent_requests_share_one_analysis_without_disk` |
| BR-NEW-02 | P1 | Validazione numerica non fail-closed (NaN/infinito) | CLOSED | `pipelinegen-muscles/src/probe.rs::{duration_matches, frame_rate_matches}`; test `duration_rejects_non_finite_and_non_positive_values`, `frame_rate_rejects_non_finite_and_missing_values` |
| BR-NEW-03 | P1 | Il canvas pin sovrascrive lo stile esplicito sulla entity card senza caption | CLOSED | `overlay-compiler/src/editorial_plan_v2/planner/media.rs`; test `explicit_entity_style_survives_the_uncaptioned_canvas_pin` |
| BR-NEW-04 | P1 | Due politiche per il mutex avvelenato | CLOSED | `Worker::lock_cache` + `ManifestCache::repair_invariants`; test `a_poisoned_cache_lock_is_recovered_instead_of_becoming_a_silent_miss`, `repair_restores_accounting_after_an_interrupted_insert` |
| BR-NEW-05 | P2 | Allocazione temporanea in `is_all_caps_word` | CLOSED | `visualner/src/extractor/names.rs`; test `all_caps_word_matches_the_temporary_collection_reference` |

## Follow-up aperti da questa wave

| ID | Priorità | Titolo | Stato | Blocca |
| --- | --- | --- | --- | --- |
| [BR-NEW-06](01-POLISH-IDENTITY-FIXTURE.md) | P0 | Fixture polacco senza identità | CLOSED 2026-12-03 | — |
| [BR-NEW-10](05-EVENT-FRAME-TIME-WIRING.md) | P1 | Le event frame non ricevono `time` | CLOSED 2026-12-05 | — |
| [BR-NEW-11](06-GERMAN-ACTIVE-NEGATION.md) | P1 | Negazione tedesca attiva sopprime la frame | CLOSED 2026-12-05 | — |
| [BR-NEW-07](02-CI-PUBLICATION-AND-GOLDEN-PARITY.md) | P1 | Conferma CI pubblica e parità golden | PARTIAL (2026-12-16) | push `4a0815d` su `main` fatto; gate locali verdi; restano cinque run CI verdi e parità golden release |
| [BR-NEW-08](03-STRUCTURAL-DEBT-RATCHET.md) | P1 | Ridurre le 142 eccezioni strutturali | GATE VERDE 2026-12-16 | `python3 tools/structural_budget.py --check` → ok (292 file, 142 eccezioni, baseline riconciliata 2026-12-16); 11 violazioni chiuse con refactor reale (coalesce 1177→858, presentation 932→765, admission 1108→993), 142 eccezioni restano |
| [BR-NEW-09](04-PERFORMANCE-EVIDENCE.md) | P2 | Benchmark e profiling mancanti | CLOSED 2026-12-07 | `name_classification_bench` (75.91 vs 202.62 ns/chiamata, 0 vs 1.000 allocazioni) e `scripts/bench_scene_scale.py` (50/200 scene: 1.53 vs 7.00 ms/scena, 249/305 MB) |
| [BR-NEW-12](07-AUDIT-REMEDIATION-2026-12-05.md) | P1 | Bonifica dei finding dell'audit 2026-12-05 | VERIFICATO | push `4a0815d` fatto 2026-12-16; restano parità cross-repo e conferma CI (BR-NEW-09 chiuso 2026-12-07) |

## Bonifica dell'audit 2026-12-05

Il nuovo ticket [BR-NEW-12](07-AUDIT-REMEDIATION-2026-12-05.md) raccoglie i
finding dell'audit read-only e le correzioni applicate: policy unica del lock
avvelenato (`in_flight`), costanti del contratto chain con test di parità
doc/codice, costante `TEMPLATE_TIMELINE_DATE_CARD`, `text::base_language`,
rimozione dei probe di debug, propagazione di `allow_work_subject`,
codifica della richiesta una sola volta e chiavi cache fail-closed. Il push
del cut è stato eseguito il 2026-12-16 (`4a0815d`); parità cross-repo, cinque
run CI verdi e benchmark di BR-NEW-09 restano tracciati nei rispettivi ticket;
`search_queries` passa 20/20 e non è più tra i blocchi.

## Dettaglio delle correzioni

### BR-NEW-01 — single-flight

Il leader pubblica l'entry canonica (`fingerprint` nudo, cioè la chiave v3) e
solo dopo `run_single_flight` completa e rimuove il flight. La rilettura sotto
leader slot consulta la chiave canonica, non quella della versione richiesta,
quindi un chiamante v3 e uno v4 condividono la stessa analisi anche con cache
persistente disabilitata. I byte v3 sono prodotti una volta per analisi e la
risposta v3 li riusa; una risposta v4 riproietta i byte canonici.

### BR-NEW-02 — validazione numerica

`duration_matches` e `frame_rate_matches` controllano `is_finite()` **prima**
dei confronti ordinati e rifiutano valori non positivi. I test coprono `NaN`,
`+∞`, `-∞`, zero, negativo, valore mancante e tolleranza superata.

### BR-NEW-03 — precedenza degli stili

Il ramo senza caption ora entra solo se `item.entity_style_id` è vuoto:
**item > canvas pin > default del lane**. Il ramo con caption era già corretto
(BR-RES-05); il test copre entrambi i rami e il fallback.

### BR-NEW-04 — mutex avvelenato

Una sola funzione prende il lock (`Worker::lock_cache`). Sul percorso
avvelenato recupera lo stato, ripara gli invarianti (`total_bytes`, `order`,
`bytes` per entry), azzera il veleno e prosegue. La cache non viene mai
trattata come disabilitata o miss silenzioso, come dichiara
[`degraded-paths.md`](../../contracts/degraded-paths.md).

### BR-NEW-05 — allocazione evitabile

`is_all_caps_word` fa una sola scansione senza `Vec`. Il test di equivalenza
confronta la nuova implementazione con quella a collezione temporanea su un
corpus Unicode (latino, cirillico, greco, CJK, punteggiatura, cifre).

## Baseline CI — stato dei gate

| Gate | Prima | Dopo |
| --- | --- | --- |
| `cargo fmt --all -- --check` | ❌ 6 file | ✅ |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | ❌ non eseguito (fmt) | ✅ dopo 4 correzioni pre-esistenti (`render_context.rs`, `relative.rs`, `analysis.rs`, `identity_lookup.rs`) |
| `python3 tools/structural_budget.py --check` | ❌ baseline ferma al 2026-11-29 | ✅ baseline riconciliata al 2026-12-03 (vedi limite) |
| `python3 tools/dead_code_census.py --check` | ✅ | ✅ (3 allow documentati) |
| `cargo test --workspace --locked` | ❌ non eseguito | ⚠️ suite completa non rieseguita; `search_queries` ✅ 20/20 (2026-12-05), `event_taxonomy_44` ✅ (BR-NEW-10/11) |
| `cargo build --release -p semantic-engine --locked` | ❌ non eseguito | ✅ |

## Limiti verificati

- **Il workspace test non è stato rieseguito per intero**: `event_taxonomy_44`
  è verde dopo BR-NEW-10/11 e il 2026-12-05 `search_queries` passa 20/20,
  quindi il debito TICKET-50/51 non si riproduce più su questo albero. Resta
  la suite completa (tutti i pacchetti e gli integration test) come passo
  manuale, insieme alle cinque run CI.
- **Cinque run CI verdi sul nuovo SHA** non sono state verificate in questa
  sessione: il push su `main` è stato eseguito il 2026-12-16 (`4a0815d`), ma
  `gh` non è autenticato qui. Il gate locale è verde; la conferma pubblica
  resta un passo manuale.
- **Parità golden con `refactored`** usando il binario release non è stata
  rieseguita: il repository consumatore non è stato ricostruito qui.
- **BR-NEW-05 non dichiara un guadagno prestazionale**: la rimozione
  dell'allocazione è verificata staticamente e per equivalenza, non con un
  benchmark.
- **Structural budget**: la baseline era ferma al 2026-11-29 e il gate non era
  mai stato eseguito perché `fmt` falliva prima. I 30 scostamenti pre-esistenti
  sono stati ri-congelati al valore misurato su `78be68d` con owner e
  motivazione; le soglie non sono cambiate e il ratchet riparte da qui. Dopo i
  refactor di questo lavoro il gate è verde: `--check` riporta ok (286 file di
  produzione, 142 eccezioni documentate). Non è una riduzione di complessità:
  è la registrazione del debito reale.

## Verifica 2026-12-16 (chiusura audit 2026-12-16)

Commit `4a0815d` pushato su `main`; worktree pulito. Gate locali verdi:
`cargo fmt --all -- --check` RC 0, `cargo clippy --workspace --all-targets
--locked -- -D warnings` RC 0, `cargo test --workspace --locked --no-fail-fast`
RC 0 (69 target), test GLiNER/ONNX ignorati 2/2 con
`BRAINRUST_NER_MODEL=gliner25`, `tools/structural_budget.py --check` RC 0 (292
file, 142 eccezioni, baseline riconciliata), `tools/dead_code_census.py --check`
RC 0, `lexicon/tools/build_entity_index.py --check` RC 0 (88 entries, 46
collisioni), unittest `tools` 7 OK e `lexicon/tools` 10 OK. Dettaglio in
[audit-2026-12-16](../audit-2026-12-16/00-INDEX.md).

Non verificati su questo SHA: `cargo build --release -p semantic-engine
--locked`, cinque run CI verdi pubbliche (`gh` non autenticato in questa
sessione), parità golden `refactored/testdata/overlay_plan` col binario release,
check language packs/units/place index/no-network/mediaexec.v2 e consumer Go.
