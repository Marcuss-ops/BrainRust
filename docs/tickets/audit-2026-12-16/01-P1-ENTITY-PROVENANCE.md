# Rigenerare entity index, manifest e collision report

Stato: OPEN — remediation non implementata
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

## Rollback
Revert con nuovo commit in caso di regressione; non riscrivere main né disabilitare gate.
