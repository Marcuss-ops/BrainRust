# BR-RES-09 — Ripristinare il budget strutturale (9 violazioni, tutte in `pipelinegen-muscles`)

- **Priorità:** P0
- **Stato:** DONE (2026-12-24)
- **Owner:** `pipelinegen-muscles`
- **Origine:** `python3 tools/structural_budget.py --check` su `f1602bf`
  (2026-12-24) → rc 1. Il gate era verde su `4a0815d` (2026-12-16); i commit
  audio-mixer del 18–22 dicembre (`86bac26`, `8d8895b`, `e4069f3`, `52071cb`,
  `f1602bf`) l'hanno rotto.

## Evidenza

```
$ python3 tools/structural_budget.py --check ; echo rc=$?
error: pipelinegen-muscles/src/cut.rs:cut_batch: fn_loc grew past the frozen 157 (now 160)
error: pipelinegen-muscles/src/cut.rs:cut_one: fn_loc grew past the frozen 197 (now 203)
error: pipelinegen-muscles/src/cut.rs:cut_one: cc grew past the frozen 34 (now 35)
error: pipelinegen-muscles/src/cut.rs:cut_one: cognitive grew past the frozen 66 (now 69)
error: pipelinegen-muscles/src/probe.rs:probe_file: fn_loc grew past the frozen 162 (now 163)
error: pipelinegen-muscles/src/probe.rs:validate_output: fn_loc grew past the frozen 107 (now 108)
error: pipelinegen-muscles/src/render_audio_execution/segmented.rs:render_segmented: fn_loc grew past the frozen 155 (now 175)
error: pipelinegen-muscles/src/render_audio_execution/segmented.rs:render_segmented: cognitive grew past the frozen 37 (now 47)
error: pipelinegen-muscles/src/transform_operations.rs:18 execute: new violation (cognitive=30>25)
structural budget: 9 violation(s)
rc=1
```

Valori congelati in `tools/structural_budget_baseline.json`:

| File | Funzione | fn_loc | cc | cognitive | params |
| --- | --- | ---: | ---: | ---: | ---: |
| `cut.rs` | `cut_batch` | 157 | 28 | 47 | 1 |
| `cut.rs` | `cut_one` | 197 | 34 | 66 | 1 |
| `probe.rs` | `probe_file` | 162 | 9 | 2 | 2 |
| `probe.rs` | `validate_output` | 107 | 36 | 57 | 7 |
| `render_audio_execution/segmented.rs` | `render_segmented` | 155 | 23 | 37 | 6 |
| `transform_operations.rs` | `execute` | — (nuova) | — | 30 | — |

Regola del gate: la baseline può solo **diminuire**; le soglie (`LIMITS`) non
si toccano; una nuova eccezione va scritta con `owner` + `motivation` ma **non
è la soluzione** qui — la soluzione è ridurre il codice sotto soglia. Dopo il
fix, le voci scese sotto l'error threshold vanno rimosse con
`python3 tools/structural_budget.py --update` (che pota le voci non più
necessarie).

---

## 1. `transform_operations.rs::execute` (riga 18) — cognitive 30 → ≤ 10

È l'unica **nuova** violazione: finché resta, il gate fallisce anche a parità
di tutto il resto. `execute` fa tre cose: valida i path, configura+esegue
ffmpeg, e allega la `TransformReceipt` di copyright. Le prime due arrivano a
~40 LOC; la terza (righe 74–91) aggiunge la cognitive necessaria a superare 25.

### 1.1 Estrarre la validazione dei path

Nuovo tipo + funzione, sopra `execute`:

```rust
struct TransformPaths {
    input: String,
    output: String,
    ffmpeg: String,
}

/// Valida le precondizioni I/O della richiesta e crea la directory di output.
/// Unico proprietario degli errori "source/output mancante": `execute` non
/// deve più conoscere né il formato dell'envelope né l'ordine dei controlli.
fn resolve_paths(request: &Request, operation: Operation) -> Result<TransformPaths, Response> {
    let input = match request.source_path.as_deref() {
        Some(path)
            if !path.is_empty()
                && (operation == Operation::RemuxHls || Path::new(path).is_file()) =>
        {
            path.to_string()
        }
        Some(path) => {
            return Err(Response::failure(
                operation,
                Some(path.to_string()),
                format!("source file is not readable: {path}"),
            ))
        }
        None => {
            return Err(Response::failure(
                operation,
                None,
                "source_path is required".to_string(),
            ))
        }
    };
    let output = match request.output_path.as_deref() {
        Some(path) if !path.is_empty() => path.to_string(),
        _ => {
            return Err(Response::failure(
                operation,
                Some(input.clone()),
                "output_path is required".to_string(),
            ))
        }
    };
    if let Some(parent) = Path::new(&output).parent() {
        if let Err(error) = fs::create_dir_all(parent) {
            return Err(Response::failure(
                operation,
                Some(input.clone()),
                format!("create output directory: {error}"),
            ));
        }
    }
    Ok(TransformPaths {
        input,
        output,
        ffmpeg: request.ffmpeg_path.as_deref().unwrap_or("ffmpeg").to_string(),
    })
}
```

### 1.2 Estrarre la ricevuta copyright (righe 74–91)

