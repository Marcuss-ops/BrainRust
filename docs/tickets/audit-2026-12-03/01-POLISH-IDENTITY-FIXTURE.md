# BR-NEW-06 — Il fixture polacco non produce identità (test deterministicamente rosso)

- **Priorità:** P0
- **Stato:** CLOSED (2026-12-03)
- **Owner:** `semantic-engine` + `visualner` (identity extraction)
- **Blocca:** `cargo test --workspace --locked`, quindi BR-RES-01 e ogni run CI
- **Origine:** verifica dei gate del 2026-12-03 su `78be68d`.

## Sintomo

```sh
cargo test -p semantic-engine --test entities_identity --locked \
  polish_identity_surfaces_remain_grounded_when_matching_uses_lemmas
```

```
thread 'polish_identity_surfaces_remain_grounded_when_matching_uses_lemmas'
panicked at semantic-engine/tests/entities_identity.rs:93:5:
fixture should produce identities
test result: FAILED. 0 passed; 1 failed
```

Il test è deterministico: fallisce anche da solo, non solo nella suite parallela.
Riprodotto anche su un worktree pulito di `78be68d` (nessuna modifica della
wave BR-NEW-01…05): è pre-esistente.

## Cosa verifica il test

Il fixture è:

```
Proszę zamknąć drzwi w pokoju po zakończeniu nagrania.
```

Il test richiede che il manifest contenga almeno un'identità e che ogni
`canonical_surface` sia una mention grounded nel testo. È una garanzia di
correttezza: un'identità non può essere inventata dal linker.

## Perché è un problema aperto

Non è ancora deciso se:

1. l'estrazione polacca ha perso un'identità che dovrebbe trovare (`pokoju`,
   locativo di `pokój`, o un evento); oppure
2. il fixture non contiene un'entità nominata e il test era verde solo grazie a
   un comportamento precedente, non a un requisito reale.

La distinzione va fatta leggendo il manifest prodotto, non indebolendo
l'asserzione. La verifica su un worktree pulito di `78be68d` è in corso ed è la
prova che il difetto è pre-esistente alla wave BR-NEW-01…05 (che non tocca
l'estrazione delle identità).

## Cosa serve per chiuderlo

1. Stampare il manifest del fixture e classificare ogni identità attesa:
   persona, organizzazione, luogo, evento. Verificare se `pokoju` è nel
   gazetteer/lessico eventi e con quale lemma.
2. Se l'estrazione è corretta e il fixture non nomina nulla, sostituire il
   fixture con una frase polacca che nomini davvero un'entità (con la stessa
   garanzia di grounding), motivando il cambio nel test.
3. Se l'estrazione è sbagliata, correggere il percorso lemma → identità e
   aggiungere il caso al corpus polacco.
4. Eseguire il test 5 volte di fila e la suite `entities_identity` completa.

## Causa e chiusura (2026-12-03)

`pokoju` è il locativo di `pokój` (stanza), ma anche il nome del villaggio
`Pokój`. Il fixture produceva un'identità solo grazie a quel falso candidato
place, che i commit successivi (`8241688` blocklist place polacca, `bfabb9e`)
hanno correttamente bloccato. Il manifest del fixture, oggi, non contiene
nessuna identità: il test non esercitava più la garanzia che dichiarava.

Il fixture è stato sostituito con un caso obliquo reale:

```
Proszę zamknąć drzwi w Warszawie po zakończeniu nagrania.
→ canonical_id: location:warszawa
→ canonical_surface: Warszawie (mention grounded)
```

L'asserzione è stata **rafforzata**: oltre al grounding, il test verifica che
la chiave usi la forma dizionariale (`location:warszawa`) mentre la superficie
pubblica resti la mention obliqua (`Warszawie`). Nessun `#[ignore]`, nessun
`allow`, nessuna asserzione rimossa.

Verifica: `cargo test -p semantic-engine --test entities_identity --locked` →
11 passed, 0 failed.

## Acceptance

- [x] il test passa in modo deterministico su un checkout pulito
- [x] la `canonical_surface` resta una mention grounded (nessuna asserzione rimossa)
- [x] il fixture è cambiato con una motivazione verificabile e un'asserzione più forte
- [x] `cargo test -p semantic-engine --test entities_identity --locked` RC 0
- [x] nessun `#[ignore]` e nessun `allow` introdotto per farlo passare

## Non duplica

BR-AUDIT-32/26 riguardano le policy di acronimo e il grounding delle superfici;
qui il problema è un fixture che non produce **nessuna** identità, quindi il
test non esercita la garanzia che dichiara.
