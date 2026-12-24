# BR-RES-11 — SSOT unità→tipo: due tabelle hardcoded in drift con `lexicon/scale_words.json`

- **Priorità:** P1
- **Stato:** DONE (2026-12-24)
- **Owner:** `semantic-core` (modello), `visualner` (consumatori)
- **Origine:** analisi 2026-12-24. Duplicazione di conoscenza (non clone
  strutturale): la stessa regola "unità → tipo semantico" è scritta in tre
  posti e il drift è già osservabile.
- **Non duplica:** BR-RES-06 (primitive obsession nei contratti) — qui si
  unifica la **fonte** della conoscenza, non il tipo del campo sul wire.

## Evidenza

La stessa decisione (`unit word → tipo`) esiste in tre punti:

| Posto | Come | Contenuto |
| --- | --- | --- |
| `lexicon/scale_words.json` | SSOT dichiarata | `currency_words` (4), `percentage_words` (16), `unit_words` (~30) |
| `visualner/src/extractor/values.rs:45` | array hardcoded | 20 valute: `dollar, dollars, dollaro, dollari, dólar, dólares, dolares, euro, euros, pound, pounds, libra, libras, yen, yenes, iene, usd, eur, gbp, jpy` |
| `visualner/src/spellout/quantity.rs:5` | array hardcoded | ~50 suffissi con tipo: `percent|per cent|per cento|pour cent|por cento|percento|prozent|процентов|процента|процент` → PERCENT; `dollars|dollar|euros|euro|pounds|pound|yen|рублей|рубля|million|billion|trillion` → MONEY; `years|year|days|day|...` → TIME; `...` → NUMBER |

**Drift già attivo** (dimostrazione fattuale):

- `рублей`/`рубля` → `MONEY` in `spellout/quantity.rs:24-25`, **assenti** da
  `values.rs:45` e da `scale_words.json.currency_words` (che ha solo
  `dollars,euros,pounds,yen`). Un "50 рублей" scritto a parole è MONEY, lo
  stesso numero in cifre no.
- `libra`, `libras`, `dólar`, `dólares`, `usd`, `eur`, `gbp`, `jpy` esistono
  solo in `values.rs:45`: a parole (`"50 dollari"`) il percorso spellout non
  li conosce.
- `scale_words.json.percentage_words` include `"persen"`, `"procenty"`,
  `"procentów"`; la tabella spellout li ha in parte (`prozent`, `procent` non
  ci sono), quindi due percorsi danno tipi diversi per la stessa lingua.
- `has_word_boundary` in `values.rs:568` e il controllo
  `!next.is_alphanumeric()` in `spellout/quantity.rs:57-62` sono **la stessa
  funzione** duplicata (e una terza copia in `semantic-core/src/chart_cues.rs:364`).

Conseguenza: `classify_value_type` (valori in cifre) e `quantity_suffix`
(valori a parole) non possono essere resi equivalenti senza toccare tre file.

---

## 1. Modello: tipo + tabella in `semantic-core`

### 1.1 `semantic-core/src/lexicon/vocabulary.rs`

Aggiungere il tipo di dominio e il campo a `ScaleWords` (riga 93):

```rust
/// Tipo di una quantità desunta dal suffisso di unità. È il sottoinsieme
/// chiuso dei tipi che oggi viaggiano come stringa nei candidati di
/// `visualner`; `as_wire` mantiene il valore sul wire identico a oggi.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
pub enum QuantityKind {
    #[serde(rename = "NUMBER")]
    Number,
    #[serde(rename = "PERCENT")]
    Percent,
    #[serde(rename = "MONEY")]
    Money,
    #[serde(rename = "TIME")]
    Time,
}

impl QuantityKind {
    pub fn as_wire(self) -> &'static str {
        match self {
            Self::Number => "NUMBER",
            Self::Percent => "PERCENT",
            Self::Money => "MONEY",
            Self::Time => "TIME",
        }
    }
}

/// Una voce della tabella "suffisso → tipo", ordinata in JSON dal più
/// specifico al più generico (l'ordine è il contratto di matching).
#[derive(Debug, Clone, Deserialize)]
pub struct QuantitySuffix {
    pub suffix: String,
    pub kind: QuantityKind,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct ScaleWords {
    pub words: Vec<String>,
    pub english_scale_words: Vec<String>,
    pub unit_words: Vec<String>,
    #[serde(default)]
    pub percentage_words: Vec<String>,
    pub currency_words: Vec<String>,
    #[serde(default)]
    pub measurement_units: Vec<String>,
    /// Suffissi di unità per i numeri scritti a parole (es. "per cent" →
    /// PERCENT, "years" → TIME). Sostituisce la tabella hardcoded in
    /// `visualner/src/spellout/quantity.rs`.
    #[serde(default)]
    pub quantity_suffixes: Vec<QuantitySuffix>,
}
```

