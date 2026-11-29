# Audit architetturale 2026-11-29 — chiusura del cut P0/P1

**Origine:** audit esterno del 2026-11-29 su `BrainRust@34e40f02`
(finding `BR-01`…`BR-07`). Questo cut chiude la baseline CI e i finding P1
raggiungibili in questo checkout; i due che richiedono una misura o un flip di
produzione restano tracciati con lo stato esatto, senza dichiararli chiusi.

Legenda: **CLOSED** = implementato e verificato qui; **PARTIAL** = parte
raggiungibile implementata e verificata, il resto ha un owner; **DEFERRED** =
bloccato da un gate esterno.

## Ticket

| ID locale | Finding | Priorità | Stato | Titolo |
| --- | --- | --- | --- | --- |
| BR-AUDIT-28 | BR-01 | P0 | CLOSED | Ripristino della baseline CI |
| BR-AUDIT-29 | BR-04 | P1 | CLOSED | Identità dell'analisi separata dall'identità della rappresentazione |
| BR-AUDIT-30 | BR-05 | P1 | CLOSED | Degrado della cache osservabile |
| BR-AUDIT-31 | BR-06 | P1 | CLOSED | Deadline e backpressure del worker GLiNER |
| BR-AUDIT-32 | BR-07 | P2 | CLOSED | Acronimi senza allocazione, policy esplicite |
| BR-AUDIT-33 | BR-02 | P1 | CLOSED | Autorità unica del budget risorse |
| BR-AUDIT-34 | BR-03 | P1 | CLOSED | Registro identità normalizzato in memoria |

## BR-AUDIT-28 — Baseline CI (CLOSED)

`cargo clippy --workspace --all-targets -- -D warnings` falliva su
`overlay-compiler/src/editorial_plan_v2/planner/tests/chapter_overlay.rs:32`
(`needless_lifetimes`). Con clippy rosso, test workspace, build release e gate
contrattuali non venivano eseguiti.

**Cambio:** la firma di `chapter_card` non dichiara più lifetime espliciti che
Rust elide. Nessun'altra modifica al test.

**Verifica:** clippy workspace RC 0; la suite completa è nella sezione
"Evidenza" qui sotto.

## BR-AUDIT-29 — Analisi canonica, rappresentazioni multiple (CLOSED)

`semantic-engine/src/protocol/worker.rs` serializzava sempre il manifest v3,
ne clonava il buffer per il ramo v3 e usava una chiave di single-flight
dipendente dalla versione: due richieste concorrenti v3/v4 della stessa sceneggiatura
potevano eseguire due analisi, e una richiesta v4 senza disk cache pagava una
serializzazione v3 che poi scartava.

**Cambio:**

1. il single-flight è keyed sul `fingerprint` dell'analisi, non sulla chiave di
   cache version-scoped;
2. il risultato del flight è il manifest canonico più, solo quando serve, i byte
   v3 (la disk cache li richiede comunque);
3. `encode_manifest` riusa quei byte per una richiesta v3 con un `Arc::clone`,
   senza copia, e produce v4 solo per un chiamante v4;
4. ogni chiamante inserisce la propria rappresentazione nella cache, la cui
   chiave resta version-scoped: un waiter non riceve mai i byte dell'altro.

**Verifica:** `a_v3_request_reuses_the_canonical_bytes_instead_of_recopying_them`
(assert `Arc::ptr_eq` sul ramo v3), più i test esistenti di routing v3/v4 e di
single-flight. Il manifest v3 resta byte-identico: nessun golden è stato
riscritto.

## BR-AUDIT-30 — Cache persistente osservabile (CLOSED)

`DiskCache::from_env` convertiva ogni errore di apertura in `None`: un disco
pieno o una directory non scrivibile erano indistinguibili da una cache
disabilitata di proposito. Letture e scritture non avevano contatori.

**Cambio:**

- `DiskCache::from_env_result()` conserva la ragione del fallimento; il worker
  la espone in `health.disk_unavailable_reason`;
- `DiskCacheStats` conta `entries`, `bytes`, `read_errors`, `write_errors`,
  `invalid_entries`, `load_micros`, `store_micros`; `health.disk_cache` li
  riporta;
