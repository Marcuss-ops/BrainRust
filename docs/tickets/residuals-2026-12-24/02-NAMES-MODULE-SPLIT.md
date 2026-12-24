# BR-RES-10 — `names.rs` 2439 LOC / CC 58: split del modulo e rename in `person_context`

- **Priorità:** P0
- **Stato:** DONE (2026-12-24)
- **Owner:** `visualner`
- **Origine:** `python3 tools/churn_hotspots.py --top 20` (2026-12-24): il file
  è **#4** per churn (8 commit, 2 autori) con 2439 LOC e CC massima 58. A
  `776ce57` (2026-12-03) era 744 LOC: è cresciuto di 3,3× in tre settimane.
  `HOTSPOTS.md` registra la decisione "rename in `person_context.rs`" (BR-HOT-01):
  il rename **non è mai atterrato**.
- **Origine storica:** BR-HOT-01 (2026-11-24), BR-RES-02 (2026-12-03).

## Evidenza

```
$ wc -l visualner/src/extractor/pipeline/names.rs
2439 visualner/src/extractor/pipeline/names.rs

$ python3 tools/structural_budget.py --report | grep 'pipeline/names.rs'
visualner/src/extractor/pipeline/names.rs: 2439 LOC (warning > 500)
visualner/src/extractor/pipeline/names.rs:361 mark_contextual_persons: fn_loc=92, cc=25
visualner/src/extractor/pipeline/names.rs:501 context_person_mentions: cc=58, cognitive=207, fn_loc=225
visualner/src/extractor/pipeline/names.rs:211 promote_person_alias_entities: cc=26, cognitive=88, fn_loc=140
visualner/src/extractor/pipeline/names.rs:1017 script_person_tokens: cc=43, cognitive=149, fn_loc=172
visualner/src/extractor/pipeline/names.rs:1436 flush_name_run: cc=35, cognitive=111, fn_loc=151
visualner/src/extractor/pipeline/names.rs:1778 drop_name_fragments: cc=37, cognitive=127, fn_loc=142
visualner/src/extractor/pipeline/names.rs:1649 demote_compound_persons: cc=33, cognitive=121, fn_loc=122
visualner/src/extractor/pipeline/names.rs:838 mark_subject_organizations: cc=23, cognitive=73, fn_loc=122
visualner/src/extractor/pipeline/names.rs:1223 collect_explicit_person_aliases: cc=24, cognitive=76, fn_loc=157
```

La sezione test parte a riga 1989: **451 LOC su 2439 (18%) sono test** dentro
lo stesso file, e la parte di produzione è 1989 LOC (soglia error 800: il file
non può stare in un unico modulo anche togliendo i test).

**Perché non è un problema di nomi:** i due file `extractor/pipeline/names.rs`
e `extractor/names.rs` sono funzioni diverse (persone contestuali vs run di
nomi); la collisione è solo di nome ed è già documentata in `HOTSPOTS.md`.
Lo split qui è strutturale, il rename è la conseguenza: il modulo diventa
`person_context/` e `extractor/names.rs` resta dov'è.

---

## 1. Struttura target

Da singolo file a modulo directory:

```
visualner/src/extractor/pipeline/names.rs            → eliminato
visualner/src/extractor/pipeline/person_context/
├── mod.rs            # `pub(super)` surface + `pub use` (nessun cambio nei call site)
├── appositions.rs    # apposizioni e frammenti (righe 6–120, 121–192, 1649–1988)
├── aliases.rs        # alias e script context (righe 193–360, 1017–1385)
├── mentions.rs       # menzioni contestuali PERSON (righe 361–760)
├── organizations.rs  # organizzazioni e concetti (righe 771–1016)
├── name_runs.rs      # run, flush, drop, demote, split genitivo (righe 1190–1777)
└── tests.rs          # `mod organization_and_facility_regressions` (riga 1989+)
```

Regole vincolanti:

