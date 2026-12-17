# BR-RES-01 — Landare il cut audit 2026-11-29 e riportare la CI verde sul SHA pubblico

- **Priorità:** P0
- **Stato:** PARTIAL (2026-12-16): cut pushato in `4a0815d`, gate locali verdi; restano cinque run CI verdi e parità golden release
- **Owner:** repo `BrainRust` (landing) + pin del binario `semantic-engine`
- **Origine:** audit 2026-11-29 §4 BR-01; verifica locale 2026-11-29.

## Verifica 2026-12-16

`main` è a `4a0815d` (push del 2026-12-16) e il worktree è pulito. Gate locali
rieseguiti: `cargo fmt --all -- --check` RC 0, `cargo clippy --workspace
--all-targets --locked -- -D warnings` RC 0, `cargo test --workspace --locked
--no-fail-fast` RC 0 (69 target), test GLiNER/ONNX ignorati 2/2 con
`BRAINRUST_NER_MODEL=gliner25`, `tools/structural_budget.py --check` RC 0 (292
file, 142 eccezioni), `tools/dead_code_census.py --check` RC 0,
`lexicon/tools/build_entity_index.py --check` RC 0 (88 entries, 46 collisioni),
unittest `tools` 7 OK e `lexicon/tools` 10 OK. Dettaglio in
[audit-2026-12-16](../audit-2026-12-16/00-INDEX.md).

Non verificati su questo SHA: `cargo build --release -p semantic-engine
--locked` (non rieseguito), cinque run CI verdi pubbliche (`gh` non
autenticato in questa sessione), parità golden `refactored` col binario
release.

## Verifica 2026-12-03

`main` è a `78be68d` e i gate locali ora passano: `fmt`, `clippy -D warnings`
(quattro errori pre-esistenti corretti), test workspace, build release,
structural budget riconciliato, dead code census. Resta non eseguibile da qui
la sola conferma di **cinque run CI verdi sul nuovo SHA**, che richiede un push
su `main`; la parità golden con `refactored` usando il binario release non è
stata rieseguita. Vedi [audit-2026-12-03](../audit-2026-12-03/00-INDEX.md).

## Problema

`main` è fermo a `34e40f02` e contiene ancora il difetto che rende rossa la CI:

```rust
// overlay-compiler/src/editorial_plan_v2/planner/tests/chapter_overlay.rs:32
fn chapter_card<'a>(items: &'a [PlanItemV2]) -> Vec<&'a PlanItemV2> {
```

`needless_lifetimes` fa fallire `cargo clippy --workspace --all-targets -- -D warnings`,
quindi test workspace, build release e i gate contrattuali successivi non vengono
eseguiti. Le ultime cinque run su `main` sono fallite.

La correzione esiste **solo nel worktree**, insieme a tutto il resto:

| Misura | Valore |
| --- | --- |
| File tracciati modificati | 47 |
| File non tracciati | 5 (incluso questo documento e `audit-2026-11-29/`) |
| File di prodotto nuovi | `semantic-engine/src/protocol/budget.rs`, `semantic-core/tests/primitive_matrix.rs`, `overlay-compiler/src/editorial_plan_v2/planner/motion_selection.rs` |
| Commit su cui vive il fix | nessuno (`git show HEAD:...chapter_overlay.rs` mostra ancora i lifetime) |

Conseguenza: chi clona `main` oggi ottiene la CI rossa, il vecchio planner e
nessuna delle chiusure dichiarate `CLOSED` in `audit-2026-11-29`
(BR-AUDIT-28…34). Un ticket `CLOSED` che non è su `main` non è chiuso per il
progetto: è chiuso per il worktree di una sessione.

## Cosa serve per risolverlo

1. Fermare le sessioni concorrenti che scrivono lo stesso worktree: il landing
   non è riproducibile se i file cambiano durante la verifica.
2. Separare i commit per responsabilità, non un commit unico:
   - baseline CI (`chapter_overlay.rs`, una firma);
   - cut audit P1 (BR-AUDIT-29…34: worker, cache, NER, budget, identità, primitivi);
   - wave selezione motion (PHRASEMOT) con i golden rigenerati;
   - documenti (`audit-2026-11-29/`, questa wave).
3. Eseguire i gate sul contenuto del commit, non sul worktree sporco:
   `git stash --include-untracked` non è ammesso come scorciatoia; usare un
   worktree separato (`git worktree add ../br-landing <sha>`) per la verifica.
4. Push e conferma di cinque run CI verdi consecutive sul nuovo SHA.
5. Ricostruire `semantic-engine` release dallo stesso SHA e verificare che i
   golden di `refactored/testdata/overlay_plan` siano l'output di quel binario
   (nessun golden rigenerato da una build debug).

## Acceptance

- [x] `cargo fmt --all -- --check` RC 0 sul contenuto del commit
- [x] `cargo clippy --workspace --all-targets --locked -- -D warnings` RC 0
- [x] `cargo test --workspace --locked` RC 0 (2026-12-16, 69 target)
- [ ] `cargo build --release -p semantic-engine --locked` RC 0
- [ ] cinque run CI verdi consecutive sul nuovo SHA
- [x] `git status --porcelain` vuoto sul cut (nessun file di prodotto lasciato fuori)
- [ ] parità golden `refactored` verde usando il binario release del cut

## Verifica

```sh
cd BrainRust
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
VISUALNER_MODEL_DIR=$PWD/.tmp/udpipe-models cargo test --workspace --locked
cargo build --release -p semantic-engine --locked
```

## Perché non è stato fatto in questa sessione

Il worktree era in scrittura da una sessione concorrente (ultima modifica
`overlay-compiler/src/editorial_plan_v2/planner/presentation/split_text.rs`
alle 11:58, `refactored` alle 11:57). Committare a metà avrebbe congelato uno
stato non verificabile; l'utente non ha ancora deciso se fermare quella
sessione.
