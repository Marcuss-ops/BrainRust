# Residui audit 2026-11-29 — lavoro non ancora coperto

**Origine:** audit esterno del 2026-11-29 su `BrainRust@34e40f02`, verificato in
locale il 2026-11-29 contro il worktree corrente.

Questa wave contiene **solo** il lavoro che l'audit dichiara non verificato o
che nessun ticket esistente copre. Non riapre i finding già chiusi in
[audit-2026-11-29](../audit-2026-11-29/00-INDEX.md) (`BR-AUDIT-28…34`) e non
duplica il backlog di [audit-2026-11-26](../audit-2026-11-26/00-INDEX.md) o
[code-hygiene-2026-11-24](../code-hygiene-2026-11-24/00-INDEX.md).

## Stato verificato all'apertura

| Verifica | Esito |
| --- | --- |
| Le chiusure `BR-AUDIT-28…34` esistono nel codice | ✅ verificate una per una (firma `chapter_card`, `DiskCacheStats`, `recv_timeout`, `SemanticResourceBudget`, `SceneIdentities`/`IdentitySnapshots`, `primitive_matrix.rs`) |
| `semantic-core/tests/primitive_matrix.rs` | ✅ 5 test passati |
| Le chiusure sono su `main` | ❌ nessuna: 47 file modificati + 5 non tracciati, `HEAD` è ancora `34e40f02` |
| CI su `main` | ❌ rossa: `chapter_card<'a>` genera `needless_lifetimes` a `HEAD` |
| Dead code Rust | ❌ mai misurato (4 `#[allow(dead_code)]` nel workspace) |
| Churn per file | ✅ misurato su 287 commit (tabella in BR-RES-02) |

## Ticket

| ID | Priorità | Stato | Titolo |
| --- | --- | --- | --- |
| [BR-RES-01](01-LAND-CUT-AND-CI.md) | P0 | PARTIAL | Landare il cut e riportare la CI verde sul SHA pubblico |
| [BR-RES-02](02-CHURN-HOTSPOT-RANKING.md) | P1 | CLOSED | Ranking hotspot misurato: churn × dimensione × complessità |
| [BR-RES-03](03-STRUCTURAL-BUDGET-GATE.md) | P1 | PARTIAL | Budget strutturale permanente (file, funzione, parametri, complessità cognitiva) |
| [BR-RES-04](04-DEAD-CODE-CENSUS.md) | P1 | CLOSED | Censimento dead code a livello di funzione e ratchet |
| [BR-RES-05](05-FEATURE-ENVY-OWNERSHIP.md) | P1 | PARTIAL | Feature envy: decisioni nel crate sbagliato |
| [BR-RES-06](06-PRIMITIVE-OBSESSION-CONTRACTS.md) | P1 | PARTIAL | Primitive obsession nei contratti: unità, valuta, periodo, ricetta |
| [BR-RES-07](07-RETRY-AND-FALSE-SUCCESS.md) | P1 | PARTIAL | Retry fragili e falsi successi nei percorsi degradati |
| [BR-RES-08](08-OBSERVABILITY-TRACING.md) | P2 | OPEN | Observabilità: tracing per stage e latenze mancanti |

**Conteggio:** 1 OPEN · 5 PARTIAL · 2 CLOSED · 0 BLOCKED.

## Mappa di non-duplicazione

| Area | Ticket esistente | Perché non basta |
| --- | --- | --- |
| Complessità | BR-HOT-01 (OPEN) | elenca otto funzioni già note, senza churn e senza gate |
| Duplicazione di primitive | BR-DRY-02 (OPEN) + BR-AUDIT-26 (CLOSED) | copre le primitive lessicali, non i tipi di dominio |
| Dead code | BR-HYG-01 (PARTIAL) | copre `tools/`, `imagecatalog` e artefatti, non le funzioni |
| Global state | BR-STATE-01 (CLOSED) | chiuso; nessun residuo aperto |
| Error handling | BR-ERR-01 (CLOSED) | corregge `Result` scartati, non la semantica dell'esito |
| Cache e worker | BR-AUDIT-30/31 (CLOSED) | coprono due componenti, non i percorsi degradati in generale |
| Parallelismo scene | BR-PERF-01 (OPEN) + BR-AUDIT-16 (PARTIAL) | restano i ticket di riferimento, non duplicati qui |
| Profilazione GLiNER | BR-AUDIT-20 (OPEN) | resta il ticket di riferimento |
| Censimento proiezioni | BR-AUDIT-22 (OPEN) | resta il ticket di riferimento |
| Planner legacy | BR-AUDIT-23 (OPEN) | resta il ticket di riferimento |
| Fallback audio/chart/font | BR-AUDIT-25 (OPEN) | resta il ticket di riferimento |
| Quality gate | TICKET-22 (DONE) | riguarda il gate di script, non le metriche strutturali |