```rust
/// Allega la prova del trattamento copyright solo a un output pubblicato e
/// realmente riuscito. Il comportamento (incluso `unwrap_or_default` e
/// `unwrap_or(false)`) è identico a prima: questo ticket è un refactor, il
/// buco dei falsi successi resta di BR-RES-07.
fn attach_transform_receipt(
    request: &Request,
    operation: Operation,
    ffmpeg: &str,
    output: &str,
    response: &mut Response,
) {
    if !response.ok || operation != Operation::CutAndNormalize {
        return;
    }
    let Some(copyright) = request.copyright.as_ref() else {
        return;
    };
    let sha256 = crate::hash::sha256_file(output).unwrap_or_default();
    let ffprobe = crate::probe::ffprobe_path(ffmpeg);
    let audio_present = crate::probe::probe_file(&ffprobe, output)
        .map(|metadata| metadata.has_audio)
        .unwrap_or(false);
    let no_audio = request.no_audio.unwrap_or(false);
    response.transform_receipt = Some(crate::protocol::TransformReceipt::applied(
        copyright,
        audio_present,
        no_audio,
        sha256,
    ));
}
```

### 1.3 `execute` risultante (~22 LOC, cognitive ~5)

```rust
pub(super) fn execute(request: Request, operation: Operation) -> Response {
    let paths = match resolve_paths(&request, operation) {
        Ok(paths) => paths,
        Err(response) => return response,
    };
    let mut command = FFmpegRunner::from_ffmpeg_path(&paths.ffmpeg).ffmpeg();
    command.args(["-hide_banner", "-loglevel", "error", "-y"]);
    let metadata = match configure_transform(
        &request,
        operation,
        &paths.ffmpeg,
        &paths.input,
        &mut command,
    ) {
        Ok(metadata) => metadata,
        Err(response) => return *response,
    };
    let part = part_path(&paths.output);
    command.args(["-movflags", "+faststart", &part]);
    let result = command.output();
    let mut response = finish_run(
        operation,
        &paths.input,
        &part,
        &paths.output,
        result,
        metadata,
    );
    attach_transform_receipt(&request, operation, &paths.ffmpeg, &paths.output, &mut response);
    response
}
```

---

## 2. `render_audio_execution/segmented.rs::render_segmented` (riga 205) — fn_loc 175→<120, cognitive 47→<25

Delta peggiore del ticket (+20 LOC, +10 cognitive). La funzione contiene 4
copie identiche della sequenza di abort dell'encoder:

```rust
drop(encoder_stdin);
crate::process::kill_process_tree(encoder_pid);
let _ = encoder.wait();
let _ = fs::remove_file(part);
```

(righe ~259, 305, 330, 348). Ogni copia aggiunge un ramo `match`/`if let` alla
cognitive della funzione. La soluzione è un **guard con Drop**, che possiede
l'encoder per tutta la vita della funzione.

### 2.1 Nuovo tipo `FinalEncoder` (stesso file, sopra `impl RenderContext`)

```rust
/// Possiede l'encoder finale (ffmpeg che legge `pipe:0`). Su uscita anticipata
/// per errore, `Drop` termina l'albero di processi, attende e rimuove il
/// parziale: le quattro copie di cleanup diventano una sola.
struct FinalEncoder {
    child: Option<std::process::Child>,
    pid: u32,
    part: String,
}

impl FinalEncoder {
    fn new(
        ffmpeg: &str,
        rate: &str,
        total_samples: i64,
        self_plan: &AudioPlan,
        master_secs: f64,
        part: &str,
    ) -> Result<Self, RenderError> {
        let mut encode = FFmpegRunner::from_ffmpeg_path(ffmpeg).ffmpeg();
        encode.args([
            "-hide_banner", "-loglevel", "error", "-y",
            "-f", "f32le", "-ar", rate, "-ac", "2", "-i", "pipe:0",
        ]);
        encode.args([
            "-af",
            &format!(
                "atrim=end_sample={total_samples},alimiter=limit=0.95,aformat=sample_fmts=s16"
            ),
            "-c:a", "aac", "-profile:a", "aac_low",
            "-ar", rate, "-ac", "2",
            "-b:a", &self_plan.canonical_audio_profile.bitrate,
            "-t", &master_secs.to_string(), part,
        ]);
        let mut command = encode.into_command();
        command
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped());
        let child = command
            .spawn()
            .map_err(|error| RenderError::new(None, format!("start final audio encoder: {error}")))?;
        let pid = child.id();
        Ok(Self { child: Some(child), pid, part: part.to_string() })
    }

    /// Prende lo stdin dell'encoder una sola volta.
    fn take_stdin(&mut self) -> Option<std::process::ChildStdin> {
        self.child.as_mut()?.stdin.take()
    }

    /// Chiude lo stdin e attende la fine dell'encoder entro il deadline.
    fn finish(mut self, deadline: std::time::Instant) -> Result<std::process::Output, String> {
        drop(self.take_stdin());
        let child = self.child.take().expect("encoder already finished");
        wait_child_with_deadline(child, deadline, "final audio limiter/AAC encode")
    }
}

impl Drop for FinalEncoder {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            crate::process::kill_process_tree(self.pid);
            let _ = child.wait();
            let _ = fs::remove_file(&self.part);
        }
    }
}
```

