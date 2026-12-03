# BR-NEW-09 — Evidenza prestazionale: benchmark e profiling mancanti

- **Priorità:** P2
- **Stato:** OPEN (aperto 2026-12-03)
- **Owner:** workspace `BrainRust` (`visualner`, `semantic-engine`)
- **Origine:** audit 2026-12-03 §5 (BR-NEW-05) e checklist "Blocking I/O /
  Algoritmi inefficienti — da profilare".

## Cosa è stato fatto e cosa no

BR-NEW-05 ha rimosso l'allocazione temporanea in
`visualner/src/extractor/names.rs::is_all_caps_word` e ha dimostrato
l'equivalenza Unicode con un test. **Non** è stato misurato alcun guadagno:
nessuna cifra before/after è stata prodotta, quindi nessuna affermazione
prestazionale è stata fatta.

Restano non misurati:

| Area | Domanda |
| --- | --- |
| `is_all_caps_word` | quante allocazioni evitate per 1.000 token? il tempo cambia in modo misurabile? |
| estrazione nomi | quanto costa `proper_name_runs` sul corpus multilingue? |
| semantic-engine | latenza per scena e RSS a 50/200 scene (misure dell'audit 2026-11-29 mai rieseguite) |
| I/O | esistono chiamate bloccanti nel percorso caldo oltre a `run_stdio`? |
| algoritmi | `resolve_chain_overlaps_with_scene_ends` e `admit` sono O(n²) su input reale? |

## Metodo richiesto

1. Usare un corpus fisso e versionato (non un microbenchmark sintetico isolato).
2. Riportare: tempo (mediana e p95), allocazioni, input e commit misurato.
3. Confrontare la variante con collezione temporanea e quella a scansione
   singola sullo stesso binario, non due build diverse.
4. Non aggiungere una soglia di performance alla CI finché la varianza non è
   misurata su almeno 10 run.
5. Nessuna nuova dipendenza di benchmarking senza motivazione: `std::time` e
   `scripts/bench_scene_parallelism.py` possono bastare per il primo numero.

## Acceptance

- [ ] esiste uno script riproducibile che stampa tempo e allocazioni per il
      percorso di classificazione dei nomi
- [ ] il report before/after di BR-NEW-05 è allegato al ticket (o dichiara
      esplicitamente che il guadagno è sotto la soglia di rumore)
- [ ] latenza e RSS del worker sono misurati su 50 e 200 scene
- [ ] ogni ottimizzazione successiva cita una misura, non un'intuizione
- [ ] nessuna soglia CI aggiunta senza 10 run di stabilità

## Limite attuale

Nessuna misura è stata eseguita in questa sessione: il ticket è la traccia per
non trasformare la rimozione dell'allocazione in un claim non verificato.
