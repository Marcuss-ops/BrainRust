# BR-NEW-10 — Le event frame non ricevono mai `time` (11 lingue)

- **Priorità:** P1
- **Stato:** OPEN (aperto 2026-12-03)
- **Owner:** `semantic-engine` (`events`) + `semantic-core` (`temporal_facts`)
- **Blocca:** `cargo test --workspace --locked` (`event_taxonomy_44`)
- **Origine:** verifica gate 2026-12-03; riprodotto anche su worktree pulito di
  `78be68d`.

## Sintomo

```sh
cargo test -p semantic-engine --test event_taxonomy_44 --locked
```

```
de/protest_strike: no asserted grounded frame in Maya Chen protestierte 2023.
```

La frame esiste (`status: asserted`, trigger grounded, partecipante `Maya
Chen`), ma non ha il campo `time`. Il test richiede
`event["time"]["normalized_date"] == "2023"`.

## Evidenza

Per tutte e 11 le lingue, con il primo trigger di `protest_strike`:

```
de protestierte   -> time None
en protested      -> time None
es protestó       -> time None
fr a protesté     -> time None
id memprotes      -> time None
it ha protestato  -> time None
nl protesteerde   -> time None
pl protestował    -> time None
pt protestou      -> time None
ru протестовал    -> time None
tr protesto etti  -> time None
```

Il manifest della scena contiene `temporal_facts: []` anche con
`im Jahr 2023` e con `2023 in Berlin`: il problema è a monte
dell'attacco dell'evento, nella estrazione delle date tedesche (e non solo).

## Perché non è chiuso qui

Attaccare `EventFrame.time` senza una `TemporalFact` produrrebbe un tempo
inventato, che è esattamente il falso successo che BR-RES-07 vieta. Serve prima
capire perché un anno nudo non produce una fact temporale, poi collegare la
fact alla frame con la stessa prossimità usata per i partecipanti.

## Cosa serve per chiuderlo

1. Verificare l'estrazione di un anno nudo (`2023.`) per ogni lingua e
   confrontarla con una forma contestualizzata (`nel 2023`, `im Jahr 2023`).
2. Se il tedesco è l'unico buco, correggere lì; se è condiviso, correggere in
   `semantic-core` e aggiungere il caso al corpus multilingue.
3. Collegare `EventFrame.time` solo da una `TemporalFact` con
   `normalized_date` non vuota e con la stessa regola di prossimità già usata
   per date/place.
4. Rieseguire `event_taxonomy_44` completo (9 tipi × 11 lingue).

## Acceptance

- [ ] almeno una `TemporalFact` con `normalized_date: "2023"` per il fixture
- [ ] `EventFrame.time.normalized_date == "2023"` per tutti i 9 tipi × 11 lingue
- [ ] nessun tempo sintetizzato senza una fact grounded
- [ ] `cargo test -p semantic-engine --test event_taxonomy_44 --locked` RC 0
- [ ] il corpus multilingue copre il caso anno nudo

## Non duplica

TICKET-44 definisce il requisito; BR-AUDIT-19/BR-RES-07 riguardano
l'allineamento temporale e i falsi successi. Qui il difetto misurato è che la
frame non ha alcun tempo, non che il tempo sia sbagliato.
