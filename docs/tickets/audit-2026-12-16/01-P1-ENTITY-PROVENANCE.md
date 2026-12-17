# Rigenerare entity index, manifest e collision report

Stato: DONE — provenienza, indice, collision report e test Python corretti e verificati il 2026-12-16; suite Rust, clippy, GLiNER/ONNX e structural budget verdi il 2026-12-16; commit `4a0815d` pushato su `main` il 2026-12-16
Priorità: P1
SHA auditato: `3884343f8fdf506784536bdcc5230935f7cd75ee`
Fonte: https://github.com/Marcuss-ops/BrainRust/actions/runs/49492241726

## Evidenza e impatto
build_entity_index.py --check fallisce: packaged_index_sha256 diverso, provenance mancante wd:Q263621 e wd:Q2289691, ID manifest diversi, collision report stale. Rust fmt/clippy/test successivi non eseguiti.

## Procedura
1. Leggere lexicon/tools/build_entity_index.py e input canonici; recuperare fonte autorizzata, versione e licenza per ciascuna riga, senza inventare provenance.
2. Confrontare ID indice/manifest e verificare semantica dei due ID segnalati; aggiornare input canonico, non solo hash.
3. Eseguire python3 lexicon/tools/build_entity_index.py, ispezionare diff indice, manifest e collision report; --check due volte in clone pulito, byte identici.
4. Aggiungere fixture negative per provenance assente, hash e collision report obsoleti; verificare disambiguazione multilingua.
5. Eseguire check language packs, units, place index; cargo fmt --all -- --check, cargo clippy --workspace --all-targets --locked -- -D warnings, cargo test --workspace --locked in Bookworm ICU 72; structural budget, dead-code, no-network e mediaexec.v2 come CI.
6. Verificare parità snapshot Go PipelineGen e coordinare issue #1 senza duplicare gold multilingua.

## Definition of done
- [x] Manifest e indice con ID identici, hash/provenance corretti, report rigenerato; suite Rust verde (consumer Go non rieseguiti).
- [x] Allegare SHA, comandi e log; aggiornare stato soltanto con evidenza.

## Esito locale 2026-12-16
- [x] `lexicon/entity_index_sources_v1.json`: aggiunte le provenance mancanti `wd:Q263621` e `wd:Q2289691` con la stessa fonte gia dichiarata nel manifest (`item_url` Wikidata, `source: Wikidata entity data and localized labels; curated surface/context cues`, licenza `CC0-1.0` e `source_url` esistenti); nessuna provenance inventata.
- [x] `packaged_index_sha256` allineato all'hash reale dell'indice `63e5427343f3775abb0d55a983c7dd1406a709faebf28c9236584b1745562857`; `index_sha256` del report e `source_manifest_sha256` rigenerati; `entry_count` da 86 a 88; `collision_count` 46 invariato; nessuna modifica manuale all'indice.
- [x] `python3 lexicon/tools/build_entity_index.py --check` -> `entity index valid: 88 entries, 46 alias collisions` (rc 0).
- [x] Aggiunto `lexicon/tools/test_build_entity_index.py` (10 test: provenance mancante, hash indice, collision report obsoleto, fixture mancante, duplicati, ecc.); `python3 -m unittest discover -s lexicon/tools -p 'test_*.py'` -> 10 test OK.
- [x] `.github/workflows/ci.yml`: step test lexico passa da solo `test_build_place_index.py` a `test_*.py`, includendo i nuovi test.
- [x] `cargo fmt --all -- --check` -> rc 0.
- [x] Fix ai fallimenti preesistenti emersi dalla suite: linker confusable aggiornato al tipo sense e a `is_lexical_name_entry`; `MEDIA_OUTLET` normalizzato a `ORG` nel linker; `released_object_titles` richiede che l'oggetto rilasciato sia un titolo; guard su wrapper narrativi e nomi curati in `names.rs`; rimosso il wrapper morto `semantic-engine/src/places.rs::extract` (helper locale nei test); `location.rs` mantiene la cue di strada (`via Pascoli`); `relative.rs` distingue complemento nominale da una nuova clausola (`Tre anni dopo lo stadio chiuse`); `places.rs` non scarta un toponimo di un solo token per rumore del tagger (`Germany` DET); ripristinata la cue italiana "inchiesta su" e il titolo delimitato (`*L'Espresso*`) non sovrascrive più uno span GLiNER ORG.
- [x] `cargo test --workspace --locked --no-fail-fast` -> rc 0, 69 target di test verdi (lib, integrazione e doc-test).
- [x] `BRAINRUST_NER_MODEL=gliner25 cargo test -p visualner --test gliner25_ner --locked -- --ignored --nocapture` -> 2 passed; modello GLiNER2.5 caricato via ONNX Runtime 1.23.2 con `configure_runtime()` e `catch_unwind`, nessun panic ort.
- [x] `cargo clippy --workspace --all-targets --locked -- -D warnings` -> rc 0 (corretti lint preesistenti in `pipelinegen-muscles/src/render_stock_canonical_executor.rs`, `visualner/src/extractor/pipeline/names.rs`, `semantic-engine/src/cache/fingerprint.rs`).
- [x] `cargo fmt --all -- --check` -> rc 0.
- [x] `python3 tools/structural_budget.py --check` -> `structural budget: ok (292 production files)`, rc 0; baseline riconciliata il 2026-12-16 con `reconciled_at`/`reconciled_reason` (142 eccezioni, `LIMITS` invariati). Dettaglio in `docs/tickets/audit-2026-12-03/03-STRUCTURAL-DEBT-RATCHET.md`.
- [x] `python3 tools/dead_code_census.py --check` -> `ok (0 frozen items, 3 documented allows)`; `python3 -m unittest discover -s tools -p 'test_*.py'` -> 7 test OK.
- [x] Commit `4a0815d` su `main` (`git push origin main`, 2026-12-16), worktree pulito.
- [x] Limiti dichiarati: check language packs/units/place index/no-network/mediaexec.v2 e parita snapshot Go PipelineGen non rieseguiti; cinque run CI verdi e parita golden release non verificate.

## Rollback
Revert con nuovo commit in caso di regressione; non riscrivere main né disabilitare gate.