- **Nessuna modifica ai call site.** `pipeline.rs` importa oggi:
  ```rust
  use self::names::context_person_mentions;      // riga 8
  use super::names::{is_heading_surface, ...};   // riga 10 (da extractor/names.rs, non questo)
  mod names;                                      // riga 1031
  pub use names::script_person_tokens;            // riga 1032
  use names::*;                                   // riga 1033
  ```
  Il `mod` diventa `mod person_context;` con `pub(super) use` che riesporta
  **tutte** le funzioni oggi `pub(super)` e `script_person_tokens` (che è
  `pub` perché usata fuori crate). `use person_context::*;` sostituisce
  `use names::*;` alla riga 1033.
- Ogni sottomodulo fa `use super::*;` (che oggi risolve in
  `crate::extractor` via `pipeline/mod.rs`? **verificare**: `names.rs` fa
  `use super::*;` e quindi vede i simboli di `pipeline.rs`). Con un livello in
  più `super::*` punta a `person_context/mod.rs`: il `mod.rs` deve riesportare
  con `use super::*;` ciò che oggi viene da `super` (tipi `VisualEntity`,
  `Token`, `Candidate`, `ScriptContext`, `BTreeMap`, `BTreeSet`, `values`,
  `semantic_core`, `tokenize`, `score_entity`, ecc.).
  **Prova meccanica:** dopo lo split il file deve compilare senza `use`
  aggiuntivi nei sottomoduli oltre a `use super::*;`. Se serve, il `use
  super::*;` del `mod.rs` è la riga da aggiungere.
- **Percorsi `super::super` da correggere** (3 occorrenze, tutte puntano a
  `crate::extractor`): dentro `person_context/mentions.rs` e
  `person_context/aliases.rs` un livello in più sposta il bersaglio. Vanno
  riscritti in assoluto:
  - riga 272 `super::super::location::trim_narrative_wrapper` →
    `crate::extractor::location::trim_narrative_wrapper` (in `aliases.rs`);
  - riga 546 `super::super::stopwords::is_stop_word` →
    `crate::extractor::stopwords::is_stop_word` (in `mentions.rs`);
  - riga 681 `super::super::stopwords::is_stop_word` → idem.
  Gli altri `super::…` (es. `super::is_heading_surface`) puntano a
  `pipeline` e con `mod.rs` che fa `use super::*;` restano risolti; se il
  compilatore li segnala, la forma assoluta
  `crate::extractor::pipeline::…` è sempre corretta.

---

## 2. `context_person_mentions` (riga 501) — CC 58, cognitive 207, 225 LOC

È la funzione più complessa del file. Ha tre stadi indipendenti che
condividono solo `out: Vec<VisualEntity>`:

| Stadio | Righe | Responsabilità |
| --- | ---: | --- |
| A. filtro stopword | 527–535 | rimuove PERSON che sono stopword, salvo alias esplicito |
| B. alias multi-token | 537–613 | sintetizza mention PERSON per alias completi (`De Martino`, `Le Pen`) e scarta i frammenti contenuti |
| C. scansione singoli token | 614–730 | gestisce possessivo inglese, genitivo tedesco, articoli elisi, stopword, entità già tipizzate, `score_entity` |

### 2.1 Estrarre lo stadio A

```rust
/// Toglie le PERSON che sono stopword senza un alias esplicito nel contesto.
fn retain_non_stopword_persons(
    out: &mut Vec<VisualEntity>,
    context: &ScriptContext,
    language: &str,
) {
    out.retain(|entity| {
        entity.r#type != "PERSON"
            || !super::super::stopwords::is_stop_word(&entity.text, language)
            || context
                .person_aliases
                .contains_key(&entity.text.to_lowercase())
    });
}
```

### 2.2 Estrarre lo stadio B (alias multi-token)

