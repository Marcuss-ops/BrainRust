# Audit 2026-12-16 — BrainRust

Snapshot: `3884343f8fdf506784536bdcc5230935f7cd75ee`. Analisi statica di albero, metadati, workflow e log; test locali non eseguiti all'apertura. Ticket chiuso in locale e committato in `4a0815d` (push su `main`, 2026-12-16). Verificare ticket precedenti e run aggiornati prima di intervenire.

- [x] P1 [Rigenerare entity index, manifest e collision report](01-P1-ENTITY-PROVENANCE.md) — provenance/indice/collision rigenerati, `build_entity_index.py --check` OK (88 entries, 46 collisions), 10 unittest OK, fmt OK; suite Rust `cargo test --workspace --locked --no-fail-fast` rc 0, test GLiNER/ONNX ignorati 2/2 passati, clippy `-D warnings` rc 0, structural budget OK (292 production files, baseline riconciliata 2026-12-16). Committato e pushato su `main` in `4a0815d` il 2026-12-16. Limiti: consumer Go e check di contratto non rieseguiti; cinque run CI verdi e parità golden release non verificate.
