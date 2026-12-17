# BR-NEW-08 — Ridurre il debito strutturale riconciliato (142 eccezioni)

- **Priorità:** P1
- **Stato:** OPEN (aperto 2026-12-03; gate verde dal 2026-12-07; baseline riconciliata il 2026-12-16 e cut pushato in `4a0815d`)
- **Owner:** workspace `BrainRust` (per crate: `overlay-compiler`,
  `semantic-core`, `semantic-engine`, `visualner`, `pipelinegen-muscles`)
- **Origine:** riconciliazione BR-RES-03 del 2026-12-03.

## Cosa è successo

Il gate `tools/structural_budget.py --check` non era mai stato eseguito dopo
l'adozione del 2026-11-29: la CI falliva prima, su `cargo fmt`. Al primo run
utile (2026-12-03, `78be68d`) ha rilevato **30 scostamenti** rispetto alla
baseline, tutti pre-esistenti tranne +3 cognitive di `assign_entity_media`
introdotti da BR-NEW-03.

La baseline è stata ri-congelata al valore misurato, mantenendo owner e
motivazione e aggiungendo `reconciled_at`/`reconciled_reason`. Le soglie in
`LIMITS` **non** sono cambiate. Il risultato è una fotografia onesta del debito:
142 eccezioni, non zero.

## Riconciliazione 2026-12-16

Dopo la chiusura dei residui dell'audit `audit-2026-12-16`, il gate
`tools/structural_budget.py --check` misurava 142 eccezioni con alcuni
scostamenti di percorso rispetto alla baseline del 2026-12-03. La baseline è
stata ri-riconciliata al valore misurato: `pipelinegen-muscles/src/protocol/certification.rs`
rimosso (file non più presente), aggiunto
`pipelinegen-muscles/src/render_audio_execution/segmented.rs`; invariati
owner e motivazione, `LIMITS` non modificato, aggiunti `reconciled_at` e
`reconciled_reason` alle entry modificate (le entry invariate mantengono la
data 2026-12-03). Risultato: `structural budget: ok (292 production files)`,
rc 0, 142 eccezioni. Il debito strutturale resta quindi interamente
preesistente e non aumenta. La baseline riconciliata è committata e pushata in
`4a0815d` (2026-12-16).

## Perché serve un ticket separato

Da qui in avanti il ratchet può solo scendere, ma nessuno ha ancora ridotto il
debito. Un gate verde con 142 eccezioni impedisce la crescita, non la riduce.
Senza un piano, la riconciliazione diventa una scusa permanente.

## Candidati, in ordine di hotspot misurato (HOTSPOTS.md 2026-12-03)

| File | LOC | Max CC | Decisione |
| --- | ---: | ---: | --- |
| `overlay-compiler/.../planner/admission.rs` | 1058 | 40 | analizzare `admit` per estrarre i contatori di lane; nessuno split senza parità golden |
| `overlay-compiler/.../planner/coalesce.rs` | 1055 | 26 | `resolve_chain_overlaps_with_scene_ends` (127 LOC, cognitive 73) è il primo bersaglio |
| `overlay-compiler/.../planner/presentation.rs` | 876 | 33 | BR-RES-05: spostare le decisioni di tipografia fuori dal planner |
| `semantic-engine/.../consolidate/recipes.rs` | 1064 | 43 | BR-RES-06: ricette come tipo di dominio |
| `pipelinegen-muscles/src/probe.rs` | 564 | 36 | BR-RES-07: `validate_output` dopo la chiusura BR-NEW-02 |

## Regole

- Nessuno split artificiale per far scendere una metrica: la coesione vince.
- Ogni riduzione deve avere parità golden o test di equivalenza prima/dopo.
- La baseline si aggiorna solo verso il basso; un'eccezione nuova richiede owner
  e motivazione scritte nel JSON.
- Non alzare `LIMITS` per far passare una modifica.

## Acceptance

- [ ] esiste un piano per i cinque candidati con ticket/commit per ciascuno
- [ ] il numero di eccezioni nella baseline non aumenta in nessuna PR
- [ ] almeno un candidato scende sotto la soglia di errore con parità verde
- [ ] ogni eccezione rimossa ha un test che ne fissa il comportamento
- [ ] `python3 tools/structural_budget.py --check` resta RC 0 durante la riduzione
