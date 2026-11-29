# Matrice di equivalenza delle primitive (BR-AUDIT-26)

**Stato:** versionata in questo file e nel test
`semantic-core/tests/primitive_matrix.rs`.
**Input:** 11 profili linguistici (`it, en, de, fr, es, pt, pl, ru, id, ja, zh`)
con punteggiatura, cifre, date, apostrofo e scritture non latine.

## Esito per primitiva

| Primitive | Copie censite | Classificazione | Azione |
| --- | --- | --- | --- |
| `word_count` | 4: `semantic-core/src/sentences.rs`, `semantic-core/src/phrase_impact/scoring.rs`, `overlay-compiler/.../projection.rs`, `overlay-compiler/.../planner/media.rs` | **Identiche** (`split_whitespace().count()`) | Rimosse. Unico owner: `semantic_core::text::word_count`; i moduli la ri-esportano, non la reimplementano. |
| `split_sentences` | 3 siti: `semantic-core/src/sentences.rs` (implementazione), `semantic-core/src/phrase_impact/sentences.rs` (adapter), `semantic-engine/src/protocol.rs` (handler NDJSON) | **Una sola implementazione**, due proiezioni | Nessuna copia da rimuovere. Il test verifica che l'adapter restituisca gli stessi span. |
| `tokenize` | 4: `semantic-core/src/phrase_select/tokenize.rs`, `semantic-core/src/dates/relative.rs`, `visualner/src/extractor/tokenizer.rs`, `script-qa/src/tokenize.rs` | **Intenzionalmente diverse** | Non unificate: vedi sotto. |
| `is_acronym` | 2: `visualner/src/extractor/location.rs`, `semantic-core/src/entity_linker.rs` | Stessa scansione, **policy diversa** (2..=5 vs ≥2) | Allocazione rimossa in entrambe; la divergenza è documentata e fissata da test su entrambi i lati. |
| `locate_phrase` | 2: `semantic-core/src/phrase_align.rs` (SpeechWord), `overlay-compiler/.../projection.rs` (TimingV2) | **Contratti di input diversi**, stessa normalizzazione dei token | Non fuse: la normalizzazione è già una sola in `semantic_core::text`. |
| `overlaps` | 4: `semantic-core/src/localized_identity.rs`, `semantic-core/src/phrase_select/scoring.rs`, `semantic-engine/src/consolidate/recipes.rs`, `overlay-compiler/.../admission.rs` | Prime tre **identiche** (intervallo semiaperto); la quarta è una policy su item e finestre temporali | Le tre usano `semantic_core::text::ranges_overlap`; la quarta resta locale e documentata. |

## Perché i quattro `tokenize` restano separati

| Implementazione | Contratto | Regola che non si può fondere |
| --- | --- | --- |
| `semantic-core/src/phrase_select/tokenize.rs` | token con `lower`, offset, gruppo di frase | solo alfabetico + segni combinanti; cifre scartate; apostrofo `'`/`’` solo interno |
| `semantic-core/src/dates/relative.rs` | span di token per il parser di date | alfanumerico (le cifre sono il dato); apostrofo ASCII interno |
| `visualner/src/extractor/tokenizer.rs` | token ICU + UDPipe con POS/lemma | segmentazione ICU per lingua; richiede i modelli |
| `script-qa/src/tokenize.rs` | `Vec<String>` minuscole | parità con il contratto Go, nessun offset |

Fonderle per nome cambierebbe gli span (e quindi le citazioni) o la parità Go.
Il test versionato copre le due primitive canoniche e impedisce la
reintroduzione della copia identica di `word_count`.

## Matrice linguistica

| Lingua | Campione | `word_count` | `split_sentences` | Note |
| --- | --- | --- | --- | --- |
| it | “Il ministro ha visitato Milano il 3 marzo 2024. Poi è partito per Roma!” | canonico | 2 frasi | apostrofo, date |
| en | “The minister visited Milan on 3 March 2024. Then he left for Rome!” | canonico | 2 frasi | apostrofo, date |
| de | “Der Minister besuchte Mailand am 3. März 2024. Danach reiste er nach Rom!” | canonico | 2 frasi | maiuscole dei nomi |
| fr | “Le ministre a visité Milan le 3 mars 2024. Puis il est parti pour Rome !” | canonico | 2 frasi | spazio prima di `!` |
| es | “El ministro visitó Milán el 3 de marzo de 2024. Después partió hacia Roma.” | canonico | 2 frasi | accenti |
| pt | “O ministro visitou Milão em 3 de março de 2024. Depois partiu para Roma.” | canonico | 2 frasi | accenti |
| pl | “Minister odwiedził Mediolan 3 marca 2024. Następnie wyjechał do Rzymu.” | canonico | 2 frasi | diacritici |
| ru | “Министр посетил Милан 3 марта 2024 года. Затем он уехал в Рим.” | canonico | 2 frasi | cirillico |
| id | “Menteri mengunjungi Milan pada 3 Maret 2024. Lalu ia berangkat ke Roma.” | canonico | 2 frasi | latino senza maiuscole nei nomi comuni |
| ja | “大臣は2024年3月3日にミラノを訪れた。その後ローマへ出発した。” | canonico | 2 frasi | `。` come terminatore |
| zh | “部长于2024年3月3日访问了米兰。随后他前往罗马。” | canonico | 2 frasi | `。` come terminatore |

## Verifica

```sh
cd BrainRust
cargo test -p semantic-core --test primitive_matrix
cargo test -p semantic-core --lib
cargo test -p overlay-compiler --lib
cargo test -p semantic-engine --lib analysis_equivalence
```

I manifest restano byte-identici: nessuna primitiva condivisa cambia gli span
usati dalla validazione delle citazioni; la suite workspace e il gate Go
`rustexec` sono l'evidenza finale.

## Esito

- `cargo test -p semantic-core --test primitive_matrix`: 5 passed.
- `cargo test -p semantic-core --lib`: 276 passed.
- `cargo test -p overlay-compiler --lib`: 235 passed.
- `cargo test -p semantic-engine --lib`: 215 passed, 5 ignored.
- Il test anti-copia fallisce se ricompare una seconda
  `fn word_count` con `split_whitespace().count()` fuori da
  `semantic-core/src/text.rs`.
