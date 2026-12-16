# Audit 2026-12-16 — BrainRust

Snapshot: `3884343f8fdf506784536bdcc5230935f7cd75ee`. Analisi statica di albero, metadati, workflow e log; test locali non eseguiti. Ticket aperti, non fix. Verificare ticket precedenti e run aggiornati prima di intervenire.

- [x] P1 [Rigenerare entity index, manifest e collision report](01-P1-ENTITY-PROVENANCE.md) — provenance/indice/collision rigenerati, `build_entity_index.py --check` OK (88 entries, 46 collisions), 10 unittest OK, fmt OK; suite Rust `cargo test --workspace --locked --no-fail-fast` rc 0, test GLiNER/ONNX ignorati 2/2 passati, clippy `-D warnings` rc 0, structural budget OK (292 production files, baseline riconciliata 2026-12-16). Limiti: consumer Go e check di contratto non rieseguiti.
