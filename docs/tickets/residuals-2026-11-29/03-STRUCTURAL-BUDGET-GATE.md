# BR-RES-03 — Budget strutturale permanente (file, funzione, parametri, complessità cognitiva)

- **Priorità:** P1
- **Stato:** PARTIAL (2026-12-03)
- **Owner:** workspace `BrainRust`, gate CI
- **Origine:** audit 2026-11-29 §8 "Quality gate permanente" e §2 "dimensione dei file".

## Verifica 2026-12-03

Il gate è in CI e passa, ma la baseline era ferma al 2026-11-29 e non era mai
stata verificata dopo i commit del 1-2 dicembre (la CI falliva prima, su
`fmt`). Su `78be68d` il check rilevava 30 scostamenti pre-esistenti. La baseline
è stata **riconciliata** al valore misurato, mantenendo owner e motivazione e
aggiungendo `reconciled_at`/`reconciled_reason`; le soglie non sono cambiate e
il ratchet riparte da questo snapshot. Non è una riduzione di complessità: è la
registrazione del debito reale. Solo la funzione `assign_entity_media` è
cresciuta per questa wave (+3 cognitive, BR-NEW-03).

## Problema

Oggi nessun gate impedisce a un file o a una funzione di crescere. Il risultato
è misurabile: dodici file di produzione sotto `src/` superano le 780 righe, con
un massimo di 1144 (`semantic-core/src/phrase_impact.rs`), e la lista è in
[BR-RES-02](02-CHURN-HOTSPOT-RANKING.md).

Le soglie proposte dall'audit (§8) sono ragionevoli ma non sono state
implementate, e non esiste una baseline: senza baseline il primo giorno di gate
è rosso e viene disattivato.

| Metrica | Warning | Revisione obbligatoria |
| --- | --- | --- |
| File sorgente | 500 LOC | 800 LOC |
| Funzione | 60 LOC | 100 LOC |
| Complessità ciclomatica | 15 | 30 |
| Complessità cognitiva | 15 | 25 |
| Parametri di funzione | 5 | 8 |

## Cosa serve per risolverlo

1. Scegliere il meccanismo minimo che produce questi numeri su Rust senza
   introdurre un framework: uno script AST (`syn` in un binario `tools/` o
   `cargo-geiger`-style) oppure l'output JSON di `cargo clippy` dove basta.
2. Congelare una baseline per crate, con la stessa logica ratcheting già usata
   in `refactored/scripts/ci/check-deadcode-baseline.sh`: la soglia può solo
   scendere.
3. Distinguere **warning** da **errore**: un file sopra 500 LOC non deve
   bloccare una PR legittima; sopra 800 sì, salvo eccezione registrata nel file
   di baseline con una motivazione.
4. Non frammentare automaticamente: il gate chiede una revisione, non impone
   uno split. Un file coeso di 850 righe può restare con un'eccezione scritta.
5. Includere i parametri di funzione perché `too_many_arguments` è già emerso
   nella wave precedente (`code-hygiene-2026-11-24/07-LEGACY-BRANCHES-AND-ARGS.md`,
   PARTIAL: otto funzioni di produzione).

## Acceptance

- [ ] il comando del gate è documentato e gira in CI in meno di 60 s
- [ ] esiste una baseline versionata per crate con i valori misurati al momento dell'adozione
- [ ] una funzione nuova sopra soglia fa fallire la CI; una esistente in baseline no
- [ ] ogni eccezione in baseline ha una motivazione scritta e un owner
- [ ] la soglia non è mai alzata per far passare una modifica

## Verifica

```sh
cd BrainRust
cargo run -p tools-structural-budget -- check   # nome del binario da definire in implementazione
# oppure, se lo script resta esterno:
python3 tools/structural_budget.py --check
```

## Non duplica

- `TICKET-22-QUALITY-GATE-RUST-PORT.md` riguarda il quality gate di script
  (`VELOX_RUST_QUALITY_GATE`), non le metriche strutturali del codice.
- BR-HOT-01 elenca otto hotspot di complessità già noti; non è un gate e non
  copre file, parametri o complessità cognitiva.
