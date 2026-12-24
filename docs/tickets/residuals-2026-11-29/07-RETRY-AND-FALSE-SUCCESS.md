# BR-RES-07 — Retry fragili e falsi successi nei percorsi degradati

- **Priorità:** P1
- **Stato:** PARTIAL (2026-12-24) — percorsi NER/render end-to-end restano
- **Owner:** `semantic-engine`, `visualner`, `pipelinegen-muscles`, `ndjson-stdio`
- **Origine:** audit 2026-11-29 §5 ("Fragile Retry — da verificare", "False Success — da verificare nei percorsi degradati").

## Aggiornamento 2026-12-24

Nuovo falso successo chiuso: `pipelinegen-muscles/src/transform_operations.rs`
allega la `TransformReceipt` copyright con `sha256_file(...).unwrap_or_default()`
e `probe_file(...).unwrap_or(false)`. Un hash o una probe falliti diventavano
una ricevuta "applicata" con digest vuoto e `audio_present=false`, cioè un
successo su un sotto-passo saltato. Ora `attach_transform_receipt` risponde con
`ok=false` ed errore esplicito senza allegare la ricevuta
(`transform_operations::receipt_tests`, 2 test). La riga è nella tabella
[`degraded-paths.md`](../../contracts/degraded-paths.md).

Inventario residuo: la tabella `degraded-paths.md` già copre cache, NER,
probe/render, NDJSON, scene cache e ora la ricevuta copyright. Restano
dichiarati non verificati end-to-end i percorsi NER/render con i modelli
installati.

## Verifica 2026-12-03

BR-NEW-02 ha chiuso il falso successo numerico in
`pipelinegen-muscles/src/probe.rs`: durata e frame rate rifiutano `NaN`,
infiniti, zero e valori non positivi (test dedicati). BR-NEW-04 ha allineato il
recupero del mutex al contratto `degraded-paths.md` e la cache ripara gli
invarianti dopo un panic. La remediation del 2026-12-03 ha chiuso il buco di
osservabilità della `SceneCache`: `read_errors`, `write_errors`,
`invalid_entries` e `prunes` sono contatori espliciti, esposti in
`health.scene_cache`, e la prune periodica ha un guard single-flight per il
percorso `par_iter`; i test coprono entry corrotta, linguaggio mismatch,
directory illeggibile e scrittura fallita. Restano non verificati end-to-end i
percorsi degradati NER/render: per questo il ticket resta PARTIAL.

## Problema

Due chiusure recenti hanno corretto casi singoli, non la classe:

- `BR-AUDIT-03` ha reso esplicito il fallimento di GLiNER;
- `BR-AUDIT-30` ha reso osservabile l'apertura della cache, che prima
  diventava `None` indistinguibile da una cache disabilitata;
- `BR-AUDIT-31` ha aggiunto deadline e backpressure al worker NER.

Resta non verificato il resto: ogni percorso che può fallire deve dichiarare un
esito esplicito, non convertirsi in un risultato vuoto o in un successo. I
candidati da esaminare sono i punti in cui il codice:

1. ripete un'operazione con un budget di tentativi non dichiarato (retry in
   `pipelinegen-muscles`, nel trasporto NDJSON, nelle chiamate di publish);
2. converte un errore in un default con `.ok()`, `unwrap_or_default()`,
   `unwrap_or(...)`, `if let Ok(..)` senza ramo `else`;
3. restituisce successo quando un sotto-passo è stato saltato (skip che non
   incrementa un contatore, upload "riuscito" senza artefatto);
4. attende un risultato parziale senza distinguere "completato" da "in attesa".

Senza un inventario non si può dire se il sistema possa dichiarare successo
senza aver completato il lavoro.

## Cosa serve per risolverlo

1. Estrarre l'elenco dei siti con un comando ripetibile, non a mano:
   `grep -rnE '\.ok\(\)|unwrap_or_default|unwrap_or\(' --include=*.rs <crate>/src`
   più la ricerca dei loop di retry (`for attempt`, `retry`, `backoff`).
2. Classificare ogni sito in:
   **fallback legittimo** (con motivazione e contatore), **errore da
   propagare**, **falso successo da correggere**.
3. Per ogni percorso degradato scrivere la tabella:
   percorso → modalità di fallimento → esito dichiarato → contatore osservabile → test.
4. Vietare il retry automatico dove la causa è deterministica (contratto
   violato, input invalido): il retry amplifica la saturazione.
5. Non introdurre una libreria di retry: prima si misura quanti retry esistono
   e perché.

## Acceptance

- [ ] esiste la tabella dei percorsi degradati con esito e contatore
- [ ] nessun percorso di produzione dichiara successo con un sotto-passo saltato senza contatore
- [ ] ogni fallback legittimo ha un test che lo distingue da un errore
- [ ] i retry deterministici sono rimossi o motivati
- [ ] nessuna nuova dipendenza

## Aggiornamento 2026-12-24

Nuovo falso successo chiuso: `pipelinegen-muscles/src/transform_operations.rs`
allega la `TransformReceipt` copyright con `sha256_file(...).unwrap_or_default()`
e `probe_file(...).unwrap_or(false)`. Un hash o una probe falliti diventavano
una ricevuta "applicata" con digest vuoto e `audio_present=false`, cioè un
successo su un sotto-passo saltato. Ora `attach_transform_receipt` risponde con
`ok=false` ed errore esplicito senza allegare la ricevuta
(`transform_operations::receipt_tests`, 2 test). La riga è nella tabella
[`degraded-paths.md`](../../contracts/degraded-paths.md).

Inventario residuo: la tabella `degraded-paths.md` già copre cache, NER,
probe/render, NDJSON, scene cache e ora la ricevuta copyright. Restano
dichiarati non verificati end-to-end i percorsi NER/render con i modelli
installati.

## Verifica

```sh
cd BrainRust
grep -rnE '\.ok\(\)|unwrap_or_default\(|unwrap_or\(' --include=*.rs semantic-engine/src visualner/src pipelinegen-muscles/src ndjson-stdio/src | wc -l
cargo test --workspace --locked
```

## Non duplica

`BR-ERR-01` (CLOSED) ha corretto `Result` scartati e `unwrap` di produzione ma
non ha verificato la semantica dell'esito. `BR-AUDIT-30/31` coprono solo cache e
worker NER.
