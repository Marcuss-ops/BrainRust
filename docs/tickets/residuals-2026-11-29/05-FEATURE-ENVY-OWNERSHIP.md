# BR-RES-05 — Feature envy: decisioni nel crate sbagliato

- **Priorità:** P1
- **Stato:** PARTIAL (2026-12-03)
- **Owner:** `overlay-compiler`, `semantic-core`, `visualner`, contratto con `RenderingGen`
- **Origine:** audit 2026-11-29 §5 ("Feature Envy — da analizzare a livello di funzione").

## Verifica 2026-12-03

Il caso 1 è chiuso su **entrambi** i rami: il ramo `captioned` rispetta il
valore esplicito (fix BR-RES-05) e il ramo senza caption non applica più il
canvas pin sopra uno stile autore (BR-NEW-03). Test:
`explicit_entity_style_and_caption_font_survive_the_captioned_lane`,
`explicit_entity_style_survives_the_uncaptioned_canvas_pin`. La matrice
responsabilità × crate è versionata e il caso 2 (due `is_acronym`) resta una
policy distinta documentata. Restano PARTIAL il censimento esteso a
`presentation.rs`/`visual_recipes.rs` e la decisione definitiva su chi risolve
tipografia e palette.

## Problema

L'audit ha verificato che non esistono dipendenze cicliche tra gli otto crate,
ma non ha analizzato se una decisione vive nel crate che la possiede. Ci sono
almeno due casi verificati in cui il codice prende una decisione che appartiene
a un altro livello.

**Caso 1 — il planner decide la presentazione della entity card.**
In `overlay-compiler/src/editorial_plan_v2/planner/media.rs` il planner
stampa sull'item:

```rust
item.caption_layout = "below".to_string();
item.caption_font_family = ENTITY_CAPTION_FONT.to_string();   // "playfair_display_italic"
item.caption_color = ENTITY_CAPTION_COLOR.to_string();        // "#000000"
item.entity_style_id = ENTITY_STYLE_BELOW.to_string();        // "premium_below_random_v1"
```

La tipografia e il catalogo degli stili sono posseduti da `RenderingGen`
(registro `premiumEntityStyles` + alias). Il planner non solo sceglie, ma
sovrascrive anche un eventuale valore esplicito: nel ramo `captioned` il
`pinned` non viene consultato, mentre nel ramo senza caption sì. Questa
asimmetria spiega perché entity card con stili diversi continuano ad avere lo
stesso aspetto.

**Caso 2 — due policy di acronimo con lo stesso nome.**
`visualner/src/extractor/location.rs` accetta 2..=5 lettere maiuscole,
`semantic-core/src/entity_linker.rs` accetta ≥2. Il caso è già stato chiuso
come contratto esplicito (BR-AUDIT-32/26), ma resta l'esempio del metodo: due
implementazioni dello stesso concetto in crate diversi, distinguibili solo
leggendo il codice.

## Cosa serve per risolverlo

1. Una matrice responsabilità × crate per le decisioni editoriali:
   motion, tipografia, layout, stile entity, palette, timing, attachment.
   Ogni decisione ha un solo owner e gli altri consumano una proiezione.
2. Per il caso 1, decidere esplicitamente dove vive la tipografia della entity
   card:
   - il planner emette solo l'identità semantica e lo stile richiesto;
   - `RenderingGen` risolve font, colore e layout dal proprio registro.
   La decisione va scritta nel contratto, non dedotta dal codice.
3. Correggere la precedenza: un valore esplicito sull'item non viene
   sovrascritto da un default del lane. Se il default deve vincere, il
   contratto lo dichiara e il test lo fissa.
4. Estendere l'analisi a `presentation.rs` (856 LOC) e `visual_recipes.rs`
   (825 LOC), che oggi contengono scelte di tipografia e di ricetta.
5. Usare il churn di [BR-RES-02](02-CHURN-HOTSPOT-RANKING.md) per ordinare gli
   spostamenti: prima i file toccati spesso, non i più grandi.

## Acceptance

- [ ] esiste la matrice responsabilità × crate, versionata, con una sola voce owner per riga
- [ ] nessun crate stampa un valore di presentazione posseduto da un altro senza un contratto che lo dichiari
- [ ] il ramo `captioned` rispetta un `entity_style_id` esplicito oppure lo rifiuta con errore, non lo sovrascrive in silenzio
- [ ] almeno un test per il caso 1 che fallisce se il default torna a vincere
- [ ] i due `is_acronym` restano documentati come policy distinte o diventano uno solo, con il test aggiornato

## Verifica

```sh
cd BrainRust
cargo test -p overlay-compiler --locked media
cargo test -p semantic-core --locked entity_linker
```

## Non duplica

BR-AUDIT-32 ha chiuso l'allocazione e la divergenza degli acronimi come
contratto; qui la domanda è di ownership delle decisioni editoriali, che nessun
ticket copre.
