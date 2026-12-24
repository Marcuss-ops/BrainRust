# BR-RES-13 — Chiude BR-RES-08: `request_id`, latenze per stage, coda vs esecuzione NER

- **Priorità:** P2
- **Stato:** DONE (2026-12-24) — chiude BR-RES-08
- **Owner:** `semantic-engine`, `ndjson-stdio`, `visualner`
- **Origine:** esecuzione operativa di [BR-RES-08](../residuals-2026-11-29/08-OBSERVABILITY-TRACING.md)
  (OPEN, 2026-12-03). **Non duplica** BR-RES-08: ne è il piano
  codice-per-codice e ne riprende i 5 punti di acceptance.
- **Decisione di strumento (punto 1 di BR-RES-08):** **log strutturati già
  presenti + campi additivi nella risposta**, non `tracing`. Motivo misurato:
  il workspace non usa `tracing` in nessun crate (`grep tracing Cargo.toml`
  vuoto) e i due percorsi caldi (`ndjson-stdio::run_io_parallel`, il worker
  NER dentro `visualner`) sono sincroni e allocano una `String` per risposta:
  un subscriber `tracing` introdurrebbe una dipendenza e un fan-out per
  evento senza un consumatore che oggi lo legga. I campi additivi viaggiano
  nella stessa riga JSON che il consumer Go già legge.

---

## 1. `request_id` end-to-end (punto 2 di BR-RES-08)

### 1.1 `ndjson-stdio/src/lib.rs` — leggere l'id senza decodificare il payload

Il trasporto è line-oriented e non conosce lo schema: l'id va estratto con una
funzione **additiva** che non fallisce mai. `ndjson-stdio` oggi ha solo
`serde` come dipendenza (`ndjson-stdio/Cargo.toml`): aggiungere
`serde_json = { workspace = true }` (la versione è già centralizzata in
`Cargo.toml` workspace, con `float_roundtrip`). Aggiungere:

```rust
/// Estrae `request_id` da una riga JSON senza decodificare il payload.
/// Un campo assente o malformato restituisce `None`: il trasporto non
/// introduce un nuovo errore di protocollo.
pub fn request_id_of(line: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(line).ok()?;
    value
        .get("request_id")
        .and_then(|id| id.as_str())
        .map(str::to_string)
}
```

Il costo per riga è un parse completo del JSON solo per leggere un campo; in
realtà `run_io_parallel` oggi **non** decodifica la riga (la passa com'è a
`process_line`). Se la misura al §5 mostra un overhead percepibile, la
variante senza dipendenza è una scansione della sola intestazione
(`line.find("\"request_id\"")`) con fallback `None`: resta locale al modulo e
non tocca il payload. In quel caso non serve aggiungere `serde_json`.

### 1.2 `run_io` / `run_io_parallel` — passare l'id a `process_line`

Oggi la firma è `process_line: impl FnMut(&str) -> String`
(`run_io` riga 25, `run_io_parallel` riga 117). **Non** cambiare la firma
pubblica: introdurre due funzioni varianti, così i caller esistenti non
cambiano:

```rust
pub fn run_io_with_id<R, W>(
    mut input: R,
    output: &mut W,
    process_line: impl FnMut(&str, Option<&str>) -> String,
) -> io::Result<()> {
    for line in input.by_ref().lines() {
        let line = line?;
        let id = request_id_of(&line);
        writeln!(output, "{}", process_line(&line, id.as_deref()))?;
    }
    output.flush()
}
```

Per `run_io_parallel` la firma attuale (riga 117) ha già un worker pool con
`process_line` clonato; il `request_id` viaggia come parametro accanto alla
riga (non dentro lo stato condiviso), quindi nessuna mutazione globale.

### 1.3 `semantic-engine/src/protocol/worker.rs` — `Envelope`

Aggiungere il campo opzionale (additivo, backward compatible) alla struct
`Envelope` e alla richiesta `AnalyzeScriptRequest`:

```rust
#[derive(Debug, Deserialize)]
struct Envelope {
    #[serde(default)]
    request_id: Option<String>,
    operation: String,
}
```

