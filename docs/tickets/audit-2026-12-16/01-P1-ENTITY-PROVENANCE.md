# Rigenerare entity index, manifest e collision report

Stato: PARTIAL / BLOCKED_PREEXISTING — provenienza, indice, collision report e test Python corretti e verificati il 2026-12-16; suite Rust e structural budget bloccati da debito preesistente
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
- [ ] Manifest e indice con ID identici, hash/provenance corretti, report rigenerato; suite Rust e consumer verdi.
- [ ] Allegare SHA, comandi e log; aggiornare stato soltanto con evidenza.

## Esito locale 2026-12-16
- [x] `lexicon/entity_index_sources_v1.json`: aggiunte le provenance mancanti `wd:Q263621` e `wd:Q2289691` con la stessa fonte gia dichiarata nel manifest (`item_url` Wikidata, `source: Wikidata entity data and localized labels; curated surface/context cues`, licenza `CC0-1.0` e `source_url` esistenti); nessuna provenance inventata.
- [x] `packaged_index_sha256` allineato all'hash reale dell'indice `63e5427343f3775abb0d55a983c7dd1406a709faebf28c9236584b1745562857`; `index_sha256` del report e `source_manifest_sha256` rigenerati; `entry_count` da 86 a 88; `collision_count` 46 invariato; nessuna modifica manuale all'indice.
- [x] `python3 lexicon/tools/build_entity_index.py --check` -> `entity index valid: 88 entries, 46 alias collisions` (rc 0).
- [x] Aggiunto `lexicon/tools/test_build_entity_index.py` (10 test: provenance mancante, hash indice, collision report obsoleto, fixture mancante, duplicati, ecc.); `python3 -m unittest discover -s lexicon/tools -p 'test_*.py'` -> 10 test OK.
- [x] `.github/workflows/ci.yml`: step test lexico passa da solo `test_build_place_index.py` a `test_*.py`, includendo i nuovi test.
- [x] `cargo fmt --all -- --check` -> rc 0.
- [~] `cargo test --workspace --locked --no-fail-fast` -> timeout 300 s prima della fine; 18 suite ok, 5 suite FAILED: `semantic-core` lib 301 passed / 1 failed (`entity_linker::tests::every_confusable_index_sense_has_three_positive_and_negative_contexts`, panico su `dove surname`: left None right Some("wd:Q13634093")); `semantic-engine` lib 200 passed / 35 failed; `chart_acceptance_36` fallisce per `libonnxruntime.so` mancante; `chart_bare_cue` 2 failed; `chart_contextual_numeric` 8 failed. I file compilati coinvolti (`semantic-core/src/*`, `lexicon/entity_index_v1.json`, confusables) non sono stati toccati da questo intervento: i fallimenti sono debit preesistente dello snapshot (linker lexical/cross-type e ambiente ONNX), non causati da BR-01.
- [~] `python3 tools/structural_budget.py --check` -> rc 1, `structural budget: 57 violation(s)` su baseline stantia (es. `visualner/src/extractor/pipeline/names.rs`); debito preesistente non introdotto da BR-01, da congelare in ticket separato.
- [x] Limiti dichiarati: clippy, check language packs/units/place index/no-network/mediaexec.v2 e parita snapshot Go PipelineGen non rieseguiti; nessun push; la DoD "suite Rust e consumer verdi" resta non soddisfatta per i fallimenti preesistenti sopra, che richiedono un intervento separato sul linker e sull'ambiente ONNX.

## Rollback
Revert con nuovo commit in caso di regressione; non riscrivere main né disabilitare gate.