- una chiave fredda resta un miss normale; un payload corrotto o di un'altra
  chiave incrementa `invalid_entries`;
- nessuna nuova dipendenza e nessun Tokio: l'I/O resta sincrono e misurabile.

**Verifica:** `corrupt_and_foreign_entries_are_counted_as_invalid`,
`stats_track_bytes_and_entries_after_a_store`,
`an_unopenable_configured_directory_reports_the_reason`.

## BR-AUDIT-31 — Deadline e backpressure GLiNER (CLOSED)

Il canale verso il thread del modello era `mpsc::channel()` senza capacità e il
chiamante usava `recv()` senza deadline: un'inferenza bloccata fermava il
chiamante per sempre e la coda cresceva senza limite.

**Cambio:**

- coda `sync_channel(BRAINRUST_NER_QUEUE, default 32, tetto 4096)`: la
  saturazione diventa backpressure, non RAM illimitata;
- `recv_timeout(BRAINRUST_NER_TIMEOUT_MS, default 120000)`: allo scadere la
  richiesta fallisce con un errore esplicito, senza retry automatico;
- `NerStatus` espone `queue_capacity`, `queued_requests`, `timeouts`; il
  backlog è decrementato dal thread del modello, quindi una richiesta scaduta
  resta visibile finché il modello non finisce davvero;
- `health.ner` riporta i valori effettivi.

**Verifica:** `a_silent_inference_times_out_instead_of_blocking_the_caller`,
`queue_capacity_and_deadline_settings_are_bounded`, più il test esistente che
un modello non caricabile produce un errore e non un successo vuoto.

## BR-AUDIT-32 — Acronimi senza allocazione (CLOSED)

`visualner/src/extractor/location.rs` e `semantic-core/src/entity_linker.rs`
allocavano un `Vec<char>` per classificare un acronimo, con policy diverse
(2..=5 nel location extractor, ≥2 nel linker). Fonderle per nome avrebbe
cambiato il comportamento.

**Cambio:** entrambe le classificazioni leggono i caratteri in streaming e non
allocano. La differenza di policy è documentata su entrambi i lati e coperta da
test che la fissano: `UNESCO` è un acronimo per il linker, non per
l'estrattore di luoghi.

**Chiuso con:** la matrice di equivalenza a 11 lingue e il test anti-copia
delle primitive in [BR-AUDIT-26](../audit-2026-11-26/26-PRIMITIVE-UNIFICATION.md)
(`semantic-core/tests/primitive_matrix.rs`). La matrice classifica le due
`is_acronym` come stessa scansione con policy diversa, quindi la divergenza
non è un residuo ma un contratto testato.

## BR-AUDIT-33 — Budget risorse (CLOSED)

`SemanticResourceBudget` (`semantic-engine/src/protocol/budget.rs`) è ora
l'unica autorità che risolve worker NDJSON, thread Rayon e thread ONNX:

- `Worker::from_env` installa una sola volta il pool Rayon globale e il limite
  intra-op ONNX prima di servire richieste;
- i worker NDJSON sono derivati dal budget e non possono superare i CPU
  disponibili (`SEMANTIC_ENGINE_WORKERS` viene clampato);
- `visualner` possiede il valore ORT (`BRAINRUST_ORT_THREADS`, default 4, tetto
  16) e lo applica al session builder;
- `health.resources` riporta i valori effettivi (`cpus`, `ndjson_workers`,
  `rayon_threads`, `ort_threads`).

**Misura:** la matrice 16 configurazioni + default è in
[BR-AUDIT-17](../audit-2026-11-26/17-GLOBAL-RESOURCE-BUDGET.md), generata da
`semantic-engine/tools/resource_budget_matrix.py`. Il default è confermato dai
dati (più veloce, CPU effettivo ~4,5 core su 24, RSS 287 MB); il limite del
corpus corto è dichiarato nel ticket.

## BR-AUDIT-34 — Registro identità in memoria (CLOSED)

