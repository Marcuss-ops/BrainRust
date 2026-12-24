# BR-RES-08 — Observabilità: tracing per stage e latenze mancanti

- **Priorità:** P2
- **Stato:** CLOSED (2026-12-24) — chiuso da BR-RES-13
- **Owner:** `semantic-engine`, `visualner`, `ndjson-stdio`
- **Origine:** audit 2026-11-29 §5 ("Observability — presente ma incompleta") e §3 "Osservabilità nativa".

## Problema

Il cut del 2026-11-29 ha migliorato la diagnostica di stato: `health.resources`,
`health.ner` (capacità coda, richieste in coda, timeout), `health.disk_cache`
(entries, bytes, read/write errors, invalid entries, microsecondi). La
remediation del 2026-12-03 aggiunge `health.scene_cache` con `writes`,
`read_errors`, `write_errors`, `invalid_entries` e `prunes`: anche la cache
scene non è più indistinguibile da una cache disabilitata. È un buon punto di
partenza, ma è ancora **stato**, non **traccia**.

Manca:

- l'identità della richiesta nei log (oggi si può correlare solo per timestamp);
- la latenza per stage: analisi semantica, NER, consolidamento, serializzazione
  manifest, lettura/scrittura cache;
- la distinzione tra tempo di coda e tempo di esecuzione per il worker NER, che
  oggi espone solo la profondità della coda;
- un modo per correlare una richiesta BrainRust con il job PipelineGen che l'ha
  originata.

Senza questi dati ogni ottimizzazione resta un'intuizione, e la matrice risorse
di `BR-AUDIT-17` non può essere riprodotta su un caso reale.

## Cosa serve per risolverlo

1. Decidere lo strumento con una misura, non per preferenza: `tracing` con
   subscriber vs log strutturati già presenti. Se si adotta `tracing`, misurare
   l'overhead sul percorso caldo prima di dichiararlo accettabile.
2. Propagare un `request_id` dal trasporto NDJSON fino ai log e a `health`.
3. Emettere una metrica per stage con unità esplicite (microsecondi), non un
   totale aggregato.
4. Separare coda ed esecuzione nel worker NER: due tempi, non uno.
5. Esporre i contatori in `health` e documentare nel README quali sono stabili
   e quali diagnostici.

## Acceptance

- [ ] ogni richiesta ha un `request_id` presente in ogni riga di log che la riguarda
- [ ] esistono latenze per stage, con unità dichiarata
- [ ] `health.ner` distingue tempo in coda e tempo di esecuzione
- [ ] l'overhead è misurato prima/dopo su un corpus fisso
- [ ] nessun dato sensibile (testo, path utente) finisce nei log per default

## Esito 2026-12-24

Tutti i 5 punti sono implementati in BR-RES-13: `request_id` end-to-end con
`elapsed_micros` additivo, log strutturato su stderr con `BRAINRUST_TRACE=1`,
latenze per stage per `analyze_script`, `health.ner` separa coda ed esecuzione
(`last_queue_wait_micros`, `last_run_micros` + totali/campioni). Overhead
misurato su 200 richieste `health` alternate: mediana 484us senza
`request_id`, 503us con `request_id` (+19us in debug, ~4%); la misura release
resta un'indicazione con i modelli caricati. Vedi
[BR-RES-13](../residuals-2026-12-24/05-OBSERVABILITY-EXECUTION.md).

## Verifica

```sh
cd BrainRust
cargo test -p semantic-engine --locked health
cargo test --workspace --locked
```

## Non duplica

`BR-AUDIT-30/31` espongono stato e contatori di due componenti; nessun ticket
copre la correlazione delle richieste né le latenze per stage.