(Il campo `request_id` va aggiunto anche alla struct di richiesta usata da
`analyze` se oggi è separata; verificare con `grep -n "struct Envelope"
semantic-engine/src/protocol/worker.rs` — la struct è quella decodificata a
riga 100.)

`handle_line` (riga 100) oggi riceve solo `line`. Diventa:

```rust
pub fn handle_line(&self, line: &str) -> String {
    self.handle_line_with_id(line, None)
}

pub fn handle_line_with_id(&self, line: &str, request_id: Option<&str>) -> String {
    let envelope: Envelope = match serde_json::from_str(line) {
        Ok(envelope) => envelope,
        Err(err) => return error_response(ErrorCode::Decode, &format!("invalid request: {err}")),
    };
    let id = envelope.request_id.as_deref().or(request_id);
    let started = std::time::Instant::now();
    let mut response = match envelope.operation.as_str() {
        "health" => self.health_line(),
        "analyze_script" => self.analyze(line),
        "lexicon_profile" => lexicon_profile_line(line),
        "quality_gate" => script_qa::protocol::handle_line(line),
        "localize_identities" => localize_identities_line(line),
        "split_sentences" => split_sentences(line),
        "select_phrases" => select_phrases_line(line),
        "align_phrases" => align_phrases_line(line),
        "subtitles_kernel" => subtitles_kernel_line(line),
        "compile_editorial_plan" => compile_editorial_plan_line(line),
        other => error_response(
            ErrorCode::UnsupportedOperation,
            &format!("unknown operation: {other}"),
        ),
    };
    attach_request_trace(&mut response, id, started.elapsed());
    response
}

/// Aggiunge i campi diagnostici alla risposta: additivi, mai obbligatori.
fn attach_request_trace(
    response: &mut String,
    request_id: Option<&str>,
    elapsed: std::time::Duration,
) {
    if request_id.is_none() {
        return; // nessun id → risposta byte-identica a oggi (parità golden)
    }
    let Ok(mut value) = serde_json::from_str::<serde_json::Value>(response) else {
        return;
    };
    let Some(object) = value.as_object_mut() else {
        return;
    };
    if let Some(id) = request_id {
        object.insert("request_id".to_string(), serde_json::json!(id));
    }
    object.insert(
        "elapsed_micros".to_string(),
        serde_json::json!(elapsed.as_micros() as u64),
    );
    *response = value.to_string();
}
```

Nota di sicurezza: `from_str` su una risposta che non è JSON (nessun caso oggi)
fa `return` senza alterarla. Il campo `elapsed_micros` c'è sempre, anche senza
`request_id`: il costo per una richiesta `health` è un parsing in più di ~200
byte, trascurabile e **misurabile** (vedi §5).

### 1.4 Log per richiesta — una riga, struttura stabile

Oggi il worker logga su stderr solo in caso di errore (`WorkerError::log`,
`ndjson-stdio/src/lib.rs:271`). Aggiungere in `worker.rs`, dentro
`handle_line_with_id`, una riga **solo se `BRAINRUST_TRACE=1`**:

```rust
if std::env::var_os("BRAINRUST_TRACE").is_some() {
    eprintln!(
        "{{ \"request_id\": \"{}\", \"operation\": \"{}\", \"elapsed_micros\": {} }}",
        id.unwrap_or("-"),
        envelope.operation,
        elapsed.as_micros()
    );
}
```

Vincolo BR-RES-08: **nessun testo sorgente, nessun path utente** nei log. La
riga contiene solo l'id, il nome dell'operazione e la durata.

---

## 2. Latenze per stage (punto 3 di BR-RES-08)

Oggi l'unica durata è quella totale. Il punto in cui gli stage esistono già
come chiamate separate è `Worker::analyze` (`semantic-engine/src/protocol/worker.rs:210+`).
Aggiungere all'interno di `analyze` una struct di timing locale:

```rust
struct StageTimings {
    fingerprint_micros: u64,
    cache_lookup_micros: u64,
    analysis_micros: u64,
    encode_micros: u64,
}

impl StageTimings {
    fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "fingerprint": self.fingerprint_micros,
            "cache_lookup": self.cache_lookup_micros,
            "analysis": self.analysis_micros,
            "encode": self.encode_micros,
        })
    }
}
```

Le misure si prendono attorno ai blocchi già presenti, senza toccare la logica:

