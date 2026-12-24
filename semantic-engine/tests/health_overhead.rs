//! Manual overhead measurement for the additive trace fields (BR-RES-13).
//! Run with: cargo test -p semantic-engine --test health_overhead -- --ignored --nocapture

use semantic_engine::protocol::Worker;

fn median(samples: &mut [u128]) -> u128 {
    samples.sort_unstable();
    samples[samples.len() / 2]
}

#[test]
#[ignore = "manual overhead measurement (BR-RES-13)"]
fn health_request_id_overhead() {
    let worker = Worker::new(4);
    let plain = r#"{"operation":"health"}"#;
    let traced = r#"{"request_id":"bench","operation":"health"}"#;
    for _ in 0..50 {
        std::hint::black_box(worker.handle_line(plain));
    }
    let mut plain_samples = Vec::new();
    let mut traced_samples = Vec::new();
    // Alternate the two lanes so CPU frequency drift hits both equally.
    for _ in 0..25 {
        for (line, bucket) in [(plain, &mut plain_samples), (traced, &mut traced_samples)] {
            let per_run = 20u128;
            let started = std::time::Instant::now();
            for _ in 0..per_run {
                std::hint::black_box(worker.handle_line(line));
            }
            bucket.push(started.elapsed().as_micros() / per_run);
        }
    }
    let plain_us = median(&mut plain_samples);
    let traced_us = median(&mut traced_samples);
    eprintln!(
        "health median plain={plain_us}us traced={traced_us}us overhead={}us",
        traced_us as i64 - plain_us as i64
    );
    // Debug builds are noisy; the measured median delta must stay within a few
    // microseconds (the trace splice is one small allocation).
    assert!(traced_us <= plain_us + plain_us / 10 + 5);
}