### 1.2 `semantic-core/src/lexicon/vocabulary.rs` — la funzione unica

```rust
impl ScaleWords {
    /// Classifica la coda di un numero a parole. Unico proprietario della
    /// regola: nessun consumer tiene più la propria tabella.
    /// Ritorna (suffisso, tipo) del primo match con boundary non alfanumerico.
    pub fn quantity_suffix(&self, tail_lower: &str) -> Option<(&str, QuantityKind)> {
        self.quantity_suffixes.iter().find_map(|entry| {
            tail_lower.starts_with(entry.suffix.as_str())
                && !tail_lower
                    .chars()
                    .nth(entry.suffix.chars().count())
                    .is_some_and(char::is_alphanumeric)
                .then_some((entry.suffix.as_str(), entry.kind))
        })
    }

    /// Boundary condiviso (era `has_word_boundary` in values.rs e il
    /// controllo inline in spellout). Tre copie diventano una.
    pub fn has_word_boundary(text: &str, end: usize) -> bool {
        text.get(end..)
            .and_then(|tail| tail.chars().next())
            .is_none_or(|next| !next.is_alphanumeric())
    }

    /// Unità di misura fisica (km, °C…): già in `measurement_units`.
    pub fn measurement_unit(&self, tail_lower: &str) -> Option<&str> {
        self.measurement_units
            .iter()
            .find(|unit| {
                tail_lower.starts_with(unit.as_str())
                    && Self::has_word_boundary(tail_lower, unit.len())
            })
            .map(String::as_str)
    }
}
```

Nota di fedeltà del boundary: `spellout/quantity.rs` usava
`chars().nth(suffix.chars().count()).is_none_or(|next| !next.is_alphanumeric())`,
cioè **esattamente** `has_word_boundary` (su `tail` lowercased). La funzione
`has_word_boundary` di `values.rs` fa `.map(..).unwrap_or(true)`: stessa
semantica. La generalizzazione non cambia nessun esito.

### 1.3 `lexicon/scale_words.json` — migrare la tabella

Aggiungere la chiave (ordine = contratto) con **tutte** le voci oggi in
`spellout/quantity.rs` più le valute che esistono solo in `values.rs:45`:

```json
  "quantity_suffixes": [
    { "suffix": "percent", "kind": "PERCENT" },
    { "suffix": "per cent", "kind": "PERCENT" },
    { "suffix": "per cento", "kind": "PERCENT" },
    { "suffix": "pour cent", "kind": "PERCENT" },
    { "suffix": "por cento", "kind": "PERCENT" },
    { "suffix": "percento", "kind": "PERCENT" },
    { "suffix": "prozent", "kind": "PERCENT" },
    { "suffix": "procent", "kind": "PERCENT" },
    { "suffix": "procenty", "kind": "PERCENT" },
    { "suffix": "procentów", "kind": "PERCENT" },
    { "suffix": "процентов", "kind": "PERCENT" },
    { "suffix": "процента", "kind": "PERCENT" },
    { "suffix": "процент", "kind": "PERCENT" },
    { "suffix": "persen", "kind": "PERCENT" },
    { "suffix": "dollars", "kind": "MONEY" },
    { "suffix": "dollar", "kind": "MONEY" },
    { "suffix": "dollaro", "kind": "MONEY" },
    { "suffix": "dollari", "kind": "MONEY" },
    { "suffix": "dólar", "kind": "MONEY" },
    { "suffix": "dólares", "kind": "MONEY" },
    { "suffix": "dolares", "kind": "MONEY" },
    { "suffix": "euros", "kind": "MONEY" },
    { "suffix": "euro", "kind": "MONEY" },
    { "suffix": "pounds", "kind": "MONEY" },
    { "suffix": "pound", "kind": "MONEY" },
    { "suffix": "libra", "kind": "MONEY" },
    { "suffix": "libras", "kind": "MONEY" },
    { "suffix": "yen", "kind": "MONEY" },
    { "suffix": "yenes", "kind": "MONEY" },
    { "suffix": "iene", "kind": "MONEY" },
    { "suffix": "рублей", "kind": "MONEY" },
    { "suffix": "рубля", "kind": "MONEY" },
    { "suffix": "usd", "kind": "MONEY" },
    { "suffix": "eur", "kind": "MONEY" },
    { "suffix": "gbp", "kind": "MONEY" },
    { "suffix": "jpy", "kind": "MONEY" },
    { "suffix": "million", "kind": "MONEY" },
    { "suffix": "billion", "kind": "MONEY" },
    { "suffix": "trillion", "kind": "MONEY" },
    { "suffix": "mille", "kind": "NUMBER" },
    { "suffix": "milioni", "kind": "NUMBER" },
    { "suffix": "millions", "kind": "NUMBER" },
    { "suffix": "orders", "kind": "NUMBER" },
    { "suffix": "people", "kind": "NUMBER" },
    { "suffix": "years", "kind": "TIME" },
    { "suffix": "year", "kind": "TIME" },
    { "suffix": "days", "kind": "TIME" },
    { "suffix": "day", "kind": "TIME" },
    { "suffix": "hours", "kind": "TIME" },
    { "suffix": "hour", "kind": "TIME" },
    { "suffix": "minutes", "kind": "TIME" },
    { "suffix": "minute", "kind": "TIME" },
    { "suffix": "votes", "kind": "NUMBER" },
    { "suffix": "ordini", "kind": "NUMBER" },
    { "suffix": "persone", "kind": "NUMBER" },
    { "suffix": "ans", "kind": "NUMBER" },
    { "suffix": "jahre", "kind": "NUMBER" },
    { "suffix": "bestellungen", "kind": "NUMBER" },
    { "suffix": "años", "kind": "NUMBER" },
    { "suffix": "personas", "kind": "NUMBER" },
    { "suffix": "pessoas", "kind": "NUMBER" },
    { "suffix": "personnes", "kind": "NUMBER" },
    { "suffix": "menschen", "kind": "NUMBER" },
    { "suffix": "mensen", "kind": "NUMBER" },
    { "suffix": "osób", "kind": "NUMBER" },
    { "suffix": "человек", "kind": "NUMBER" },
    { "suffix": "kişi", "kind": "NUMBER" },
    { "suffix": "insan", "kind": "NUMBER" },
    { "suffix": "orang", "kind": "NUMBER" }
  ]
```

La tabella è **dato**, non codice: la migrazione è un copia-incolla
meccanico dall'array Rust. Il campo `currency_words` resta (usato da
`semantic-core/src/chart_cues.rs:318`); non va rimosso.

---

## 2. `visualner/src/spellout/quantity.rs` — consumare la SSOT

La funzione alla riga 3 diventa un thin wrapper (0 costanti di dominio):

```rust
use semantic_core::lexicon::lexicon;
use semantic_core::lexicon::vocabulary::QuantityKind;

pub(super) fn quantity_suffix(source: &str, end: usize) -> Option<(&'static str, &'static str)> {
    let tail = source.get(end..)?.trim_start();
    let lower = tail.to_lowercase();
    lexicon()
        .scale_words
        .quantity_suffix(&lower)
        .map(|(suffix, kind)| (suffix, kind.as_wire()))
}
```

Vincolo di lifetime: `lexicon()` ritorna `&'static Lexicon`, quindi
`&'static str` è corretto. Se il compilatore non riesce a inferire `'static`
sul prestito, la firma di `ScaleWords::quantity_suffix` va scritta come
`pub fn quantity_suffix(&'static self, tail_lower: &str) -> Option<(&'static str, QuantityKind)>`
oppure si restituisce `(String, QuantityKind)` — preferibile la prima, chi
chiama non deve allocare.

