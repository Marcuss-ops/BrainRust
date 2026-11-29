# BR-AUDIT-17 / BR-57 — Budget globale CPU e RAM

- **Priorità:** P1
- **Stato:** CLOSED (autorità unica, health e matrice di misura eseguita)
- **Owner:** `ndjson-stdio`, `semantic-engine`, `visualner`
- **Origine:** audit 2026-11-26 §5, ticket proposto BR-57.

## Problema

La concorrenza è distribuita su tre livelli che oggi non si conoscono:

| Livello | Default attuale | Dove |
| --- | --- | --- |
| Worker NDJSON | `available_parallelism` clampato `1..=8`, tetto esplicito 32 | `ndjson-stdio/src/lib.rs` |
| Scene Rayon | pool globale Rayon (nessun `ThreadPoolBuilder` in produzione) | `semantic-engine/src/lib.rs` |
| ONNX Runtime | thread intra/inter-op non configurati | `visualner/src/extractor/ner.rs` |
| GLiNER | un solo thread proprietario del modello | `visualner/src/extractor/ner.rs` |

Il prodotto `worker NDJSON × scene Rayon × thread ONNX` non è limitato da
nessuna parte. Con più richieste `analyze_script` nello stesso processo, ogni
worker può saturare tutti i core e la RAM dei draft, mentre il modello GLiNER
resta serializzato: si consuma più memoria senza aumentare il throughput.
`VISUALNER_WORKERS` e `RAYON_NUM_THREADS` esistono come variabili separate, ma
non esiste un'autorità che le renda coerenti.

## Cosa serve per risolverlo

1. **Definire una struttura unica** `SemanticResourceBudget` (CPU disponibili,
   worker NDJSON, thread per scena, thread ONNX, finestra scene) letta una
   volta all'avvio del worker.
2. **Inizializzare il pool Rayon globale una sola volta** con
   `rayon::ThreadPoolBuilder::new().num_threads(...)` in `Worker::from_env`;
   nessuna richiesta deve creare o ridimensionare pool.
3. **Derivare il pool NDJSON dal budget** invece di leggere solo
   `VISUALNER_WORKERS`: `workers = clamp(budget, 1, MAX_WORKERS)`.
4. **Configurare ONNX Runtime** con un numero esplicito di thread intra-op e
   inter-op (session builder), così il modello non usa tutti i core mentre
   Rayon sta già lavorando.
5. **Documentare la formula** `worker × scene_threads × ort_threads` e
   scegliere un default che non superi i core fisici.
6. **Esporre i valori effettivi in `health`** (`rayon_threads`,
   `ndjson_workers`, `ort_threads`, `scene_window`) per diagnosi e supporto.
7. **Misurare** una matrice `workers × scene_threads` su un corpus fisso:
   wall time, CPU, RSS, throughput. Il default si sceglie dalla misura, non a
   intuito.
8. **Allineare `pipelinegen-muscles`** allo stesso principio: il budget media
   (job × stem × thread FFmpeg) non deve essere moltiplicato per il budget
   semantico dello stesso host (vedi BR-AUDIT-14).

## Aggiornamento 2026-11-29

Implementato e verificato in questo checkout:

- `SemanticResourceBudget` (`semantic-engine/src/protocol/budget.rs`) risolve
  una volta worker NDJSON, thread Rayon e thread ONNX;
- `Worker::from_env` installa il pool Rayon globale e il limite intra-op ONNX
  prima di servire richieste; `health.resources` riporta i valori effettivi;
- `SEMANTIC_ENGINE_WORKERS` è clampato ai CPU disponibili;
- `visualner` possiede il limite ORT (`BRAINRUST_ORT_THREADS`, default 4,
  tetto 16) e lo applica al session builder.

### Matrice `workers × scene_threads` (2026-11-29)

Binario release, corpus deterministico di 12 scene × 4 richieste distinte,
`VISUALNER_MODEL_DIR` locale, nessuna disk cache. Comando riproducibile:

```sh
python3 semantic-engine/tools/resource_budget_matrix.py \
  --worker target/release/semantic-engine --model-dir .tmp/udpipe-models
```

| workers | scene_threads | wall_s | cpu_pct | max_rss_kb |
| --- | --- | --- | --- | --- |
| 1 | 1 | 12.78 | 99 | 256312 |
| 1 | 2 | 7.96 | 151 | 257852 |
| 1 | 4 | 5.73 | 214 | 260836 |
| 1 | 8 | 4.82 | 264 | 263696 |
| 2 | 1 | 11.79 | 102 | 262864 |
| 2 | 2 | 7.46 | 160 | 267248 |
| 2 | 4 | 5.24 | 225 | 267764 |
| 2 | 8 | 4.29 | 281 | 271212 |
| 4 | 1 | 11.81 | 102 | 269600 |
| 4 | 2 | 7.30 | 164 | 271596 |
| 4 | 4 | 5.16 | 230 | 274000 |
| 4 | 8 | 4.12 | 287 | 277868 |
| 8 | 1 | 11.71 | 103 | 266848 |
| 8 | 2 | 7.19 | 165 | 270684 |
| 8 | 4 | 5.16 | 233 | 273812 |
| 8 | 8 | 4.10 | 289 | 278212 |
| default | default | 3.51 | 448 | 287344 |

**Default scelto: invariato** (`workers = min(8, cpus)`, `scene_threads = cpus`,
`ort_threads = 4`). È il più veloce (3,51 s) e il CPU effettivo resta a
~4,5 core su 24 (448% del 2400% disponibile): il pool Rayon è il tetto reale,
non il prodotto nominale. Il costo è +31 MB di RSS (+12%) rispetto alla
configurazione più conservativa (1×1); nessuna configurazione supera i 512 MB.

**Limite dichiarato:** il corpus è dominato dall'avvio del modello (≈3 s) e da
~1 s di analisi per richiesta, quindi la matrice misura il comportamento a
batch corto. Un batch lungo può spostare il punto ottimale: la misura va
ripetuta con un corpus più grande prima di cambiare i default, non dedotta da
questo grafico.

## Criteri di accettazione

- [ ] Un solo punto di inizializzazione del pool Rayon, usato da tutte le
      richieste.
- [ ] Il numero di worker NDJSON non può superare il budget CPU configurato.
- [ ] ONNX Runtime riceve un limite esplicito di thread.
- [ ] `health` riporta i valori effettivi, non quelli richiesti.
- [ ] La matrice di misura è allegata con wall/CPU/RSS e il default scelto.
- [ ] Con due richieste concorrenti il processo non supera il budget RAM
      dichiarato.

## Verifica

```sh
cd BrainRust
cargo test -p ndjson-stdio
cargo test -p semantic-engine protocol
cargo clippy -p semantic-engine -p visualner --all-targets -- -D warnings
# misura: due analyze_script concorrenti, campionamento RSS/CPU
```

## Dipendenze / rischi

- Il tuning dei thread ONNX dipende dalla build di `onnxruntime`; va verificato
  che il session builder esponga le opzioni nella versione usata.
- Il budget non sostituisce la finestra bounded dei draft (BR-AUDIT-19): sono
  due limiti complementari, CPU/thread e memoria per documento.
