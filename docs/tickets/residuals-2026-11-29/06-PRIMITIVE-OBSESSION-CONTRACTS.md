# BR-RES-06 — Primitive obsession nei contratti: unità, valuta, periodo, ricetta

- **Priorità:** P1
- **Stato:** PARTIAL (2026-12-24) — codice completo, resta il consumer Go
- **Owner:** `semantic-core` (modello), consumer `overlay-compiler` e consumer Go
- **Origine:** audit 2026-11-29 §5 ("Primitive Obsession — da censire nei contratti").

## Aggiornamento 2026-12-24

Decisione sui campi aperti di `ConsolidatedFact`:

- `predicate` resta `String` (dominio aperto, guidato dai lessici) ma è
  validato in un unico punto: `validate_predicate` + `deserialize_predicate`
  (lower_snake_case, non vuoto). Un predicato malformato sul wire ora fallisce
  la deserializzazione con errore esplicito.
- `subject_entity_id` richiede non-vuoto (`deserialize_subject_entity_id`).
- `normalized_value`/`normalized_date` restano `Option<String>` (dominio
  aperto: valore serializzato e data normalizzata) ma un valore vuoto fallisce
  la deserializzazione (`deserialize_optional_nonempty`, con `default` per
  restare opzionali).
- Il wire è invariato per i valori validi: nessun golden modificato.
- Test aggiunti: `manifest::predicate_validation_tests`
  (`predicate_is_validated_in_one_place`,
  `unknown_predicate_on_the_wire_fails_explicitly`,
  `empty_normalized_fields_fail_the_deserialization`).
- `cargo test -p semantic-core --locked` → 307 passed.
- Non rieseguito: consumer Go (`refactored` `rustexec`), fuori da questo
  workspace.

## Verifica 2026-12-03

`semantic-core/src/numbers.rs` espone `NumericKind` e `NumericForm`, e i
validatori centralizzati di status e recipe esistono. La remediation del
2026-12-03 ha tipizzato anche `TemporalFact.precision` come `DatePrecision`
(`serde(rename_all = "lowercase")`): il wire resta byte-identico, ma un valore
sconosciuto ora fallisce la deserializzazione invece di diventare un ramo
runtime. Restano `String` in
`manifest.rs` per `predicate`, `status`, `normalized_value`, `normalized_date`,
`recipe` e `subject_entity_id`: dominio aperto o chiuso non è ancora deciso per
ognuno, quindi il ticket resta PARTIAL. Nessuna nuova duplicazione di regole è
stata introdotta da questa wave.

## Problema

Le primitive lessicali sono state unificate (`BR-AUDIT-26`, matrice a 11 lingue),
ma i **concetti di dominio** viaggiano ancora come `String` con l'elenco dei
valori ammessi scritto in un commento. Il compilatore non può verificarlo e la
validazione si duplica nei consumer.

Esempi verificati:

```rust
// semantic-core/src/numbers.rs
pub struct NumericFact {
    /// One of `NUMBER`, `PERCENT`, `MONEY`.
    #[serde(rename = "type")]
    pub kind: String,
    ...
    /// `digits`, `words` or `mixed`.
    pub form: Option<String>,
}

// semantic-core/src/manifest.rs
pub struct ConsolidatedFact {
    pub predicate: String,
    pub status: String,
    pub normalized_value: Option<String>,
    pub normalized_date: Option<String>,
}

pub struct FactRepresentation {
    pub candidate_id: String,
    /// `timeline`, `chart`, `fact_card`, ...
    pub recipe: String,
}
```

Un `match` su queste stringhe non è esaustivo: un valore nuovo non produce un
errore di compilazione, produce un ramo non gestito a runtime. `normalized_value`
come `String` perde l'unità e la valuta, che è esattamente ciò che rende
incomparabili due importi in valute diverse.

## Cosa serve per risolverlo

1. Censire i campi che sono enumerazioni implicite: `kind`, `form`, `predicate`,
   `status`, `recipe`, più i campi `unit`/`currency`/`period` se presenti nei
   contratti Go-Rust.
2. Introdurre enum Rust con `serde(rename = "...")` per mantenere il wire
   **byte-identico**: nessun golden riscritto, nessun consumer Go modificato.
3. Dove il valore è realmente aperto (predicate libero), tenere la stringa ma
   validarla in un unico punto, non in ogni consumer.
4. Rappresentare il valore numerico con unità esplicita quando serve il
   confronto (grafici, metriche): un tipo che porta valore + unità + periodo,
   invece di `Option<String>`.
5. Aggiungere un test che un valore sconosciuto sul wire produca un errore di
   deserializzazione esplicito, non un `status` silenzioso.

## Acceptance

- [ ] ogni campo con "One of …" nel commento è un enum oppure ha un validatore unico
- [ ] il wire resta byte-identico: golden v3/v4 invariati
- [ ] il consumer Go compila e i test `rustexec` passano senza modifiche
- [ ] esiste un test per il valore sconosciuto, con errore esplicito
- [ ] nessuna nuova dipendenza

## Aggiornamento 2026-12-24

Decisione sui campi aperti di `ConsolidatedFact`:

- `predicate` resta `String` (dominio aperto, guidato dai lessici) ma è
  validato in un unico punto: `validate_predicate` + `deserialize_predicate`
  (lower_snake_case, non vuoto). Un predicato malformato sul wire ora fallisce
  la deserializzazione con errore esplicito.
- `subject_entity_id` richiede non-vuoto (`deserialize_subject_entity_id`).
- `normalized_value`/`normalized_date` restano `Option<String>` (dominio
  aperto: valore serializzato e data normalizzata) ma un valore vuoto fallisce
  la deserializzazione (`deserialize_optional_nonempty`, con `default` per
  restare opzionali).
- Il wire è invariato per i valori validi: nessun golden modificato.
- Test aggiunti: `manifest::predicate_validation_tests`
  (`predicate_is_validated_in_one_place`,
  `unknown_predicate_on_the_wire_fails_explicitly`,
  `empty_normalized_fields_fail_the_deserialization`).
- `cargo test -p semantic-core --locked` → 307 passed.
- Non rieseguito: consumer Go (`refactored` `rustexec`), fuori da questo
  workspace.

## Verifica

```sh
cd BrainRust
cargo test -p semantic-core --locked
cargo test -p semantic-engine --locked manifest
cd ../refactored
go test ./internal/platform/media/rustexec -count=1
```

## Non duplica

`BR-AUDIT-26` ha unificato le primitive lessicali (`tokenize`, `word_count`,
`split_sentences`, `is_acronym`); qui si tratta dei tipi di dominio nei
contratti, che restano stringhe.