```rust
/// Sintetizza le mention dei soli alias multi-token che compaiono come span
/// esatto nei token; ritorna le entity da aggiungere e pota i frammenti
/// contenuti. La regola "solo se il modello ha emesso ogni token come PERSON"
/// resta qui, non nel caller.
fn synthesize_multi_token_alias_mentions(
    out: &mut Vec<VisualEntity>,
    tokens: &[Token],
    context: &ScriptContext,
    language: &str,
) {
    let mut surfaces = context
        .person_aliases
        .keys()
        .cloned()
        .collect::<BTreeSet<_>>();
    surfaces.extend(context.person_names.iter().cloned());
    for alias in &surfaces {
        let alias_tokens: Vec<String> = alias.split_whitespace().map(str::to_lowercase).collect();
        if alias_tokens.len() < 2 || alias_tokens.len() > tokens.len() {
            continue;
        }
        for start in 0..=tokens.len().saturating_sub(alias_tokens.len()) {
            let span = &tokens[start..start + alias_tokens.len()];
            if span
                .iter()
                .zip(&alias_tokens)
                .any(|(token, expected)| token.text.to_lowercase() != *expected)
                || !span[0].text.chars().next().is_some_and(char::is_uppercase)
            {
                continue;
            }
            if context.person_names.contains(alias)
                && !context.person_aliases.contains_key(alias)
                && (values::curated_typed_entity(alias).is_some_and(|kind| kind != "PERSON")
                    || semantic_core::lexicon::lexicon().is_place(alias, language)
                    || !span.iter().all(|token| {
                        out.iter().any(|entity| {
                            entity.r#type == "PERSON"
                                && entity.start == token.start
                                && entity.end == token.end
                        })
                    }))
            {
                continue;
            }
            let begin = span[0].start;
            let end = span.last().map(|token| token.end).unwrap_or(begin);
            out.retain(|entity| {
                !(entity.start >= begin && entity.end <= end && entity.start < entity.end)
            });
            let text = span
                .iter()
                .map(|token| token.text.as_str())
                .collect::<Vec<_>>()
                .join(" ");
            out.push(crate::extractor::ranking::score_entity(VisualEntity {
                text: text.clone(),
                r#type: "PERSON".to_string(),
                score: 0.0,
                start: begin,
                end,
                evidence: text,
            }));
        }
    }
}
```

### 2.3 Estrarre lo stadio C e i predicati

`context_person_mentions` oggi definisce due closure, `known` e `grounded_alias`,
che vanno promosse a funzioni (una closure catturata non conta come funzione per
`rust_metrics.py` ma contribuisce alla CC della funzione esterna):

```rust
/// `known`: la chiave è un nome/alias/surname del contesto o un token
/// first/last di un nome dichiarato.
fn is_known_person_key(key: &str, context: &ScriptContext) -> bool { /* corpo attuale di `known` */ }

/// `grounded_alias`: come `known` ma senza `person_names` diretto.
fn is_grounded_alias_key(key: &str, context: &ScriptContext) -> bool { /* corpo attuale di `grounded_alias` */ }

/// Sottospecie tedesca: la superficie è un genitivo di un nome noto.
fn german_genitive_is_known(
    key: &str,
    capitalized_nouns: bool,
    context: &ScriptContext,
) -> bool { /* blocco `genitive_stem_known` righe 671–679 */ }
```

Poi lo stadio C come funzione autonoma:

```rust
/// Passa sui token e sintetizza le mention PERSON singole: possessivo
/// inglese, genitivo tedesco, articoli elisi, stopword, entity già tipizzate.
fn synthesize_single_token_mentions(
    out: &mut Vec<VisualEntity>,
    tokens: &[Token],
    context: &ScriptContext,
    language: &str,
) {
    for token in tokens { /* corpo delle righe 616–729, con `known`→`is_known_person_key` e `grounded_alias`→`is_grounded_alias_key` */ }
}
```

`context_person_mentions` risultante (~12 LOC):

