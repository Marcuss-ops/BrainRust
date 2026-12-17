# [P1] Audio longform con BGM: percorso a segmenti e parity sample-accurate

**Baseline:** 3cda3fe. **Stato:** aperto; verifica runtime necessaria.
**Issue:** [#3](https://github.com/Marcuss-ops/BrainRust/issues/3)

## Evidenza verificata
`3cda3fe`, `pipelinegen-muscles/src/render_audio_execution.rs:90+`: `linear_plan` rifiuta qualsiasi overlap e >128 chain; fallback STEM_FANOUT=4. L'audit PipelineGen `risoluzione-20261216/11` registra audio_compile 100–262s, mix/AAC ~133s, con BGM. Il percorso segmentato 1a590d9 è già documentato, non duplicarlo. #2 copre media facts, questo ticket riguarda performance con overlap.
## Procedura
1. Confermare attraverso trace quale ramo usa il binario realmente deployato; preparare piano golden da 35–50 min con foreground non sovrapposto, bed, gap, ducking, clip offset e automazione. Confrontare con plan senza bed e >128 eventi.
2. Separare foreground disgiunto e bed solo quando il piano lo dimostra; usare il percorso segmented esistente oppure concat sample-aligned per foreground + mix bed a timeline assoluta. Se overlap arbitrario, conservare fallback corretto. Rust esegue esattamente il plan Go: nessun loop inventato, nessuna scelta editoriale, nessun DB.
3. Verificare envelope/automation, normalize=0, limiter applicato una sola volta sul master, output 48k stereo e durata esatta; tenere conto di delay, AAC priming, offset e gap. Confrontare PCM prima di AAC e decoder output, loudness ±0.1 LU come obiettivo, nessun clipping o drift; non richiedere hash AAC uguale se encoder non deterministico.
4. Misurare wall/CPU/RSS/I/O e numero di processi. Test fixture corta + lunga, cancellazione e cleanup FIFO; attivare il fast path soltanto per condizioni provate. Release `cargo build --release -p pipelinegen-muscles --locked` e pin dal superprogetto dopo gate.
## DoD
`cargo test -p pipelinegen-muscles --locked`, parity contract mediaexec.v2 e replay con consumer PipelineGen. Target 15s audio_render/30s audio_compile del ticket sorgente da validare sull'hardware, non promessa. Allegare SHA dei binari e report campioni; rollback al ramo esistente se differenza udibile o tempi peggiori.