## Ordine di esecuzione

1. **BR-RES-01** — senza un `main` verde ogni altra chiusura resta locale.
2. **BR-RES-02** — il ranking decide dove si applicano 03, 04 e 05.
3. **BR-RES-03** e **BR-RES-04** — i due ratchet che impediscono di ricostruire
   il debito dopo la pulizia.
4. **BR-RES-05** e **BR-RES-06** — le due violazioni di ownership e di contratto.
5. **BR-RES-07** e **BR-RES-08** — correttezza dei percorsi degradati e
   osservabilità, che rendono misurabili le fasi precedenti.

## Gate comuni

```sh
cd BrainRust
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
VISUALNER_MODEL_DIR=$PWD/.tmp/udpipe-models cargo test --workspace --locked
```

## Limiti di questa wave

- Le evidenze di dimensione, churn e presenza dei simboli sono state misurate su
  questo checkout (2026-11-29). Le misure prestazionali dell'audit originale
  (RSS a 50/200 scene, matrice risorse) non sono state rieseguite qui.
- `BR-RES-01` non è stato eseguito: il worktree era in scrittura da una sessione
  concorrente fino alle 11:58 e l'utente non ha ancora deciso se fermarla.
- Nessun ticket di questa wave è stato implementato: sono schede di lavoro, non
  chiusure.

## Verifica 2026-12-03 (audit BR-NEW-01…05)

Il cut è atterrato su `main` (`78be68d`) e i gate locali sono stati rieseguiti.
Dettaglio completo in [audit-2026-12-03](../audit-2026-12-03/00-INDEX.md).

| Verifica | Esito 2026-12-03 |
| --- | --- |
| `cargo fmt --all -- --check` | ✅ (6 file riformattati) |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | ✅ |
| `cargo test --workspace --locked` | ❌ 2 test `event_taxonomy_44` (BR-NEW-10/11, pre-esistenti); `entities_identity` corretto (BR-NEW-06) |
| `cargo build --release -p semantic-engine --locked` | ✅ |
| `python3 tools/structural_budget.py --check` | ✅ con baseline riconciliata (30 scostamenti pre-esistenti ri-congelati) |
| `python3 tools/dead_code_census.py --check` | ✅ (3 allow documentati) |
| `python3 tools/churn_hotspots.py` su `78be68d` | ✅ `HOTSPOTS.md` rigenerato |
| Cinque run CI verdi sul nuovo SHA | ❌ non eseguibile senza push |

Follow-up con ticket dedicato in
[audit-2026-12-03](../audit-2026-12-03/00-INDEX.md): BR-NEW-07 resta aperto
(conferma CI); BR-NEW-08 ha il gate strutturale verde dal 2026-12-07 (le 142
eccezioni restano, nessuna regressione); BR-NEW-09 è chiuso con le misure del
2026-12-07; BR-NEW-10 e BR-NEW-11 sono chiusi.

**Chiusure:** BR-RES-02 e BR-RES-04 hanno l'evidenza del gate e del file
rigenerato. BR-RES-01 resta PARTIAL per la conferma pubblica; BR-RES-03
resta PARTIAL perché la riconciliazione registra il debito invece di ridurlo;
BR-RES-05/06/07 restano PARTIAL per il censimento completo, che questa sessione
non ha svolto.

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

BR-RES-01 resta PARTIAL: su questo SHA non sono stati rieseguiti
`cargo build --release -p semantic-engine --locked`, cinque run CI verdi
pubbliche (`gh` non autenticato qui) e parità golden `refactored` col binario
release. Gli altri residui restano invariati.