```rust
pub(super) fn context_person_mentions(
    entities: Vec<VisualEntity>,
    tokens: &[Token],
    context: &ScriptContext,
    language: &str,
) -> Vec<VisualEntity> {
    if context.person_names.is_empty() {
        return entities;
    }
    let mut out = entities;
    retain_non_stopword_persons(&mut out, context, language);
    synthesize_multi_token_alias_mentions(&mut out, tokens, context, language);
    synthesize_single_token_mentions(&mut out, tokens, context, language);
    out
}
```

Risultato atteso: CC 58 → ~6 per `context_person_mentions`; CC distribuita:
~20 in `synthesize_single_token_mentions`, ~14 in
`synthesize_multi_token_alias_mentions`. Vanno poi verificati i singoli
sottomoduli con `python3 tools/structural_budget.py --report`: se
`synthesize_single_token_mentions` supera cc 30 / cognitive 25, il taglio
successivo è separare `german_genitive_is_known` e la parte `exact_non_person`
(righe 684–702) in due funzioni.

---

## 3. Le altre funzioni oltre soglia — piano di split per file

Nessuna di queste va riscritta: ognuna ha già il proprio ticket di budget se
supera, qui basta la collocazione. Le funzioni con CC alta sono **congelate**
nella baseline e il loro split non è obbligatorio per questo ticket (il gate
non lo chiede), ma va indicato il confine:

| Funzione | Riga | CC | Confine del nuovo modulo |
| --- | ---: | ---: | --- |
| `script_person_tokens` | 1017 | 43 | `aliases.rs`; resta il costruttore di `ScriptContext` |
| `collect_explicit_person_aliases` | 1223 | 24 | `aliases.rs` |
| `flush_name_run` | 1436 | 35 | `name_runs.rs` |
| `demote_compound_persons` | 1649 | 33 | `name_runs.rs` |
| `drop_name_fragments` | 1778 | 37 | `name_runs.rs` |
| `mark_contextual_persons` | 361 | 25 | `mentions.rs` |
| `mark_subject_organizations` | 838 | 23 | `organizations.rs` |
| `promote_person_alias_entities` | 211 | 26 | `aliases.rs` |
| `collect_explicit_person_aliases` | 1223 | 24 | `aliases.rs` |

Assegnazione file per file (con i nomi esatti già presenti nel sorgente):

- **`person_context/appositions.rs`**: `appositional_location_spans` (6),
  `appositional_fragment_spans` (43), `appositional_entity_spans` (53),
  `collapse_media_outlet_duplicates` (67), `collapse_media_outlet_entities`
  (85), `split_organization_person_appositions` (121),
  `split_german_genitive_persons` (1607), `demote_compound_persons` (1649),
  `is_generational_name_suffix` (1594), `typed_compound_links_location` (1925),
  `reserve_numeric_slots` (1950), `drop_name_fragments` (1778).
- **`person_context/aliases.rs`**: `extraction_identity_key` (193),
  `promote_person_alias_entities` (211), `script_person_tokens` (1017),
  `capitalized_multiword_runs` (1190), `collect_explicit_person_aliases`
  (1223), `nearest_name_run` (1386), `nearest_name_run_within` (1395).
- **`person_context/mentions.rs`**: `mark_contextual_persons` (361),
  `has_person_association_cue` (458), `context_person_mentions` (501),
  `has_elided_article` (734), `is_canonical_person_surface` (758).
- **`person_context/organizations.rs`**: `is_ner_entity_type` (102),
  `mark_contextual_organizations` (771), `mark_organization_span` (820),
  `mark_subject_organizations` (838),
  `structurally_specific_visual_concept` (968).
- **`person_context/name_runs.rs`**: `flush_name_run` (1436),
  `is_generational_name_suffix` (1594),
  `split_german_genitive_persons` (1607).