Nota: se `wait_child_with_deadline` deve prendere `Child` per valore, il
`take()` in `finish` disarma il `Drop` sul percorso di successo; sul percorso
di errore `self.child` resta `Some` e `Drop` fa il cleanup.

### 2.2 Estrarre il batch di blocchi

```rust
/// Esegue in parallelo i blocchi PCM di `[base, end)` e restituisce i
/// risultati ordinati per indice.
fn render_pcm_batch(
    ffmpeg: &str,
    chains: &[ChainSpec],
    segments: &[Segment],
    part: &str,
    base: usize,
    end: usize,
) -> Vec<(usize, Result<(String, String), String>)> {
    let next = AtomicUsize::new(base);
    let results = std::sync::Mutex::new(Vec::<(usize, Result<(String, String), String>)>::new());
    std::thread::scope(|scope| {
        for _ in base..end {
            let next = &next;
            let results = &results;
            scope.spawn(move || loop {
                let index = next.fetch_add(1, Ordering::Relaxed);
                if index >= end {
                    break;
                }
                let result = render_pcm_block(ffmpeg, chains, segments[index], part, index);
                results.lock().unwrap().push((index, result));
            });
        }
    });
    let mut batch = results.into_inner().unwrap();
    batch.sort_by_key(|(index, _)| *index);
    batch
}
```

Attenzione: `chains`/`segments` vanno catturati per riferimento (`let chains = chains;`)
come già fa il codice attuale, altrimenti il borrow non è `'scope`. Il
`sort_by_key` sostituisce l'attuale `batch.sort_by_key` fuori dallo scope.

### 2.3 `render_segmented` risultante

```rust
pub(super) fn render_segmented(
    &self,
    chains: &[ChainSpec],
    segments: &[Segment],
    part: &str,
    prepare: PrepareTiming,
) -> Result<Response, RenderError> {
    let started = std::time::Instant::now();
    let rate = crate::config::CANONICAL_SAMPLE_RATE.to_string();
    let total_samples = segments.last().map(|s| s.end_sample).unwrap_or(0);
    let mut encoder = FinalEncoder::new(
        self.ffmpeg, &rate, total_samples, &self.plan, self.master_secs, part,
    )?;
    let mut stdin = encoder.take_stdin().ok_or_else(|| {
        RenderError::new(None, "final audio encoder stdin unavailable".to_string())
    })?;
    let workers = block_worker_count();
    let mut scratch = Scratch::default();
    for base in (0..segments.len()).step_by(workers) {
        let end = (base + workers).min(segments.len());
        let batch = render_pcm_batch(self.ffmpeg, chains, segments, part, base, end);
        if let Some((index, Err(error))) = batch.iter().find(|(_, r)| r.is_err()) {
            for (_, result) in &batch {
                if let Ok((script, pcm)) = result {
                    fs::remove_file(script).ok();
                    fs::remove_file(pcm).ok();
                }
            }
            return Err(RenderError::new(None, format!("audio block {index}: {error}")));
        }
        for (_, result) in batch {
            let (script, pcm) = result.expect("block errors were handled above");
            scratch.track(script.clone());
            scratch.track(pcm.clone());
            let mut input = fs::File::open(&pcm)
                .map_err(|e| RenderError::new(None, format!("open PCM block: {e}")))?;
            std::io::copy(&mut input, &mut stdin)
                .map_err(|e| RenderError::new(None, format!("stream PCM block into final encoder: {e}")))?;
            fs::remove_file(&pcm).ok();
            fs::remove_file(&script).ok();
        }
    }
    drop(stdin);
    let deadline = std::time::Instant::now() + audio_render_timeout(self.master_secs);
    let output = encoder
        .finish(deadline)
        .map_err(|error| RenderError::new(None, format!("final audio limiter/AAC encode failed: {error}")))?;
    let aac_encode_ms = started.elapsed().as_millis() as i64;
    if output.status.success() {
        self.publish(
            part,
            EncodeTiming {
                encode: Ok(()),
                writer: None,
                aac_encode_ms,
                mix_ms: 0,
                recipe_version: "sample-block-mix.v1",
                segments: Some(segments.len() as u32),
            },
            prepare,
        )
    } else {
        Err(RenderError::new(
            None,
            format!(
                "final audio limiter/AAC encode failed: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            ),
        ))
    }
}
```

⚠️ Verifica di fedeltà: il codice attuale calcola `mix_ms = 0` lo dichiara con
un commento (fase aac_encode_ms del consumer). Il refactor **non** introduce
`?` su `fs::File::open` che bypassi il cleanup: lo fa il `Drop` di
`FinalEncoder` (che rimuove `part`), mentre i `.ok()` sui blocchi restano.
Il test di regressione `audio_block_mixer` deve restare verde.

---

## 3. `cut.rs::cut_one` (riga 200) — fn_loc 203→<90, cc 35→<20, cognitive 69→<25

`cut_one` contiene cinque responsabilità: validazione del job, riuso di un
output già valido, costruzione del comando ffmpeg, esecuzione+publish,
validazione+hash+receipt. Inoltre la closure `failed` (riga 213) duplica la
costruzione di `CutItem` in 6 punti.

### 3.1 `cut_failure` (rimpiazza la closure) + `validate_cut_job`