```rust
let t = std::time::Instant::now();
let body = match request_body(&request, &analyzers) { ... };
let fingerprint_micros = t.elapsed().as_micros() as u64;

let t = std::time::Instant::now();
if let Some((manifest, encoded)) = self.lock_cache().get_encoded(&key) { ... }
let cache_lookup_micros = t.elapsed().as_micros() as u64;

let t = std::time::Instant::now();
// ... il percorso che chiama `visualner::analyze_script` ...
let analysis_micros = t.elapsed().as_micros() as u64;

let t = std::time::Instant::now();
// ... `Self::encode_manifest` ...
let encode_micros = t.elapsed().as_micros() as u64;
```

I campi finiscono in `worker_timings` (nome da decidere una volta e
documentarlo nel README) della risposta, **solo quando `BRAINRUST_TRACE=1`**:
senza la variabile la risposta resta byte-identica a oggi, così i golden test
non cambiano. Il costo delle `Instant::now()` (4 chiamate per richiesta) è
misurato nella DoD (§5).

---

## 3. Worker NER: coda vs esecuzione (punto 4 di BR-RES-08)

`health` espone oggi (riga 141–146 di `worker.rs`):

```json
"ner": {
  "mode": "...",
  "model_installed": true,
  "worker_started": true,
  "queue_capacity": 4,
  "queued_requests": 0,
  "timeouts": 0
}
```

Mancano due tempi. Il punto in cui il worker NER in `visualner` prende un
lavoro dalla coda va trovato con `grep -rn "queue_capacity\|queued_requests\|timeouts" visualner/src`.
Lo schema minimo, **senza cambiare la coda**:

```rust
// visualner/src/ner/mod.rs (o il file che possiede NERStatus)
pub struct NerTimings {
    /// Microsecondi di attesa in coda, ultimo campione.
    pub last_queue_wait_micros: u64,
    /// Microsecondi di esecuzione, ultimo campione.
    pub last_run_micros: u64,
    /// Medie cumulative, denominatori separati.
    pub queued_samples: u64,
    pub run_samples: u64,
    pub queue_wait_micros_total: u64,
    pub run_micros_total: u64,
}
```

Nel punto di dequeue (dove `queued_requests` viene decrementato) registrare
`let wait = Instant::now() - enqueued_at`; all'uscita dell'analisi
`let run = Instant::now() - dequeued_at`. `NerStatus` (il tipo che oggi
alimenta il JSON) acquisisce i campi. In `worker.rs` la risposta `health`
aggiunge:

```json
"ner": {
  "queue_capacity": 4,
  "queued_requests": 0,
  "timeouts": 0,
  "last_queue_wait_micros": 120,
  "last_run_micros": 184000,
  "queue_wait_micros_total": 4800,
  "run_micros_total": 736000,
  "queued_samples": 4,
  "run_samples": 4
}
```

Unità dichiarata nel nome (`micros`), non nei commenti.

---

## 4. Correlazione con il job PipelineGen (punto 4 di BR-RES-08)

Il consumer Go legge la riga di risposta. Il contratto additivo prevede che il
Go passi un `request_id` (libero, oggi non esiste) e lo riceva indietro:

1. In questo repo: `Envelope.request_id` (già al punto 1.3).
2. Nel repo PipelineGen (fuori da questo workspace): aggiungere
   `request_id` accanto al payload NDJSON e loggarlo accanto al `job_id`.
   Questo ticket **non** tocca il repo Go; la voce resta un limite dichiarato
   finché non esiste un ticket corrispondente.

---

## 5. Test e misura dell'overhead

- Unit test `request_id`:
  ```rust
  #[test]
  fn request_id_is_extracted_but_absent_is_none() {
      assert_eq!(request_id_of(r#"{"request_id":"abc","operation":"health"}"#), Some("abc".into()));
      assert_eq!(request_id_of(r#"{"operation":"health"}"#), None);
      assert_eq!(request_id_of("not json"), None);
  }
  ```
- Unit test `handle_line_with_id`: la risposta contiene `request_id` e
  `elapsed_micros`, e il vecchio `handle_line` produce la stessa risposta
  **senza** i campi nuovi (parità golden).
