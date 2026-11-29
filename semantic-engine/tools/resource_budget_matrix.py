#!/usr/bin/env python3
"""Measure the semantic worker's concurrency matrix (BR-AUDIT-17).

Runs the release worker over a fixed NDJSON corpus for every
`SEMANTIC_ENGINE_WORKERS x SEMANTIC_SCENE_THREADS` pair and prints wall time,
CPU percentage and peak RSS. The corpus is generated deterministically, so the
same command produces the same work; no provider or network is involved.

Usage:
    python3 semantic-engine/tools/resource_budget_matrix.py \
        --worker target/release/semantic-engine \
        --model-dir .tmp/udpipe-models

The result is the evidence attached to BR-AUDIT-17. Changing a default without
re-running this matrix is not allowed by the ticket.
"""

import argparse
import json
import os
import re
import statistics
import subprocess
import sys
import tempfile

SCENES = 12
REQUESTS = 4
WORKER_COUNTS = (1, 2, 4, 8)
SCENE_THREADS = (1, 2, 4, 8)

PARAGRAPH = (
    "Il ministro ha incontrato i giornalisti a Milano il 3 marzo 2024. "
    "Durante la conferenza ha illustrato il piano per la città: 42 milioni "
    "di euro in tre anni, 18 nuove scuole e un piano di trasporti discusso "
    "con la procura. Il sindaco di Torino era presente e ha chiesto più "
    "risorse per il nord. Secondo il rapporto dell'ufficio studi, il reddito "
    "medio è cresciuto del 12 per cento rispetto al 2019. Una parte dei "
    "fondi sarà destinata ai quartieri periferici, dove vivono circa 80 "
    "mila persone. Il prossimo incontro è previsto a Roma il 15 aprile."
)

SENTENCES = [
    "La procura di Garlasco ha aperto un'inchiesta sulla gestione dei fondi.",
    "L'amministratore ha firmato il contratto con una società di Monza.",
    "I tecnici hanno visitato il cantiere di Pavia e il deposito di Lodi.",
    "Secondo la perizia, il danno stimato supera i 3 milioni di euro.",
    "Il tribunale di Roma discuterà il caso il 22 maggio.",
    "Alberto Stasi e Andrea Sempio sono stati ascoltati nella stessa udienza.",
]


def request(index: int) -> dict:
    scenes = []
    for scene_index in range(SCENES):
        # A unique marker per request prevents the worker's manifest cache and
        # single-flight from turning later requests into hits.
        text = (
            f"Fascicolo {index}-{scene_index}. "
            + PARAGRAPH
            + " "
            + SENTENCES[(scene_index + index) % len(SENTENCES)]
        )
        scenes.append({"scene_id": f"s{scene_index + 1}", "text": text})
    return {
        "operation": "analyze_script",
        "language": "it",
        "manifest_version": "v3",
        "scenes": scenes,
    }


def corpus() -> str:
    return "".join(json.dumps(request(index)) + "\n" for index in range(REQUESTS))


def run_once(
    worker: str, model_dir: str, workers: int | None, threads: int | None, body: str
) -> dict:
    env = dict(os.environ)
    env["VISUALNER_MODEL_DIR"] = model_dir
    # No SEMANTIC_CACHE_DIR: the matrix measures analysis, not disk replay.
    env.pop("SEMANTIC_CACHE_DIR", None)
    if workers is None:
        env.pop("SEMANTIC_ENGINE_WORKERS", None)
    else:
        env["SEMANTIC_ENGINE_WORKERS"] = str(workers)
    if threads is None:
        env.pop("SEMANTIC_SCENE_THREADS", None)
        env.pop("RAYON_NUM_THREADS", None)
    else:
        env["SEMANTIC_SCENE_THREADS"] = str(threads)
    with tempfile.NamedTemporaryFile("w+", suffix=".time") as timing:
        completed = subprocess.run(
            ["/usr/bin/time", "-v", worker],
            input=body,
            text=True,
            capture_output=True,
            env=env,
            check=False,
        )
        timing.write(completed.stderr)
        timing.flush()
        timing.seek(0)
        timing_text = timing.read()
    if completed.returncode != 0:
        sys.stderr.write(completed.stderr)
        raise SystemExit(f"worker failed with {completed.returncode}")
    lines = [line for line in completed.stdout.splitlines() if line.strip()]
    if len(lines) != REQUESTS:
        raise SystemExit(f"expected {REQUESTS} responses, got {len(lines)}")
    if any('"ok":false' in line for line in lines):
        raise SystemExit("the worker returned an error response")

    def field(pattern: str) -> float:
        match = re.search(pattern, timing_text)
        if not match:
            raise SystemExit(f"missing {pattern!r} in /usr/bin/time output")
        return float(match.group(1))

    # /usr/bin/time prints m:ss(.ss) or h:mm:ss(.ss), not a decimal.
    raw = re.search(
        r"Elapsed \(wall clock\) time \(h:mm:ss or m:ss\): ([\d:.]+)", timing_text
    )
    if not raw:
        raise SystemExit("missing elapsed time in /usr/bin/time output")
    parts = [float(part) for part in raw.group(1).split(":")]
    seconds = 0.0
    for part in parts:
        seconds = seconds * 60.0 + part
    return {
        "workers": workers,
        "threads": threads,
        "wall_s": seconds,
        "cpu_pct": field(r"Percent of CPU this job got: (\d+)"),
        "max_rss_kb": field(r"Maximum resident set size \(kbytes\): (\d+)"),
    }


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--worker", required=True)
    parser.add_argument("--model-dir", required=True)
    parser.add_argument("--repeats", type=int, default=1)
    args = parser.parse_args()

    body = corpus()
    results = []
    configurations = [(workers, threads) for workers in WORKER_COUNTS for threads in SCENE_THREADS]
    # The shipping default is the control: no concurrency environment at all.
    configurations.append((None, None))
    for workers, threads in configurations:
            samples = [
                run_once(args.worker, args.model_dir, workers, threads, body)
                for _ in range(args.repeats)
            ]
            results.append(
                {
                    "workers": workers,
                    "threads": threads,
                    "wall_s": statistics.median(sample["wall_s"] for sample in samples),
                    "cpu_pct": statistics.median(
                        sample["cpu_pct"] for sample in samples
                    ),
                    "max_rss_kb": max(sample["max_rss_kb"] for sample in samples),
                }
            )

    print("| workers | scene_threads | wall_s | cpu_pct | max_rss_kb |")
    print("| --- | --- | --- | --- | --- |")
    for row in results:
        workers = "default" if row["workers"] is None else row["workers"]
        threads = "default" if row["threads"] is None else row["threads"]
        print(
            f"| {workers} | {threads} | {row['wall_s']:.2f} | "
            f"{row['cpu_pct']:.0f} | {row['max_rss_kb']:.0f} |"
        )
    measured = [row for row in results if row["workers"] is not None]
    best = min(measured, key=lambda row: row["wall_s"])
    control = next(
        row for row in results if row["workers"] is None and row["threads"] is None
    )
    print(
        f"\nfastest: workers={best['workers']} scene_threads={best['threads']} "
        f"wall={best['wall_s']:.2f}s cpu={best['cpu_pct']:.0f}% "
        f"rss={best['max_rss_kb']:.0f}kB"
    )
    print(
        f"control/default: wall={control['wall_s']:.2f}s "
        f"cpu={control['cpu_pct']:.0f}% rss={control['max_rss_kb']:.0f}kB"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
