# BR-NEW-07 — Conferma pubblica della CI e parità golden col binario release

- **Priorità:** P1
- **Stato:** PARTIAL (2026-12-16): push `4a0815d` fatto e gate locali verdi; restano cinque run CI verdi e parità golden release
- **Owner:** repo `BrainRust` (push) + consumer `refactored`
- **Origine:** BR-RES-01, criteri non eseguibili nella sessione locale del
  2026-12-03 (nessun push autorizzato).

## Cosa è già verde in locale

Su `78be68d` + le modifiche del 2026-12-03:

| Gate | Esito |
| --- | --- |
| `cargo fmt --all -- --check` | ✅ |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | ✅ |
| `cargo test --workspace --locked` | ❌ per BR-NEW-10/11 (`event_taxonomy_44`); BR-NEW-06 corretto |
| `cargo build --release -p semantic-engine --locked` | da rieseguire dopo BR-NEW-06 |
| `python3 tools/structural_budget.py --check` | ✅ (baseline riconciliata) |
| `python3 tools/dead_code_census.py --check` | ✅ |
| `contract/mediaexec.v2/validate.py` | ✅ (4 golden + 2 fixture) |

## Verifica 2026-12-16

Commit `4a0815d` pushato su `main` (`git status` pulito). Gate locali verdi:
`cargo fmt --all -- --check` RC 0, `cargo clippy --workspace --all-targets
--locked -- -D warnings` RC 0, `cargo test --workspace --locked --no-fail-fast`
RC 0 (69 target), test GLiNER/ONNX ignorati 2/2 con
`BRAINRUST_NER_MODEL=gliner25`, `tools/structural_budget.py --check` RC 0 (292
file, baseline riconciliata), `tools/dead_code_census.py --check` RC 0,
`lexicon/tools/build_entity_index.py --check` RC 0 (88 entries, 46 collisioni),
unittest `tools` 7 OK e `lexicon/tools` 10 OK. Dettaglio in
[audit-2026-12-16](../audit-2026-12-16/00-INDEX.md).

Non verificati su questo SHA: `cargo build --release -p semantic-engine
--locked` (non rieseguito), cinque run CI verdi pubbliche (`gh` non
autenticato in questa sessione), parità golden `refactored/testdata/overlay_plan`
col binario release.

## Cosa manca e perché non è chiudibile qui

1. **Chiudere BR-NEW-10 (tempo evento) e BR-NEW-11 (negazione attiva
   tedesca).** Sono gli unici due test rossi residui della suite workspace,
   entrambi pre-esistenti e riprodotti su `78be68d` pulito.
2. **Cinque run CI verdi consecutive sul nuovo SHA.** Richiedono commit e push
   su `main`, non autorizzati in questa sessione. Non basta il verde locale.
3. **Parità golden `refactored` con il binario release del cut.** Il consumer
   Go non è stato ricostruito; la verifica va fatta dopo il push, usando
   l'artefatto release dello stesso SHA.
4. **`git status --porcelain` vuoto sul cut.** Il cut contiene le modifiche di
   questa wave; va commitato e ripulito prima della conferma.

## Ordine

1. Chiudere BR-NEW-10 e BR-NEW-11 (suite workspace verde).
2. Ricostruire `semantic-engine` release e rieseguire quantity matrix,
   no-network e media contract su quel binario.
3. Commit del cut e push (autorizzazione esplicita richiesta).
4. Attendere cinque run verdi consecutive.
5. Eseguire la parità golden di `refactored` con il binario release.

Già eseguito in locale su `78be68d` + wave 2026-12-03: fmt, clippy, release,
quantity matrix (1973/1973), no-network, media contract, structural budget,
dead code census. BR-NEW-06 è chiuso.

## Acceptance

- [x] `cargo test --workspace --locked` RC 0 sul cut (2026-12-16, 69 target)
- [ ] `cargo build --release -p semantic-engine --locked` RC 0 sul cut
- [x] `git status --porcelain` vuoto sul cut pushato (`4a0815d`)
- [ ] cinque run CI verdi consecutive sullo SHA pubblico
- [ ] parità golden `refactored/testdata/overlay_plan` verde col binario release

## Non duplica

Aggiorna BR-RES-01 (PARTIAL) con l'evidenza locale; non riapre i finding
BR-NEW-01…05, già chiusi.