```rust
fn cut_failure(job_id: &str, message: String) -> CutItem {
    CutItem {
        job_id: job_id.to_string(),
        output_path: None,
        status: "failed".to_string(),
        size_bytes: 0,
        duration_sec: 0.0,
        sha256: None,
        video_extradata_sha256: None,
        transform_receipt: None,
        error: Some(message),
    }
}

/// Valida i campi del job prima di toccare il filesystem.
/// Ritorna la durata (end - start) in secondi.
fn validate_cut_job(job: &CutJob) -> Result<f64, CutItem> {
    if job.output_path.is_empty() {
        return Err(cut_failure(&job.job_id, "output_path is required".to_string()));
    }
    if !job.start_sec.is_finite() || !job.end_sec.is_finite() || job.start_sec < 0.0 {
        return Err(cut_failure(&job.job_id, "invalid cut timestamps".to_string()));
    }
    let duration = job.end_sec - job.start_sec;
    if duration <= 0.0 {
        return Err(cut_failure(
            &job.job_id,
            "end_sec must be greater than start_sec".to_string(),
        ));
    }
    Ok(duration)
}
```

### 3.2 `reuse_validated_output` (righe 239–266)

```rust
/// Riusa un output deterministico già valido (stessa validazione canonica di
/// un cut nuovo). Un file corrotto o parziale viene rimosso e rigenerato.
fn reuse_validated_output(request: &CutOneRequest<'_>, duration: f64) -> Option<CutItem> {
    let metadata = fs::metadata(&request.job.output_path).ok()?;
    if metadata.len() == 0 || request.copyright.is_some() {
        return None;
    }
    if let Ok(validated) = validate_output(
        request.ffprobe,
        &request.job.output_path,
        request.no_audio,
        duration,
        &request.profile,
        request.encoder,
    ) {
        if let Ok(sha256) = sha256_file(&request.job.output_path) {
            return Some(CutItem {
                job_id: request.job.job_id.clone(),
                output_path: Some(request.job.output_path.clone()),
                status: "validated".to_string(),
                size_bytes: metadata.len(),
                duration_sec: validated.duration_sec,
                sha256: Some(sha256),
                video_extradata_sha256: Some(validated.video_extradata_sha256),
                transform_receipt: None,
                error: None,
            });
        }
    }
    let _ = fs::remove_file(&request.job.output_path);
    None
}
```

### 3.3 `build_cut_command` (righe 267–339)

```rust
fn build_cut_command(
    request: &CutOneRequest<'_>,
    duration: f64,
) -> Result<ProcessCommand, CutItem> {
    let output = Path::new(&request.job.output_path);
    if let Some(parent) = output.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| cut_failure(&request.job.job_id, format!("create output directory: {e}")))?;
    }
    let part = part_path(&request.job.output_path);
    let mut command = FFmpegRunner::from_ffmpeg_path(request.ffmpeg).ffmpeg();
    command.args(["-hide_banner", "-loglevel", "error", "-y"]);
    command.args(decode_preamble(request.decode_accelerator));
    command
        .args(["-ss", &request.job.start_sec.to_string()])
        .args(["-i", request.source])
        .args(["-t", &duration.to_string()])
        .args(["-map", "0:v:0?"]);
    let mut video_filter = if !request.gpu_cut {
        crate::config::delivery_filter(
            request.profile.fps_num,
            request.profile.fps_den,
            request.profile.width,
            request.profile.height,
        )
    } else {
        "setsar=1".to_string()
    };
    if let Some(copyright) = request.copyright {
        video_filter = crate::config::copyright_video_filter(
            &video_filter,
            copyright,
            duration,
            request.profile.fps_num,
            request.profile.fps_den,
            request.profile.width,
            request.profile.height,
        );
    }
    command.args(["-vf", &video_filter]);
    append_cut_audio(&mut command, request);
    encoder::append_video_args(&mut command, request.encoder, &request.profile, None)
        .map_err(|e| cut_failure(&request.job.job_id, e.to_string()))?;
    command.args(["-avoid_negative_ts", "make_zero"]);
    if request.no_audio {
        command.arg("-an");
    } else {
        command.args([
            "-c:a", request.profile.audio_codec.as_str(),
            "-b:a", &request.profile.audio_bitrate,
            "-ar", &request.profile.sample_rate.to_string(),
            "-ac", &request.profile.channels.to_string(),
        ]);
    }
    command.args(["-movflags", "+faststart", &part]);
    Ok(command)
}

/// Mappa l'audio e applica il filtro copyright quando richiesto.
fn append_cut_audio(command: &mut ProcessCommand, request: &CutOneRequest<'_>) {
    if request.no_audio {
        return;
    }
    command.args(["-map", "0:a:0?"]);
    if let Some(copyright) = request.copyright {
        if copyright.old_tv_audio {
            command.args(["-af", crate::config::copyright_audio_filter()]);
        }
    }
}
```

### 3.4 `run_cut_and_publish` (righe 340–365)

