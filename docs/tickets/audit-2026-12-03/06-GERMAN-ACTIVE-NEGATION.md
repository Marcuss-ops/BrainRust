# BR-NEW-11 — La negazione tedesca attiva sopprime la event frame

- **Priorità:** P1
- **Stato:** CLOSED (2026-12-05)
- **Owner:** `semantic-engine` (`events`, `events/proximity.rs`)
- **Blocca:** `cargo test --workspace --locked` (`event_taxonomy_44`)
- **Origine:** verifica gate 2026-12-03; riprodotto su worktree pulito `78be68d`.

## Sintomo

```sh
cargo test -p semantic-engine --test event_taxonomy_44 --locked
```

```
de/crime_incident: expected negation in Maya Chen nicht überfiel 2023.: []
```

Non viene prodotta **nessuna** frame, non una frame con status sbagliato. La
stessa frase senza `nicht` produce due frame:

```
Maya Chen überfiel 2023.        -> attack_battle, crime_incident (asserted)
Maya Chen nicht überfiel 2023.  -> []
```

La negazione passiva già coperta funziona:

```
Maya Chen wurde nicht festgenommen. -> arrest (negated)
```

## Perché accade (ipotesi da confermare)

`status()` in `events/proximity.rs` conosce `nicht`, ma non viene mai chiamato:
l'inserimento di `nicht` tra soggetto e verbo impedisce l'estrazione del
trigger. Il test esistente copre solo la forma passiva, dove il trigger è in
fondo alla frase; la forma attiva `nicht + verbo` non è coperta.

## Cosa serve per chiuderlo

1. Tracciare il percorso soggetto → verbo con l'avverbio interposto e
   verificare quale fase scarta il candidato (segmentazione, matching del
   trigger, assegnazione del partecipante).
2. Se l'avverbio è il problema, trattarlo come token trasparente nel matching
   del trigger senza allargare la span di evidenza.
3. Non trasformare `status` in un default: la frame deve esistere e portare
   `negated`, non sparire.
4. Aggiungere la forma attiva al test tedesco esistente e rieseguire le 9 × 11
   combinazioni.

## Acceptance

- [x] `Maya Chen nicht überfiel 2023.` produce `crime_incident` con `status: negated`
- [x] `Maya Chen überfiel 2023.` resta `asserted` (nessuna regressione)
- [x] la forma passiva `wurde nicht festgenommen` resta `negated`
- [x] il trigger è ancora una slice esatta del testo
- [x] `cargo test -p semantic-engine --test event_taxonomy_44 --locked` RC 0

## Chiusura 2026-12-05

Il trigger veniva estratto; era il **partecipante** a cadere. Con `nicht`
tra soggetto e verbo il parser delle dipendenze non collega più la persona
al verbo; poiché la frase ha dipendenze, il gate esistente sopprimeva il
fallback di prossimità e la frame restava senza agente. Il 2026-12-05 la
frame spariva del tutto perché mancava anche la data (BR-NEW-10); chiuso
quello, la frame esisteva ma con `participants: []`.

`nearest_candidate_with_adverb_subject` lega ora il partecipante unico
precedente separato dal trigger solo da token `ADV`/`PART`, senza allargare
la span del trigger né inventare un soggetto: due persone prima del trigger
restano ambigue. Lo `status` continua a venire dalla tabella di negazione
della lingua, quindi la forma passiva e quella attiva senza `nicht` non
cambiano. Regressione unitaria:
`events::tests::interposed_adverb_keeps_the_active_subject_as_the_agent`.

Verifica:

```sh
cargo test -p semantic-engine --lib events::tests
# 29 passed, 0 failed (2026-12-05)

cargo test -p semantic-engine --test event_taxonomy_44
# 3 passed, 0 failed
```

## Non duplica

Il test tedesco esistente (`german_negation_and_uncertainty_are_preserved_on_event_frames`)
copre solo la diatesi passiva; questo ticket copre l'attivo con avverbio
interposto.