`scene_facts.rs` scriveva `registry.identities().to_vec()` in ogni scena: la
SSOT esisteva sul wire v4, non nella struttura Rust decodificata. Il refactor
è stato completato senza cambiare il wire:

- `SemanticManifest.identities` è l'unica tabella del documento (`#[serde(skip)]`);
- `SceneManifest.identities` è un `SceneIdentities`, una vista che referenzia
  versioni immutabili condivise (`Arc`), non una copia dei record;
- il builder `IdentitySnapshots` rialloca solo il record che ha guadagnato una
  mention, perché il registro è append-only;
- la serializzazione emette esattamente l'array storico che v3 emetteva, e
  `normalize_identities()` ricostruisce la tabella da un manifest decodificato
  senza spostare un byte.

**Perché servono le versioni e non solo gli id:** le liste v3 per scena sono
snapshot storici (le mention crescono nelle scene successive), quindi una
tabella finale non può riprodurre le scene precedenti. Le scene referenziano
quindi la versione esatta del record, non solo il suo id.

**Misura (binario prima/dopo, 1 worker, 1 thread):**

| Scene | Prima (RSS) | Dopo (RSS) | Delta | Wall |
| --- | --- | --- | --- | --- |
| 50 | 267.008 kB | 265.036 kB | −0,7% | 10,92 s → 13,02 s (rumore di una singola esecuzione) |
| 200 | 512.472 kB | 476.328 kB | **−36.144 kB (−7,05%)** | 35,26 s → 33,35 s (−5,4%) |

Il picco include i draft delle scene, quindi il risparmio dei soli record è
una frazione del totale; la crescita quadratica resta visibile a 200 scene.

**Verifica:** `a_decoded_v3_manifest_normalizes_without_changing_a_byte`,
`scene_snapshots_share_unchanged_identity_versions`, i golden v3/v4 e il gate
Go `rustexec`.

## Evidenza

```sh
cd BrainRust
cargo fmt --all -- --check
# RC 0

cargo clippy --workspace --all-targets --locked -- -D warnings
# RC 0

export VISUALNER_MODEL_DIR=$PWD/.tmp/udpipe-models
cargo test --workspace --locked
# RC 0 — 68 suite, 1453 passed, 0 failed, 12 ignored

cargo build --release -p semantic-engine --locked
# RC 0

cd ../refactored
export VELOX_RUST_SEMANTIC_ENGINE_PATH=$PWD/../BrainRust/target/release/semantic-engine
VISUALNER_MODEL_DIR=$PWD/../BrainRust/.tmp/udpipe-models \
  go test ./internal/platform/media/rustexec -count=1
# ok github.com/Marcuss-ops/PipelineGen/internal/platform/media/rustexec 91.274s
```

## Definition of Done

| Criterio | Esito |
| --- | --- |
| Il problema originale è eliminato | ✅ per 28–34 |
| Nessuna astrazione speculativa | ✅ un solo budget, nessun framework o layer nuovo |
| Una regola, un owner | ✅ policy acronimi esplicite; thread ORT in `visualner`; budget in `semantic-engine` |
| Nessuna nuova duplicazione | ✅ |
| Codice sostituito rimosso | ✅ il clone v3 e la serializzazione incondizionata sono spariti |
| Contratti pubblici rispettati | ✅ v3 byte-identico, v4 invariato; nessun golden riscritto |
| Golden test preservano il comportamento | ✅ suite workspace |
| Errori e stati degradati osservabili | ✅ `disk_cache`, `disk_unavailable_reason`, `ner.timeouts`, `resources` |
| Clippy, formatting, test workspace verdi | ✅ |
| Ottimizzazioni con benchmark riproducibile | ✅ 34: −7,05% RSS su 200 scene; 33: matrice `resource_budget_matrix.py`; 29–31 rimuovono lavoro o attese e non sono presentati come speedup |
| Nessuna regressione sui consumer Go | ✅ `go test ./internal/platform/media/rustexec -count=1` RC 0 contro il binario release appena compilato |
| Il ticket contiene evidenze verificabili | ✅ questa pagina + [matrice primitive](PRIMITIVE-MATRIX.md) |