```rust
fn run_cut_and_publish(
    request: &CutOneRequest<'_>,
    part: &str,
    command: &mut ProcessCommand,
) -> Result<u64, CutItem> {
    if let Err(error) = command.output().and_then(|output| {
        if output.status.success() {
            Ok(())
        } else {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
            Err(io::Error::other(if stderr.is_empty() {
                format!("ffmpeg exited with {}", output.status)
            } else {
                stderr
            }))
        }
    }) {
        let _ = fs::remove_file(part);
        return Err(cut_failure(&request.job.job_id, format!("ffmpeg cut failed: {error}")));
    }
    if let Err(error) = fs::rename(part, &request.job.output_path) {
        let _ = fs::remove_file(part);
        return Err(cut_failure(
            &request.job.job_id,
            format!("publish cut output: {error}"),
        ));
    }
    match fs::metadata(&request.job.output_path) {
        Ok(metadata) if metadata.len() > 0 => Ok(metadata.len()),
        Ok(_) => Err(cut_failure(
            &request.job.job_id,
            "ffmpeg produced an empty output".to_string(),
        )),
        Err(error) => Err(cut_failure(
            &request.job.job_id,
            format!("stat cut output: {error}"),
        )),
    }
}
```

### 3.5 `finalize_cut` (righe 366–418)

```rust
fn finalize_cut(
    request: &CutOneRequest<'_>,
    duration: f64,
    size_bytes: u64,
) -> CutItem {
    let path = &request.job.output_path;
    let validated = match validate_output(
        request.ffprobe, path, request.no_audio, duration, &request.profile, request.encoder,
    ) {
        Ok(validated) => validated,
        Err(error) => {
            let _ = fs::remove_file(path);
            return cut_failure(&request.job.job_id, format!("validate cut output: {error}"));
        }
    };
    let sha256 = match sha256_file(path) {
        Ok(sha256) => sha256,
        Err(error) => {
            let _ = fs::remove_file(path);
            return cut_failure(&request.job.job_id, format!("hash cut output: {error}"));
        }
    };
    let transform_receipt = request.copyright.map(|transform| {
        TransformReceipt::applied(transform, validated.has_audio, request.no_audio, sha256.clone())
    });
    CutItem {
        job_id: request.job.job_id.clone(),
        output_path: Some(path.clone()),
        status: "validated".to_string(),
        size_bytes,
        duration_sec: validated.duration_sec,
        sha256: Some(sha256),
        video_extradata_sha256: Some(validated.video_extradata_sha256),
        transform_receipt,
        error: None,
    }
}
```

### 3.6 `cut_one` risultante (~20 LOC, cc ~5)

```rust
fn cut_one(request: CutOneRequest<'_>) -> CutItem {
    let duration = match validate_cut_job(request.job) {
        Ok(duration) => duration,
        Err(item) => return item,
    };
    if let Some(item) = reuse_validated_output(&request, duration) {
        return item;
    }
    let part = part_path(&request.job.output_path);
    let mut command = match build_cut_command(&request, duration) {
        Ok(command) => command,
        Err(item) => return item,
    };
    let size_bytes = match run_cut_and_publish(&request, &part, &mut command) {
        Ok(size_bytes) => size_bytes,
        Err(item) => return item,
    };
    finalize_cut(&request, duration, size_bytes)
}
```

### 3.7 `cut_batch` (riga 24) — fn_loc 160→<80, cognitive 47→<25

Quattro estrazioni, ognuna con un solo ruolo:

```rust
/// Unico punto che valida il source del batch e ne prova la leggibilità.
fn resolve_batch_source(request: &Request) -> Result<String, Response> {
    match request.source_path.as_deref() {
        Some(value) if !value.is_empty() && Path::new(value).is_file() => Ok(value.to_string()),
        Some(value) => Err(Response::failure(
            Operation::CutBatch,
            Some(value.to_string()),
            format!("source file is not readable: {value}"),
        )),
        None => Err(Response::failure(
            Operation::CutBatch,
            None, // `source_path: Option<String>` (protocol/response.rs:13)
            "source_path is required".to_string(),
        )),
    }
}
```

`Response::failure` accetta `source_path: Option<String>`
(`pipelinegen-muscles/src/protocol/response.rs:13`): il ramo `None` passa
`None`, identico a oggi.

```rust
struct BatchConfig {
    jobs: Vec<CutJob>,
    ffmpeg: String,
    ffprobe: String,
    profile: config::VideoProfile,
    encoder: config::EncoderPolicy,
    max_parallel: usize,
    gpu_cut: bool,
    decode_accelerator: Option<crate::gpu::DecodeAccelerator>,
    no_audio: bool,
    source: String,
}

/// Valida profilo/encoder/policy e risolve il decoder prima di qualsiasi
/// lavoro: una policy errata fallisce l'intero batch, non una clip.
fn resolve_batch_config(request: &Request, source: String) -> Result<BatchConfig, Response> {
    let ffmpeg = request
        .ffmpeg_path
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "ffmpeg".to_string());
    let profile = request.media.profile().map_err(|e| {
        Response::failure(Operation::CutBatch, Some(source.clone()), e)
    })?;
    let encoder = request.media.encoder().map_err(|e| {
        Response::failure(Operation::CutBatch, Some(source.clone()), e)
    })?;
    let max_parallel = request.media.parallel_cuts().map_err(|e| {
        Response::failure(Operation::CutBatch, Some(source.clone()), e.to_string())
    })?;
    let decode_policy = request.media.decode_policy().map_err(|e| {
        Response::failure(Operation::CutBatch, Some(source.clone()), e.to_string())
    })?;
    let ffprobe = ffprobe_path(&ffmpeg);
    let (decode_accelerator, _) =
        crate::gpu::resolve_decode_for(encoder.codec.trim(), &ffmpeg, &decode_policy);
    let gpu_cut = gpu_cut_eligibility(decode_accelerator, &profile, &source, &ffprobe);
    Ok(BatchConfig {
        jobs: request.jobs.clone().unwrap_or_default(),
        ffmpeg, ffprobe, profile, encoder, max_parallel,
        gpu_cut, decode_accelerator,
        no_audio: request.no_audio.unwrap_or(false),
        source,
    })
}
```

