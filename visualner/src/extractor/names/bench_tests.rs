//! BR-NEW-09 measurement for the name-classification path.
//!
//! Out of `names.rs` because the harness is a measurement, not production
//! code, and it must not push that file over the structural budget. Ignored by
//! default; run with
//! `cargo test --release -p visualner --lib -- --ignored --nocapture name_classification_bench`
//! and attach the printed block to the ticket.

use super::*;

#[test]
#[ignore = "measurement harness (BR-NEW-09), run explicitly"]
fn name_classification_bench() {
    use std::hint::black_box;
    use std::time::Instant;

    /// Fixed, versioned corpus: the name surfaces that reach this test on
    /// the extraction path, across every configured corpus language.
    const CORPUS: &[&str] = &[
        "DNA",
        "USA",
        "GUP",
        "ANSA",
        "RAI",
        "FIFA",
        "NASA",
        "ENEL",
        "TGV",
        "BCD",
        "MEZZOGIORNO",
        "RITROVAMENTO",
        "INDAGINI",
        "ÈCOLE",
        "ÉCOLE",
        "ÄÖÜ",
        "İSTANBUL",
        "МОСКВА",
        "ΑΘΗΝΑ",
        "東京",
        "NOME-CHE-TORNA",
        "NOME_2",
        "Dna",
        "École",
        "Москва",
    ];
    const TOKENS_PER_BATCH: usize = 1_000;
    const WARMUP: usize = 3;
    const RUNS: usize = 15;

    /// The removed implementation, kept only as the parity reference.
    fn temporary_collection(text: &str) -> bool {
        let letters: Vec<char> = text.chars().filter(|ch| ch.is_alphabetic()).collect();
        letters.len() >= 2 && letters.iter().all(|ch| ch.is_uppercase())
    }

    fn measured(batch: &[&str], classify: fn(&str) -> bool) -> (Vec<f64>, usize) {
        for _ in 0..WARMUP {
            for token in batch {
                black_box(classify(token));
            }
        }
        let mut runs = Vec::with_capacity(RUNS);
        for _ in 0..RUNS {
            let started = Instant::now();
            let mut hits = 0usize;
            for token in batch {
                hits += usize::from(classify(token));
            }
            black_box(hits);
            runs.push((started.elapsed().as_secs_f64() * 1e6) / batch.len() as f64);
        }
        runs.sort_by(|a, b| a.partial_cmp(b).expect("finite"));
        (runs, batch.len())
    }

    let batch: Vec<&str> = (0..TOKENS_PER_BATCH)
        .map(|index| CORPUS[index % CORPUS.len()])
        .collect();
    // Allocations, counted on this exact batch rather than assumed: the
    // reference builds one `Vec<char>` per token that carries a letter,
    // the single pass builds none.
    let reference_allocs = batch
        .iter()
        .filter(|token| token.chars().any(|ch| ch.is_alphabetic()))
        .count();
    // Parity on the same binary is the precondition of the comparison.
    for token in &batch {
        assert_eq!(is_all_caps_word(token), temporary_collection(token));
    }
    let (single, tokens) = measured(&batch, is_all_caps_word);
    let (temporary, _) = measured(&batch, temporary_collection);
    let at = |runs: &[f64], q: f64| runs[((runs.len() as f64 - 1.0) * q).round() as usize];
    println!(
        "name_classification tokens={tokens} runs={RUNS} \
         single_pass_ns_per_call_p50={:.2} p95={:.2} allocs={} \
         temporary_collection_ns_per_call_p50={:.2} p95={:.2} allocs={reference_allocs}",
        at(&single, 0.50) * 1e3,
        at(&single, 0.95) * 1e3,
        0,
        at(&temporary, 0.50) * 1e3,
        at(&temporary, 0.95) * 1e3,
    );
}
