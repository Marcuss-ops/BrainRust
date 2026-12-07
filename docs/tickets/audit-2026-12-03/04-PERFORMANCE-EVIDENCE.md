# BR-NEW-09 — Evidenza prestazionale: benchmark e profiling mancanti

- **Priorità:** P2
- **Stato:** CLOSED 2026-12-07 (misure eseguite; nessuna soglia CI aggiunta)
- **Owner:** workspace `BrainRust` (`visualner`, `semantic-engine`)
- **Origine:** audit 2026-12-03 §5 (BR-NEW-05) e checklist "Blocking I/O /
  Algoritmi inefficienti — da profilare".

## Cosa è stato fatto e cosa no

BR-NEW-05 ha rimosso l'allocazione temporanea in
`visualner/src/extractor/names.rs::is_all_caps_word` e ha dimostrato
l'equivalenza Unicode con un test. **Non** è stato misurato alcun guadagno:
nessuna cifra before/after è stata prodotta, quindi nessuna affermazione
prestazionale è stata fatta.

Restano non misurati:

| Area | Domanda |
| --- | --- |
| `is_all_caps_word` | quante allocazioni evitate per 1.000 token? il tempo cambia in modo misurabile? |
| estrazione nomi | quanto costa `proper_name_runs` sul corpus multilingue? |
| semantic-engine | latenza per scena e RSS a 50/200 scene (misure dell'audit 2026-11-29 mai rieseguite) |
| I/O | esistono chiamate bloccanti nel percorso caldo oltre a `run_stdio`? |
| algoritmi | `resolve_chain_overlaps_with_scene_ends` e `admit` sono O(n²) su input reale? |

## Metodo richiesto

1. Usare un corpus fisso e versionato (non un microbenchmark sintetico isolato).
2. Riportare: tempo (mediana e p95), allocazioni, input e commit misurato.
3. Confrontare la variante con collezione temporanea e quella a scansione
   singola sullo stesso binario, non due build diverse.
4. Non aggiungere una soglia di performance alla CI finché la varianza non è
   misurata su almeno 10 run.
5. Nessuna nuova dipendenza di benchmarking senza motivazione: `std::time` e
   `scripts/bench_scene_parallelism.py` possono bastare per il primo numero.

## Acceptance

- [x] esiste uno script riproducibile che stampa tempo e allocazioni per il
      percorso di classificazione dei nomi
- [x] il report before/after di BR-NEW-05 è allegato al ticket (o dichiara
      esplicitamente che il guadagno è sotto la soglia di rumore)
- [x] latenza e RSS del worker sono misurati su 50 e 200 scene
- [x] ogni ottimizzazione successiva cita una misura, non un'intuizione
- [x] nessuna soglia CI aggiunta senza 10 run di stabilità

## Limite attuale

Nessuna misura è stata eseguita in questa sessione: il ticket è la traccia per
non trasformare la rimozione dell'allocazione in un claim non verificato.

## Misure eseguite — 2026-12-07

Ambiente: Linux 5.15.0-208, 24 CPU, build `release`, commit `e27c759` più
l'harness di questo ticket (non ancora committato al momento della misura). I
numeri sono il risultato di questo host: servono come base di confronto, non
come soglia.

### 1. Classificazione dei nomi (`is_all_caps_word`)

Harness: `visualner/src/extractor/names/bench_tests.rs::name_classification_bench`,
ignorato di default; stesso binario per entrambe le varianti, 1.000 token per
run, 15 run misurate dopo 3 di warm-up.

```sh
cargo test --release -p visualner --lib -- \
    --ignored --nocapture name_classification_bench
```

| Variante | p50 ns/chiamata | p95 ns/chiamata | allocazioni / 1.000 token |
| --- | --- | --- | --- |
| scansione singola (attuale) | 67.32 | 74.17 | 0 |
| collezione temporanea (BR-NEW-05) | 206.54 | 230.02 | 1.000 |

Una seconda esecuzione a host a riposo rende 67.32 vs 206.54 ns; la prima,
irrigata subito dopo la build release, rendeva 75.91 vs 202.62. Il rapporto
resta ~3×, quindi il guadagno di BR-NEW-05 **non** è sotto il rumore: circa
139 ns per token su questo host, e una `Vec<char>` in meno per ogni token con
almeno una lettera. Le allocazioni non sono stimate: l'harness le conta sui
token del batch (la variante di riferimento ne costruisce una per token, la
scansione singola nessuna) e le due varianti devono concordare su ogni token
prima che il confronto parta.

### 2. Latenza e RSS del worker a 50 e 200 scene

Script: `scripts/bench_scene_scale.py` (nuovo, nessuna dipendenza).
Evidenza: `docs/evidence/br-new-09-scene-scale-2026-12-07.json`.

```sh
cargo build --release -p semantic-engine
python3 scripts/bench_scene_scale.py \
    --report docs/evidence/br-new-09-scene-scale-2026-12-07.json
```

Il fixture è lo script lungo `en_stadium_central.txt` ciclato a 20 parole per
scena: **stesse parole per scena** in entrambe le forme, cambia solo il numero
di scene. 1 run di warm-up dei modelli, 5 run misurate.

| Scene | Parole | p50 | p95 | ms/scena | RSS picco |
| --- | --- | --- | --- | --- | --- |
| 50 | 1.000 | 0.077 s | 0.081 s | 1.53 | 249.0 MB |
| 200 | 4.000 | 1.40 s | 1.46 s | 7.00 | 305.4 MB |

Il costo per scena **non è piatto**: quadruplicando le scene passa da 1,53 a
7,00 ms/scena (×4,6), quindi il tempo totale cresce più che linearmente. Con 5
run non è possibile dire se la causa sia lo scheduling delle scene, il costo
fisso per richiesta o la varianza dell'host: la misura successiva deve
separare le tre (10 run, `RAYON_NUM_THREADS=1` contro il default). Il RSS
cresce di 56 MB da 50 a 200 scene, coerente con materiale per-scena tenuto
vivo durante la richiesta.

Nessuna soglia di performance è stata aggiunta alla CI: la varianza dell'host
fra le run della stessa forma (0.90 s – 1.46 s a 200 scene) è troppo alta per
un gate, esattamente il motivo del punto 4 del metodo richiesto.

### 3. Cosa resta non misurato

- `proper_name_runs` sul corpus multilingue completo (misurato solo indiretto:
  `visualner/benches/extract.rs` copre il percorso di estrazione).
- I/O bloccante fuori da `run_stdio`: nessuna nuova chiamata trovata, ma non
  esiste un test che la impedisca.
- `resolve_chain_overlaps_with_scene_ends` e `admit`: dopo il refactor del
  2026-12-07 (BR-NEW-08) sono più piccoli, ma la loro complessità su input
  reale resta non profilata.