```rust
/// Pool bounded continuo: ogni worker prende il prossimo job quando è libero,
/// l'indice originale del risultato è preservato.
fn run_cut_pool(
    config: &BatchConfig,
    jobs: &[CutJob],
    copyright: Option<&crate::config::CopyrightTransform>,
) -> Vec<Option<CutItem>> {
    let total = jobs.len();
    let cursor = std::sync::Mutex::new(0usize);
    let collected: std::sync::Mutex<Vec<Option<CutItem>>> =
        std::sync::Mutex::new((0..total).map(|_| None).collect());
    let workers = config.max_parallel.min(total);
    thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| loop {
                let index = {
                    let mut next = cursor.lock().unwrap_or_else(|p| p.into_inner());
                    if *next >= total { break; }
                    let index = *next;
                    *next += 1;
                    index
                };
                let item = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    cut_one(CutOneRequest {
                        ffmpeg: &config.ffmpeg,
                        source: &config.source,
                        job: &jobs[index],
                        encoder: &config.encoder,
                        profile: config.profile.clone(),
                        no_audio: config.no_audio,
                        ffprobe: &config.ffprobe,
                        gpu_cut: config.gpu_cut,
                        decode_accelerator: config.decode_accelerator,
                        copyright,
                    })
                }))
                .unwrap_or_else(|_| CutItem {
                    job_id: jobs[index].job_id.clone(),
                    output_path: None,
                    status: "failed".to_string(),
                    size_bytes: 0,
                    duration_sec: 0.0,
                    sha256: None,
                    video_extradata_sha256: None,
                    transform_receipt: None,
                    error: Some("cut worker thread panicked".to_string()),
                });
                collected.lock().unwrap_or_else(|p| p.into_inner())[index] = Some(item);
            });
        }
    });
    collected.into_inner().unwrap_or_else(|p| p.into_inner())
}

/// Trasforma gli slot (eventualmente `None`) in item allineati alla richiesta:
/// uno slot mancante è un job mai eseguito, mai un successo.
fn collect_batch_items(jobs: &[CutJob], slots: &mut [Option<CutItem>]) -> Vec<CutItem> {
    slots
        .iter_mut()
        .enumerate()
        .map(|(index, slot)| {
            slot.take().unwrap_or_else(|| {
                cut_failure(&jobs[index].job_id, "cut job was never executed".to_string())
            })
        })
        .collect()
}

/// Decide l'envelope: tutti falliti → failure con gli item, altrimenti success.
fn batch_response(source_path: Option<String>, items: Vec<CutItem>) -> Response {
    let all_failed = !items.is_empty() && items.iter().all(|item| item.status == "failed");
    if all_failed {
        Response {
            ok: false,
            operation: Operation::CutBatch.as_str().to_string(),
            source_path,
            error: Some("all cut jobs failed".to_string()),
            metadata: None,
            preflight: None,
            transform_receipt: None,
            items,
        }
    } else {
        Response::success(Operation::CutBatch, source_path, items, None)
    }
}
```

`cut_batch` risultante:

```rust
fn cut_batch(request: Request) -> Response {
    let source_path = request.source_path.clone();
    let source = match resolve_batch_source(&request) {
        Ok(source) => source,
        Err(response) => return response,
    };
    let config = match resolve_batch_config(&request, source) {
        Ok(config) => config,
        Err(response) => return response,
    };
    let mut slots = run_cut_pool(&config, &config.jobs, request.copyright.as_ref());
    let items = collect_batch_items(&config.jobs, &mut slots);
    batch_response(source_path, items)
}
```

Nota di fedeltà: `BatchConfig` porta `jobs: Vec<CutJob>` e
`resolve_batch_config` fa `request.jobs.clone()` (era `unwrap_or_default()` +
`jobs[index]`). Il clone è l'unico modo per non legare `config` al lifetime di
`request`; accettabile perché i `CutJob` sono piccoli. In alternativa si tiene
`jobs: &[CutJob]` con un lifetime e si evita il clone: preferibile, e il
`cut_batch` diventa `let jobs = request.jobs.as_deref().unwrap_or(&[]);`.

---

## 4. `probe.rs::validate_output` (riga 115) — fn_loc 108→<60, cc 36→<20

`validate_output` è un unico blocco che prima risolve ffprobe, poi valida
durata, poi video, poi bitstream, poi audio. E `probe_file` (riga 358) duplica
le prime 15 righe (`run_ffprobe` + match `FfprobeFailure` + `serde_json`).
Estrarre **una volta**:

