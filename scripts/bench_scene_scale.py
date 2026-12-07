#!/usr/bin/env python3
"""BR-NEW-09: worker latency and RSS at 50 and 200 scenes.

Drives the release worker (`target/release/semantic-engine`) over one real
long-form gold script re-laid as 50 and 200 production-shaped scenes, and
reports per-request wall time (p50/p95) plus the worker's peak RSS.

The scene count is the only variable: the fixture is the real script cycled to
a fixed words-per-scene budget and cut into exactly 50 or 200 scene texts, so
the comparison measures scene-local overhead instead of a bigger corpus. The
report records the words per scene actually sent.

Usage:
    python3 scripts/bench_scene_scale.py \\
        --report docs/evidence/br-new-09-scene-scale-2026-12-07.json

Exit code 0 when every measurement completed; no performance threshold is
asserted here (BR-NEW-09 forbids one until the variance is known).
"""

from __future__ import annotations

import argparse
import json
import os
import platform
import statistics
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "scripts"))

from bench_scene_parallelism import NDJSONWorker, split_sentences, worker_env  # noqa: E402

DEFAULT_WORKER = ROOT / "target" / "release" / "semantic-engine"
DEFAULT_CORPUS = ROOT / "semantic-engine" / "fixtures" / "gold_multilingual" / "long_scripts"
DEFAULT_SCRIPT = "en_stadium_central.txt"
SCENE_TARGETS = (50, 200)
WARMUP_RUNS = 1
MEASURED_RUNS = 5
LANGUAGE = "en"


def fixture_words(text: str, scenes: int, words_per_scene: int) -> list[str]:
    """The script cycled to exactly `scenes * words_per_scene` words."""
    words = text.split()
    if not words:
        raise RuntimeError("empty fixture")
    target = scenes * words_per_scene
    cycled: list[str] = []
    while len(cycled) < target:
        cycled.extend(words)
    return cycled[:target]


def scene_bodies(words: list[str], scenes: int) -> list[str]:
    """The same words in the same order, cut into exactly `scenes` texts.

    Word-level chunking keeps the word count per scene identical across shapes,
    which is the point of the measurement: only the scene count changes. Each
    chunk is closed with a period so the analyzer still sees a sentence end.
    """
    per_scene, remainder = divmod(len(words), scenes)
    if remainder:
        raise RuntimeError("fixture words do not divide evenly into the scene count")
    bodies = [
        " ".join(words[index * per_scene : (index + 1) * per_scene]).rstrip(".") + "."
        for index in range(scenes)
    ]
    return bodies


def request_for(bodies: list[str]) -> dict:
    return {
        "operation": "analyze_script",
        "language": LANGUAGE,
        "scenes": [
            {"scene_id": f"s{index + 1:03d}", "text": body}
            for index, body in enumerate(bodies)
        ],
    }


def worker_rss_mb(pid: int) -> dict:
    """Current and peak RSS of the worker, from /proc/<pid>/status."""
    try:
        status = (Path("/proc") / str(pid) / "status").read_text(encoding="utf-8")
    except OSError:
        return {"rss_mb": None, "peak_rss_mb": None}
    fields = {}
    for line in status.splitlines():
        if line.startswith("VmRSS:") or line.startswith("VmHWM:"):
            key, value = line.split(":", 1)
            fields[key] = int(value.split()[0]) / 1024.0
    return {"rss_mb": fields.get("VmRSS"), "peak_rss_mb": fields.get("VmHWM")}


def measure_scene_scale(
    binary: Path, text: str, scenes: int, words_per_scene: int
) -> dict:
    bodies = scene_bodies(fixture_words(text, scenes, words_per_scene), scenes)
    request = request_for(bodies)
    worker = NDJSONWorker(binary, worker_env(threads=os.cpu_count() or 4, cache_dir=None))
    try:
        for _ in range(WARMUP_RUNS):
            response = worker.request(request)
            if not response.get("ok"):
                raise RuntimeError(f"worker refused the {scenes}-scene warmup")
        durations = []
        for _ in range(MEASURED_RUNS):
            started = time.monotonic()
            response = worker.request(request)
            durations.append(time.monotonic() - started)
            if not response.get("ok"):
                raise RuntimeError(f"worker refused a {scenes}-scene run")
        rss = worker_rss_mb(worker.p.pid)
    finally:
        worker.close()
    ordered = sorted(durations)
    return {
        "scenes": scenes,
        "words": sum(len(body.split()) for body in bodies),
        "runs": MEASURED_RUNS,
        "seconds": [round(value, 4) for value in durations],
        "p50_seconds": round(statistics.median(durations), 4),
        "p95_seconds": round(ordered[max(0, int(len(ordered) * 0.95) - 1)], 4),
        "ms_per_scene": round(statistics.median(durations) * 1000.0 / scenes, 3),
        **{key: round(value, 1) if value is not None else None for key, value in rss.items()},
    }


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--worker", type=Path, default=DEFAULT_WORKER)
    parser.add_argument("--corpus", type=Path, default=DEFAULT_CORPUS)
    parser.add_argument("--script", default=DEFAULT_SCRIPT)
    parser.add_argument(
        "--words-per-scene",
        type=int,
        default=20,
        help="words in every scene; identical across the 50/200 shapes",
    )
    parser.add_argument("--report", type=Path)
    args = parser.parse_args()

    if not args.worker.is_file():
        print(
            f"missing worker {args.worker}; build it with "
            "`cargo build --release -p semantic-engine`",
            file=sys.stderr,
        )
        return 2
    script = args.corpus / args.script
    if not script.is_file():
        print(f"missing fixture {script}", file=sys.stderr)
        return 2
    text = script.read_text(encoding="utf-8").strip()

    results = []
    for scenes in SCENE_TARGETS:
        row = measure_scene_scale(args.worker, text, scenes, args.words_per_scene)
        print(
            f"scenes={row['scenes']} words={row['words']} "
            f"p50={row['p50_seconds']:.2f}s p95={row['p95_seconds']:.2f}s "
            f"ms_per_scene={row['ms_per_scene']} "
            f"peak_rss_mb={row['peak_rss_mb']}",
            flush=True,
        )
        results.append(row)

    report = {
        "ticket": "BR-NEW-09",
        "date": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
        "host": {
            "platform": platform.platform(),
            "cpu_count": os.cpu_count(),
            "commit": subprocess.run(
                ["git", "-C", str(ROOT), "rev-parse", "HEAD"],
                capture_output=True,
                text=True,
                check=False,
            ).stdout.strip(),
        },
        "fixture": str(script.relative_to(ROOT)),
        "language": LANGUAGE,
        "words_per_scene": args.words_per_scene,
        "warmup_runs": WARMUP_RUNS,
        "measured_runs": MEASURED_RUNS,
        "measurements": results,
        "note": (
            "Wall time is the full analyze_script request with the models already "
            "loaded; RSS is the worker's VmHWM from /proc/<pid>/status after the "
            "timed runs. No threshold is asserted."
        ),
    }
    rendered = json.dumps(report, indent=2, ensure_ascii=False)
    if args.report:
        args.report.parent.mkdir(parents=True, exist_ok=True)
        args.report.write_text(rendered + "\n", encoding="utf-8")
        print(f"report: {args.report}", flush=True)
    else:
        print(rendered)
    return 0


if __name__ == "__main__":
    sys.exit(main())