Tutta la tabella `let suffixes = [...]` (righe 5–56) e la scansione (57–62)
spariscono. `next_token_is_open_class` resta dove è (usa `language`, non è
duplicazione).

---

## 3. `visualner/src/extractor/values.rs` — consumare la SSOT

### 3.1 Sostituire l'array valute (riga 45)

```rust
-    let currency_words = [
-        "dollar", "dollars", "dollaro", "dollari", "dólar", "dólares", "dolares", "euro", "euros",
-        "pound", "pounds", "libra", "libras", "yen", "yenes", "iene", "usd", "eur", "gbp", "jpy",
-    ];
-    let has_currency_word = text
-        .split(|ch: char| !ch.is_alphanumeric())
-        .map(str::to_lowercase)
-        .any(|word| currency_words.contains(&word.as_str()));
+    let scale = &semantic_core::lexicon::lexicon().scale_words;
+    let has_currency_word = text
+        .split(|ch: char| !ch.is_alphanumeric())
+        .map(str::to_lowercase)
+        .any(|word| {
+            scale.currency_words.iter().any(|w| w == &word)
+                || scale.quantity_suffixes.iter().any(|entry| {
+                    entry.kind == semantic_core::lexicon::vocabulary::QuantityKind::Money
+                        && entry.suffix == word
+                })
+        });
```

Nota: le valute del caso "in cifre" includono ora `libra/libras/dólar/usd/eur/gbp/jpy`
e `рублей`; è il drift che si chiude. Il contratto resta lo stesso: la parola
isola (`split` non alfanumerico) e confrontata in lowercase.

### 3.2 Sostituire `has_word_boundary` (riga 568)

```rust
- fn has_word_boundary(text: &str, end: usize) -> bool { ... }
+ use semantic_core::lexicon::vocabulary::ScaleWords;
+ // call site: `ScaleWords::has_word_boundary(&tail, word.len())`
```

I call site in `quantity_suffix` (righe 356, 361, 366, 381, 392, 400, 404)
usano tutti la stessa funzione: si sostituisce l'import e nessun cambio di
semantica.

### 3.3 Sostituire il blocco unità/percentuali (righe 356–410)

```rust
    let scale = &semantic_core::lexicon::lexicon().scale_words;
    let local_scale = scale
        .words
        .iter()
        .find(|word| tail.starts_with(word.as_str()) && ScaleWords::has_word_boundary(&tail, word.len()));
    let unit = scale
        .unit_words
        .iter()
        .find(|unit| tail.starts_with(unit.as_str()) && ScaleWords::has_word_boundary(&tail, unit.len()));
    let unit = unit.filter(|_| local_scale.is_none());
    let measurement = if unit.is_none() && local_scale.is_none() {
        scale.measurement_unit(&tail)
    } else {
        None
    };
```

E il ramo `MONEY`/`PERCENT` (righe 396–407):

```rust
    if let Some(unit) = unit.filter(|unit| ScaleWords::has_word_boundary(&tail, unit.len())) {
        end = suffix + unit.len();
        let classified = scale
            .quantity_suffix(&unit.to_lowercase())
            .map(|(_, kind)| kind);
        if classified == Some(QuantityKind::Money)
            || scale.currency_words.iter().any(|currency| currency == unit)
        {
            kind = "MONEY";
        } else if classified == Some(QuantityKind::Percent)
            || scale.percentage_words.iter().any(|percentage| percentage == unit)
        {
            kind = "PERCENT";
        }
        // Il ramo `million|billion|trillion` resta invariato.
    }
```

Nota: i tre rami `contains("dollar") || contains("euro") || contains("pound") || == "yen"`
e il `matches!(unit.as_str(), "million" | "billion" | "trillion")` spariscono:
la classificazione arriva dalla tabella. I tre milioni/miliardi restano un
caso locale perché la valuta dopo la scala è una regola di spanning
(`end += whitespace + currency.len()`), non di tipo.

---

## 4. Test — la prova che la SSOT è davvero unica

