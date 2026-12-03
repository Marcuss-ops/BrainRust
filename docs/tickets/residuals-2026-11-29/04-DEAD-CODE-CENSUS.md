# BR-RES-04 — Censimento del dead code a livello di funzione e ratchet

- **Priorità:** P1
- **Stato:** CLOSED (2026-12-03)
- **Owner:** workspace `BrainRust`
- **Origine:** audit 2026-11-29 §5 ("Dead Code — censimento ancora necessario") e §9 punto 5.

## Verifica 2026-12-03

```sh
python3 tools/dead_code_census.py --check
# dead code census: ok (0 frozen items, 3 documented allows)
```

Il censimento gira in CI subito dopo il gate strutturale. Le tre
`#[allow(dead_code)]` residue hanno una motivazione scritta; nessun item nuovo
non raggiungibile è stato introdotto da questa wave.

## Problema

Il dead code non è mai stato misurato su Rust. Le wave precedenti hanno chiuso
casi puntuali — `BR-HYG-01` (PARTIAL) copre `tools/`, residui `imagecatalog` e
artefatti di worktree abbandonati; `TICKET-15` ha ritirato il motore phrase
legacy — ma nessun ticket risponde alla domanda: quante funzioni, tipi e moduli
non sono raggiungibili da nessun punto di ingresso?

Il confronto con il repository Go mostra il divario: `refactored` ha un gate
dedicato (`scripts/ci/check-deadcode-baseline.sh`, soglia 214, oggi 265) e
un'inventario per funzione; BrainRust non ha nulla di equivalente.

Stato misurato oggi: 4 `#[allow(dead_code)]` nel workspace, nessun censimento.

## Cosa serve per risolverlo

1. Definire i punti di ingresso reali, non presunti:
   - binari (`semantic-engine`, `visualner` se presente, `pipelinegen-muscles`);
   - operazioni NDJSON esposte al consumer Go (`semantic-engine/src/protocol.rs`);
   - API pubbliche consumate dai test come oracolo.
2. Separare tre classi, perché vanno trattate diversamente:
   - **dipendenze inutilizzate**: `cargo +nightly udeps --workspace`;
   - **item privati irraggiungibili**: lint `dead_code` con `RUSTFLAGS` dedicato,
     raccogliendo i warning invece di silenziarli;
   - **API `pub` senza consumer**: confronto dell'elenco esportato con i punti di
     ingresso NDJSON e con i consumer esterni reali.
3. Congelare una baseline per crate e adottare lo stesso ratchet downward del
   repo Go: il numero può solo scendere, mai salire per far passare una PR.
4. Registrare nel ticket, per ogni voce in baseline, se è:
   compatibilità storica con un artefatto esistente, oracolo di test, oppure
   candidata alla rimozione. Le prime due restano con motivazione; la terza si
   cancella.
5. Non usare `#[allow(dead_code)]` come scorciatoia: le 4 occorrenze attuali
   vanno giustificate o rimosse.

## Acceptance

- [ ] esiste un comando che stampa il numero di item irraggiungibili per crate
- [ ] la baseline è versionata e il gate fallisce se il numero cresce
- [ ] ogni voce in baseline ha una delle tre motivazioni ammesse
- [ ] zero `#[allow(dead_code)]` senza motivazione scritta accanto
- [ ] il conteggio è riproducibile su un worktree pulito

## Verifica

```sh
cd BrainRust
cargo +nightly udeps --workspace --locked
cargo clippy --workspace --all-targets --locked -- -W dead_code   # raccolta, non silenziamento
```

## Non duplica

`BR-HYG-01` (PARTIAL) copre strumenti e artefatti, non le funzioni.
`BR-DRY-02` (OPEN) copre la duplicazione di primitive, non la raggiungibilità.