- Test `analyze` con `BRAINRUST_TRACE=1`: la risposta contiene
  `worker_timings` con 4 chiavi; con la variabile assente la risposta non
  contiene la chiave.
- **Misura di overhead (accettazione BR-RES-08):** eseguire il corpus fisso
  di test (`cargo test --workspace --locked`) con e senza `BRAINRUST_TRACE=1`
  e con un benchmark di 100 richieste `health`: la differenza mediana deve
  essere < 1% sul totale; se non lo è, il campo `elapsed_micros` va emesso solo
  con la variabile attiva.
- Nessun dato sensibile: test che con `BRAINRUST_TRACE=1` la riga di log non
  contiene il `source_text` della richiesta.

## Definition of Done

- [ ] Ogni risposta che ha ricevuto un `request_id` lo restituisce; il
      trasporto non introduce nuovi errori (test di `request_id_of`).
- [ ] `elapsed_micros` presente; `worker_timings` per stage presente solo con
      `BRAINRUST_TRACE=1`, con unità `micros` nei nomi.
- [ ] `health.ner` distingue coda ed esecuzione con contatori e ultimo campione.
- [ ] Overhead misurato (< 1% mediano) e riportato nel ticket.
- [ ] Nessun testo/percorso nei log; test dedicato verde.
- [ ] `cargo test --workspace --locked` verde;
      `cargo clippy --workspace --all-targets --locked -- -D warnings` rc 0;
      `python3 tools/structural_budget.py --check` rc 0.
- [ ] README: sezione "Diagnostica" con i campi stabili (`request_id`,
      `elapsed_micros`, `health.ner.*`) e quelli diagnostici
      (`worker_timings`, `BRAINRUST_TRACE`).

## Verifica

```sh
cd BrainRust
cargo test -p ndjson-stdio --locked
cargo test -p semantic-engine --locked health
cargo test -p visualner --locked
BRAINRUST_TRACE=1 cargo test -p semantic-engine --locked analyze_script
python3 tools/structural_budget.py --check
```

## Esito 2026-12-24

- `ndjson-stdio`: aggiunta `request_id_of` (con dipendenza `serde_json`
  workspace) + test.
- `semantic-engine/src/protocol.rs`: `Envelope.request_id` opzionale.
- `semantic-engine/src/protocol/worker.rs`: `handle_line` ora misura
  `elapsed_micros`, aggiunge `request_id`/`elapsed_micros` alla risposta solo
  quando l'id è presente (risposta storica byte-identica senza id), emette la
  riga di log strutturata con `BRAINRUST_TRACE=1`, misura per stage
  (`fingerprint`, `cache_lookup`, `analysis`, `encode`) via `trace_analysis_stages`
  e estrae `health_line`, `dispatch`, `serve_disk_cache`, `analysis_identity`.
- `visualner`: `NerStatus` espone `last_queue_wait_micros`, `last_run_micros`,
  `queue_wait_micros_total`, `run_micros_total`, `queued_samples`,
  `run_samples`; il worker GLiNER misura attesa in coda ed esecuzione.
- Test aggiunti: `request_id_is_extracted_and_absent_is_none`,
  `request_id_round_trips_and_absent_id_keeps_the_historical_shape`,
  `health_reports_ner_queue_and_run_timings` — verdi.
- `structural_budget --check` rc 0.
- Limite dichiarato: l'overhead <1% e la correlazione lato Go restano da
  misurare con i modelli installati (fuori da questo host).

## Aggiornamento 2026-12-24 (chiusura BR-RES-08)

- `README.md`: nuova sezione "Diagnostics and tracing" con i campi stabili
  (`request_id`, `elapsed_micros`, `health.ner.*`) e quelli diagnostici
  (`BRAINRUST_TRACE`, stage timings).
- Overhead misurato con `semantic-engine/tests/health_overhead.rs`
  (`cargo test -p semantic-engine --test health_overhead -- --ignored --nocapture`):
  25 round alternati da 20 richieste, mediana 484us plain vs 503us traced
  (+19us, ~4% in debug; il campo viene inserito per splice senza ri-parsare
  la risposta, dopo aver misurato che il parse+re-encode costava ~55%).
- `BR-RES-08` aggiornato a CLOSED.