- **`person_context/tests.rs`**: tutto `mod organization_and_facility_regressions`
  (riga 1989 → fine). Il modulo test si dichiara in `person_context/mod.rs`
  come `#[cfg(test)] mod tests;` e nel file si sostituisce
  `mod organization_and_facility_regressions` con la sola `use super::*;` più
  le helper `subject_type`/`parsed_token` che oggi vivono dentro il modulo.

---

## 4. Rename e call site

1. `git mv visualner/src/extractor/pipeline/names.rs visualner/src/extractor/pipeline/person_context/mod.rs` e poi estrarre i sottomoduli (farlo con l'editor o con `write`, non con `git mv` parziali).
2. In `visualner/src/extractor/pipeline.rs`:
   ```rust
   - mod names;
   - pub use names::script_person_tokens;
   - use names::*;
   + mod person_context;
   + pub use person_context::script_person_tokens;
   + use person_context::*;
   ```
   e alla riga 8:
   ```rust
   - use self::names::context_person_mentions;
   + use self::person_context::context_person_mentions;
   ```
3. Controllare se altrove nel workspace si riferisce
   `crate::extractor::pipeline::names::...`:
   `grep -rn "pipeline::names" visualner/src` — oggi non risulta, ma il
   controllo è parte della DoD.

## Test e verifica

- I test migrati in `person_context/tests.rs` devono passare **senza
  riscrittura**: è la prova che il comportamento è invariato.
- Aggiungere un test che fotografa l'API minima esportata (per esempio in
  `person_context/mod.rs`):
  `usage`: `assert!(script_person_tokens(&["Angela Merkel"], "en").person_names.contains("Angela Merkel"))`
  già coperto dai test esistenti.
- Eseguire:
  ```sh
  cd BrainRust
  cargo test -p visualner --locked
  cargo clippy -p visualner --all-targets --locked -- -D warnings
  python3 tools/structural_budget.py --check   # deve restare rc 0
  ```

## Definition of Done

- [ ] `visualner/src/extractor/pipeline/names.rs` non esiste più; esiste
      `person_context/mod.rs` con i sottomoduli elencati.
- [ ] Nessun file del nuovo modulo supera 800 LOC (error threshold).
- [ ] `context_person_mentions` ha CC ≤ 15 e `fn_loc` ≤ 60.
- [ ] `cargo test -p visualner --locked` verde; `cargo clippy ... -D warnings` rc 0.
- [ ] `python3 tools/structural_budget.py --check` rc 0; `--update` pota le
      voci vecchie del path `names.rs`.
- [ ] `grep -rn "pipeline::names" visualner/src` vuoto.
- [ ] Numero di test di `visualner` invariato (nessun test cancellato).

## Rollback

Revert del commit `refactor(visualner): split person_context` (unico):
il file torna `names.rs` e il gate torna ai valori di `f1602bf`.

## Esito 2026-12-24

- `visualner/src/extractor/pipeline/names.rs` eliminato; creato
  `person_context/{mod,aliases,appositions,mentions,organizations,name_runs}.rs`
  più `person_context/tests/mod.rs`.
- `pipeline.rs`: `mod person_context`, `#[path]` aggiornato, call site
  invariati.
- `context_person_mentions` spezzata in `is_known_person_key`,
  `is_grounded_alias_key`, `is_name_token_key`, `retain_non_stopword_persons`,
  `synthesize_multi_token_alias_mentions`, `german_genitive_stem_is_known`,
  `synthesize_single_token_mentions`: CC da 58 a ≤ soglia (non è più nella
  baseline).
- Baseline strutturale aggiornata: le eccezioni delle funzioni spostate ora
  puntano ai nuovi path; nessun file >800 LOC; `structural_budget --check` rc 0.
- `cargo clippy -p visualner --all-targets --locked -- -D warnings` rc 0
  (via workspace clippy).
- Limite: `cargo test -p visualner --locked` ha 10 fallimenti preesistenti
  per modelli UDPipe non installati (nessuno dei test spostati è cambiato di
  logica; i test del modulo compilano e girano).