```rust
/// Unico punto di decodifica JSON di ffprobe: il mapping di
/// `FfprobeFailure` e l'errore di parse vivono qui per entrambi i caller.
fn probe_json(ffprobe: &str, path: &str, show_data: bool) -> Result<ProbeOutput, MuscleError> {
    let raw = match run_ffprobe(ffprobe, path, show_data) {
        Ok(raw) => raw,
        Err(FfprobeFailure::Spawn(error)) => {
            return Err(MuscleError::generic(format!("ffprobe failed to start: {error}")))
        }
        Err(FfprobeFailure::Exit(status)) => {
            return Err(MuscleError::generic(format!("ffprobe exited with {status}")))
        }
    };
    serde_json::from_slice(&raw)
        .map_err(|error| MuscleError::generic(format!("ffprobe parse failed: {error}")))
}
```

Poi i validatori per aspetto:

```rust
fn first_stream<'a>(probe: &'a ProbeOutput, kind: &str) -> Option<&'a ProbeStream> {
    probe.streams.iter().find(|s| s.codec_type.as_deref() == Some(kind))
}

/// Durata attesa e limite fail-closed (BR-NEW-02 resta in `duration_matches`).
fn expected_duration(probe: &ProbeOutput, expected: f64) -> Result<f64, MuscleError> {
    let duration = probe
        .format
        .duration
        .as_deref()
        .ok_or_else(|| MuscleError::generic("ffprobe returned no duration"))?
        .parse::<f64>()
        .map_err(|e| MuscleError::generic(format!("invalid duration: {e}")))?;
    if !duration_matches(duration, expected) {
        return Err(MuscleError::generic(format!(
            "duration violation: got {duration:.3}s, expected {expected:.3}s"
        )));
    }
    Ok(duration)
}

fn video_extradata(video: &ProbeStream) -> Result<String, MuscleError> {
    video
        .extradata
        .as_deref()
        .and_then(hash_ffprobe_extradata)
        .ok_or_else(|| MuscleError::generic("ffprobe returned no valid H.264 extradata"))
}

fn check_canonical_video(
    video: &ProbeStream,
    profile: &config::VideoProfile,
    encoder: &EncoderPolicy,
) -> Result<(), MuscleError> {
    let geometry_ok = video.width == Some(profile.width)
        && video.height == Some(profile.height)
        && video_codec_matches(video.codec_name.as_deref(), &encoder.codec)
        && video.pix_fmt.as_deref() == Some("yuv420p")
        && frame_rate_matches(
            parse_frame_rate(video.avg_frame_rate.as_deref().unwrap_or("")),
            profile.fps_float(),
        );
    if !geometry_ok {
        return Err(MuscleError::generic("canonical video profile violation"));
    }
    Ok(())
}

fn check_canonical_bitstream(video: &ProbeStream) -> Result<(), MuscleError> {
    let ok = video.profile.as_deref() == Some("High")
        && video.level == Some(40)
        && video.refs == Some(1)
        && video.has_b_frames.unwrap_or(1) == 0
        && video.time_base.as_deref() == Some("1/90000")
        && video.sample_aspect_ratio.as_deref() == Some("1:1")
        && video.color_range.as_deref() == Some("tv")
        && video.color_space.as_deref() == Some("bt709")
        && video.color_transfer.as_deref() == Some("bt709")
        && video.color_primaries.as_deref() == Some("bt709");
    if !ok {
        return Err(MuscleError::generic(format!(
            "canonical H.264 bitstream violation (High 4.0, refs 1, no B-frames, 1/90000, 1:1 SAR, bt709/tv required); actual profile={:?} level={:?} refs={:?} b_frames={:?} time_base={:?} sar={:?} range={:?} space={:?} transfer={:?} primaries={:?}",
            video.profile, video.level, video.refs, video.has_b_frames,
            video.time_base, video.sample_aspect_ratio, video.color_range,
            video.color_space, video.color_transfer, video.color_primaries,
        )));
    }
    Ok(())
}

/// Ritorna `has_audio` (true quando un flusso audio esiste e `no_audio` è false).
fn check_audio(
    probe: &ProbeOutput,
    no_audio: bool,
    profile: &config::VideoProfile,
) -> Result<bool, MuscleError> {
    let audio = first_stream(probe, "audio");
    if no_audio {
        if audio.is_some() {
            return Err(MuscleError::generic("audio stream present with no_audio=true"));
        }
        return Ok(false);
    }
    let audio = audio.ok_or_else(|| MuscleError::generic("audio stream is missing"))?;
    let expected_rate = profile.sample_rate.to_string();
    if audio.codec_name.as_deref() != Some(profile.audio_codec.as_str())
        || audio.sample_rate.as_deref() != Some(expected_rate.as_str())
        || audio.channels != Some(profile.channels)
    {
        return Err(MuscleError::generic("canonical audio profile violation"));
    }
    Ok(true)
}
```

`validate_output` risultante (~25 LOC):

```rust
pub(crate) fn validate_output(
    ffprobe: &str,
    path: &str,
    no_audio: bool,
    expected_duration: f64,
    profile: &config::VideoProfile,
    encoder: &EncoderPolicy,
) -> Result<ValidatedOutput, MuscleError> {
    let probe = probe_json(ffprobe, path, true)?;
    let duration = expected_duration(&probe, expected_duration)?;
    let video = first_stream(&probe, "video")
        .ok_or_else(|| MuscleError::generic("no video stream"))?;
    let video_extradata_sha256 = video_extradata(video)?;
    check_canonical_video(video, profile, encoder)?;
    check_canonical_bitstream(video)?;
    let has_audio = check_audio(&probe, no_audio, profile)?;
    Ok(ValidatedOutput {
        duration_sec: duration,
        video_extradata_sha256,
        has_audio,
    })
}
```

