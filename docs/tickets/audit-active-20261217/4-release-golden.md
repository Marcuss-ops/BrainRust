# [P1] Chiudere BR-NEW-07: release golden parity e CI pubblica del consumer

**Baseline:** 3cda3fe. **Stato:** aperto; verifica runtime necessaria.
**Issue:** [#4](https://github.com/Marcuss-ops/BrainRust/issues/4)

## Evidenza
Al commit 3cda3fe `docs/tickets/audit-2026-12-03/02-CI-PUBLICATION-AND-GOLDEN-PARITY.md` registra suite locale verde sul cut 4a0815d (69 target), ma release semantic-engine non ricostruita, cinque CI verdi e parity `refactored/testdata/overlay_plan` mancanti. Non riaprire BR-NEW-10/11, già chiusi; #1 chart quality e #2 media facts sono distinti.
## Procedura
1. Determinare SHA esatto del Rust submodule/consumer e lockfile; clean checkout, `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo test --workspace --locked --no-fail-fast`, `cargo build --release -p semantic-engine --locked`.
2. Eseguire i gate documentati: lexicon provenance `lexicon/tools/build_entity_index.py --check`, structural budget, dead-code census, quantity matrix, mediaexec.v2 fixtures e test GLiNER/ONNX con modelli versionati; non segnare skipped come PASS.
3. Costruire consumer Go al pin corrispondente; eseguire golden overlay_plan con binario release, normalizzare solo campi nondeterministici dichiarati, confrontare manifest e source spans, schema, cache fingerprint e output. Un diff deve essere spiegato, non aggiornare golden in massa.
4. Registrare run CI realmente riferite allo SHA (cinque consecutive come criterio storico, non cinque commit diversi), artifacts e checksum, commands/RC. Se workflow manca usare gate equivalente approvato e dichiararlo, niente verde inventato.
## DoD
Release build + consumer parity + CI evidence pubblicata; aggiornare BR-NEW-07 e BR-RES-01 nello stesso PR. Nessun altro refactor finché il gate di release non è riproducibile.
