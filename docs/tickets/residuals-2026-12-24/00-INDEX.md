# Residui 2026-12-24 — gate rosso, hotspot drift, SSOT unità, observability

**Origine:** analisi statica del workspace `BrainRust` al commit `f1602bf`
(2026-12-24), albero pulito. Strumenti: `tools/churn_hotspots.py`,
`tools/structural_budget.py`, `tools/dead_code_census.py`, `Cargo.toml` dei
membri.

Nessun ticket di questa wave duplica uno esistente:

- `BR-RES-08` (observability) è **OPEN** e viene chiuso da `BR-RES-13`, che ne
  è il piano operativo codice-per-codice.
- `BR-RES-05/06/07` restano i proprietari di feature envy, primitive obsession
  e retry/false-success; qui si cita il punto esatto e non si riapre il tema.
- `BR-RES-03` (budget strutturale) resta il gate: `BR-RES-09` riporta la
  baseline al verde **senza** toccare soglie né aggiungere eccezioni.

## Stato misurato al 2026-12-24 (`f1602bf`)

| Gate | Comando | Esito |
| --- | --- | --- |
| Budget strutturale | `python3 tools/structural_budget.py --check` | **rc 1 — 9 violazioni** |
| Dead code | `python3 tools/dead_code_census.py --check` | rc 0 (0 frozen, 3 allow) |
| Ranking hotspot | `python3 tools/churn_hotspots.py --top 20` | diverge da `HOTSPOTS.md` |

Soglie del gate (`tools/structural_budget.py`, `LIMITS`), invariate:

```
file_loc   warn 500  error 800
fn_loc     warn  60  error 100
cc         warn  15  error  30
cognitive  warn  15  error  25
params     warn   5  error   8
```

## Ticket

| ID | Pri | Stato | Titolo | File |
| --- | --- | --- | --- | --- |
| BR-RES-09 | P0 | DONE | Ripristinare il budget strutturale: 9 violazioni in `pipelinegen-muscles` | [01-GATE-STRUCTURAL-RED.md](01-GATE-STRUCTURAL-RED.md) |
| BR-RES-10 | P0 | DONE | `names.rs` 2439 LOC / CC 58: split del modulo e rename in `person_context` | [02-NAMES-MODULE-SPLIT.md](02-NAMES-MODULE-SPLIT.md) |
| BR-RES-11 | P1 | DONE | SSOT unità→tipo: eliminare le due tabelle hardcoded in `values.rs` e `spellout/quantity.rs` | [03-UNIT-TYPE-SSOT.md](03-UNIT-TYPE-SSOT.md) |
| BR-RES-12 | P1 | DONE | `HOTSPOTS.md` non è più riproducibile: rigenerare tabelle e decisioni | [04-HOTSPOTS-REGEN.md](04-HOTSPOTS-REGEN.md) |
| BR-RES-13 | P2 | DONE (con limiti dichiarati) | Chiude BR-RES-08: request_id, latenze per stage, coda vs esecuzione NER | [05-OBSERVABILITY-EXECUTION.md](05-OBSERVABILITY-EXECUTION.md) |

## Ordine di esecuzione

1. **BR-RES-09** — il gate è rosso su HEAD: nessun altro lavoro può passare CI
   finché resta così. Fix in `transform_operations.rs` (violazione nuova) e
   `segmented.rs` (delta maggiore), poi `cut.rs` e `probe.rs`.
2. **BR-RES-10** — il file più grande del repo è anche #4 per churn; il rename
   in `person_context` era già deciso (BR-HOT-01) e non è mai atterrato.
3. **BR-RES-11** — l'unica duplicazione di conoscenza misurata oggi, con drift
   già attivo (`рублей`).
4. **BR-RES-12** — dopo 09/10: il documento deve dire la verità sul commit che
   lo contiene.
5. **BR-RES-13** — P2, non blocca nulla.