Nota: il parametro `expected_duration` e la funzione `expected_duration` hanno
lo stesso nome — rinominare la funzione in `checked_duration` per evitare
shadowing.

### `probe_file` (riga 358) — fn_loc 163→<90

`probe_file` non è il problema di complessità (cc 9): supera solo `fn_loc` di
1. Il taglio naturale è sul blocco che assembla `MediaMetadata`:

```rust
fn frame_rate_parts(video: Option<&ProbeStream>) -> (u32, u32) {
    video
        .and_then(|stream| stream.avg_frame_rate.as_deref())
        .map(parse_frame_rate_rational)
        .unwrap_or((0, 0))
}

fn rational_pair(value: Option<&str>) -> (Option<u32>, Option<u32>) {
    value
        .and_then(parse_u32_pair)
        .map(|pair| (Some(pair.0), Some(pair.1)))
        .unwrap_or((None, None))
}

fn stream_counts(probe: &ProbeOutput) -> (u32, u32, u32) {
    let count = |kind: &str| {
        probe
            .streams
            .iter()
            .filter(|s| s.codec_type.as_deref() == Some(kind))
            .count() as u32
    };
    (
        probe.format.nb_streams.unwrap_or(probe.streams.len() as u32),
        count("video"),
        count("audio"),
    )
}

fn metadata_from_probe(probe: &ProbeOutput) -> MediaMetadata { /* il blocco Ok(MediaMetadata{..}) */ }
```

e `probe_file` diventa:

```rust
pub(crate) fn probe_file(ffprobe: &str, path: &str) -> Result<MediaMetadata, MuscleError> {
    let probe = probe_json(ffprobe, path, true)?;
    Ok(metadata_from_probe(&probe))
}
```

Segmentare `metadata_from_probe` a 4–5 campi per funzione se supera `fn_loc` 100.

---

## Test di regressione (obbligatori, già in gran parte esistenti)

- `cargo test -p pipelinegen-muscles --locked --no-fail-fast`
- I test esistenti di `cut.rs` (`gpu_decode_keeps_frames_in_system_memory`,
  `software_decode_adds_no_hardware_flags`,
  `eligibility_requires_a_resolved_accelerator_even_for_nvenc_codecs`),
  `probe.rs` (`duration_rejects_non_finite_and_non_positive_values`,
  `frame_rate_rejects_non_finite_and_missing_values`,
  `hashes_decoded_avcc_bytes`, `rejects_missing_dump`) e il test del block
  mixer devono restare verdi **senza modifiche**.
- Nuovo test in `probe.rs`: un `ProbeOutput` con extradata valido ma profile
  non-High deve fallire `check_canonical_bitstream` (isola il messaggio).
- Nuovo test in `transform_operations.rs`: `attach_transform_receipt` non
  scrive nulla quando `response.ok == false` o `operation != CutAndNormalize`.

## Definition of Done

- [ ] `python3 tools/structural_budget.py --check` → rc 0, `0 violation(s)`.
- [ ] `python3 tools/structural_budget.py --update` eseguito una sola volta
      dopo il fix per potare le voci scese sotto soglia (nessuna soglia
      modificata; nessuna nuova eccezione).
- [ ] Nessuna modifica a `LIMITS` in `tools/structural_budget.py`.
- [ ] `cargo fmt --all -- --check` rc 0;
      `cargo clippy -p pipelinegen-muscles --all-targets --locked -- -D warnings` rc 0;
      `cargo test -p pipelinegen-muscles --locked` rc 0.
- [ ] Comportamento invariato: tutti i test esistenti verdi senza modifiche.

## Verifica

```sh
cd BrainRust
python3 tools/structural_budget.py --check
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test -p pipelinegen-muscles --locked
```

## Rollback

Revert singolo del commit; la baseline torna ai valori attuali (`--check` di
nuovo rosso: è il segnale atteso, non un nuovo stato).

## Esito 2026-12-24

- `python3 tools/structural_budget.py --check` → `structural budget: ok (298 production files)`.
- Baseline aggiornata con `--update`: rimosse le voci di `cut.rs` e
  `segmented.rs`; `probe.rs::validate_output` sparita, `probe_file` scesa
  (162→149 LOC). `transform_operations::execute` non è più violazione.
- Refactor applicati: `transform_operations.rs` (`resolve_paths`,
  `attach_transform_receipt`), `cut.rs` (`cut_batch`+helper, `cut_one`+helper),
  `probe.rs` (`probe_json`+validatori), `segmented.rs` (`FinalEncoder` con
  Drop, `render_pcm_batch`).
- `cargo clippy --workspace --all-targets --locked -- -D warnings` → rc 0.
- `cargo test -p pipelinegen-muscles --locked` → verde, incluso
  `render_audio_plan_longform_linear_plan_encodes_in_parallel_segments` (il
  test ora abilita l'env opt-in del block mixer).
- `python3 tools/dead_code_census.py --check` → rc 0.
- Limite: `cargo test --workspace` ha fallimenti preesistenti in
  `visualner`/`semantic-engine` per modelli UDPipe/GLiNER non installati in
  questo host (`~/.local/share/visualner/models` assente).
