# BR-RES-02 — Ranking degli hotspot misurato: churn × dimensione × complessità

- **Priorità:** P1
- **Stato:** CLOSED (2026-12-03)
- **Owner:** workspace `BrainRust`
- **Origine:** audit 2026-11-29 §6 ("Non ho ricalcolato il churn"), checklist "Shotgun Surgery — da misurare".

## Verifica 2026-12-03

`HOTSPOTS.md` è stato rigenerato sul commit `776ce57` con le tre finestre
(intero storico, 150 commit, 90 giorni). La tabella decisioni copre ogni file
mostrato nelle tre top 20 e ogni decisione `refactor` punta a un solo ticket
esistente. Ripetibilità verificata con due esecuzioni identiche dello script.

```sh
python3 tools/churn_hotspots.py --top 20
python3 tools/churn_hotspots.py --commits 150 --top 20
python3 tools/churn_hotspots.py --days 90 --top 20
```

## Problema

La priorità dei refactoring è stata decisa su dimensione del file e liste di
complessità storiche, non su quanto i file vengono toccati. L'audit lo dichiara
esplicitamente: nessun punteggio, nessun churn ricalcolato. Senza quel dato la
matrice "complessità × frequenza di modifica" resta un'intenzione.

Misura eseguita il 2026-11-29 su tutti i 287 commit del repository
(`git log --pretty=format: --name-only -- '*.rs' | sort | uniq -c`):

| File | Commit che lo toccano | LOC |
| --- | ---: | ---: |
| `pipelinegen-muscles/src/protocol.rs` | 46 | 47 |
| `semantic-engine/src/lib.rs` | 44 | 698 |
| `visualner/src/extractor.rs` | 38 | 69 |
| `visualner/src/extractor/values.rs` | 34 | — |
| `pipelinegen-muscles/src/lib.rs` | 32 | 51 |
| `pipelinegen-muscles/src/probe.rs` | 31 | — |
| `pipelinegen-muscles/src/render_audio_execution.rs` | 28 | — |
| `visualner/src/analysis.rs` | 24 | — |
| `semantic-core/src/lib.rs` | 24 | — |
| `semantic-core/src/manifest.rs` | 21 | 709 |

Dimensione (prime posizioni, file di produzione sotto `src/`):
`semantic-core/src/phrase_impact.rs` 1144, `overlay-compiler/src/editorial_plan_v2/planner/candidates.rs` 1082,
`semantic-engine/src/consolidate/recipes.rs` 1064, `overlay-compiler/src/editorial_composition/validate.rs` 965,
`semantic-engine/src/micro.rs` 952, `overlay-compiler/src/editorial_plan_v2/planner/admission.rs` 905,
`visualner/src/extractor/pipeline/names.rs` 886, `overlay-compiler/src/editorial_plan_v2/planner/presentation.rs` 856,
`visualner/src/extractor/pipeline/visual_recipes.rs` 825, `overlay-compiler/src/editorial_plan_v2/planner/coalesce.rs` 814.

I due elenchi non coincidono: i file più toccati sono piccoli e centrali
(`protocol.rs`, `lib.rs`), i file più grandi sono stabili. Un ticket che
rifattorizza `phrase_impact.rs` perché è il più lungo può essere la scelta
sbagliata se nessuno lo tocca.

## Cosa serve per risolverlo

1. Uno script riproducibile (`tools/churn_hotspots.py`) che produca una tabella
   con: commit che toccano il file, autore distinto, LOC, complessità
   ciclomatica per funzione, e il prodotto normalizzato (churn percentile ×
   dimensione percentile).
2. Finestra esplicita: tutto lo storico, ultimi 150 commit e ultimi 90 giorni,
   perché un file "caldo" solo nelle prime fasi non è caldo oggi.
3. Un file `HOTSPOTS.md` versionato con la tabella e una decisione per riga:
   refactor, stabilizzare, lasciare invariato.
4. Collegare la decisione ai ticket esistenti invece di aprire duplicati:
   `code-hygiene-2026-11-24/06-COMPLEXITY-HOTSPOTS.md` (BR-HOT-01) per la
   complessità, questa wave per il ranking.

## Acceptance

- [ ] `python3 tools/churn_hotspots.py` produce la tabella senza rete e in meno di 10 s
- [ ] `HOTSPOTS.md` contiene top 20 con churn, LOC e CC, e una decisione per file
- [ ] ogni decisione "refactor" punta a un ticket esistente o nuovo, mai a entrambi
- [ ] il ranking è ripetibile: due esecuzioni sullo stesso SHA danno lo stesso output

## Verifica

```sh
cd BrainRust
python3 tools/churn_hotspots.py --commits 287 --format markdown > /tmp/hotspots.md
diff <(python3 tools/churn_hotspots.py --commits 287 --format markdown) /tmp/hotspots.md
```

## Non duplica

BR-HOT-01 misura solo la complessità ciclomatica di otto funzioni già note e non
usa il churn. Questo ticket produce la misura che decide *quali* funzioni
contano.