### 4.1 Test unitario in `semantic-core`

```rust
#[test]
fn quantity_suffix_table_is_sorted_longest_first_per_prefix() {
    // "per cento" deve vincere su "per" e "per cent" su "per"
    let scale = &lexicon().scale_words;
    assert_eq!(scale.quantity_suffix("per cento dei voti").map(|(_, k)| k), Some(QuantityKind::Percent));
    assert_eq!(scale.quantity_suffix("percento").map(|(_, k)| k), Some(QuantityKind::Percent));
}

#[test]
fn boundary_rejects_word_continuation() {
    let scale = &lexicon().scale_words;
    assert!(scale.quantity_suffix("persons").is_none(), "people/persone non devono mordere persons");
    assert!(scale.quantity_suffix("yearsold").is_none());
}
```

### 4.2 Test di parità fra i due percorsi in `visualner`

```rust
#[test]
fn digits_and_words_agree_on_unit_kind() {
    for (digits, words, expected) in [
        ("50%", "cinquanta per cento", "PERCENT"),
        ("50 euro", "cinquanta euro", "MONEY"),
        ("50 рублей", "пятьдесят рублей", "MONEY"),
        ("20 anni", "venti anni", "TIME"),
    ] {
        assert_eq!(classify_value_type(digits, false, false, false, "it"), expected);
        // lo spellout produce il tipo via la stessa tabella
        let (_, kind) = spellout_quantity_kind(words, "it").expect("kind");
        assert_eq!(kind, expected);
    }
}
```

(Se `classify_value_type` non è visibile dal modulo di test, il test vive in
`values.rs` come gli altri test del modulo.)

### 4.3 Censimento

Aggiungere in CI/verifica:

```sh
grep -rn '"dollar"\|"dollars"\|"percento"\|"рублей"' visualner/src semantic-core/src \
  | grep -v 'scale_words.json'
# deve essere vuoto nei .rs (nessuna lista di valute/suffissi in codice)
```

## Definition of Done

- [ ] `lexicon/scale_words.json` contiene `quantity_suffixes` ed è la sola
      tabella unità→tipo del workspace.
- [ ] `spellout/quantity.rs` non contiene più l'array `suffixes`; `values.rs`
      non contiene più `currency_words` né `has_word_boundary`.
- [ ] Il test di parità cifre/parole è verde, incluso `рублей`.
- [ ] `python3 tools/structural_budget.py --check` rc 0;
      `cargo test --workspace --locked` verde;
      `cargo clippy --workspace --all-targets --locked -- -D warnings` rc 0.
- [ ] `python3 lexicon/tools/build_units.py --check` (se legge
      `scale_words.json`) rc 0.

## Verifica

```sh
cd BrainRust
cargo test -p semantic-core --locked quantity
cargo test -p visualner --locked
grep -rn '"dollar"' visualner/src | grep -v test   # vuoto
python3 tools/structural_budget.py --check
```

## Rollback

Revert del commit; la tabella JSON resta se la si lascia additiva
(`#[serde(default)]` rende la chiave ignorabile dai consumer vecchi).

## Esito 2026-12-24

- `semantic-core/src/lexicon/vocabulary.rs`: aggiunti `QuantityKind`,
  `QuantitySuffix`, campo `ScaleWords::quantity_suffixes`, metodi
  `quantity_suffix`/`has_word_boundary`/`measurement_unit`.
- `lexicon/scale_words.json`: nuova chiave `quantity_suffixes` (69 voci,
  ordine di matching preservato), unica SSOT.
- `visualner/src/spellout/quantity.rs`: rimossa la tabella hardcoded;
  delega al lexicon.
- `visualner/src/extractor/values.rs`: rimossi array valute e
  `has_word_boundary` locale; introdotti `has_currency_token`/`unit_kind`
  che leggono il lexicon.
- Test: `quantity_suffix_table_prefers_the_most_specific_entry`,
  `quantity_suffix_boundary_rejects_word_continuation`,
  `digits_and_words_agree_on_unit_kind_via_the_shared_table` verdi.
- `cargo clippy --workspace --all-targets --locked -- -D warnings` rc 0.
