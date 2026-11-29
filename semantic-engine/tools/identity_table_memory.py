#!/usr/bin/env python3
"""Measure the identity-table memory win on a long script (BR-AUDIT-18).

The v3 wire still carries one accumulated identity array per scene, so the
*bytes* must not change. What changes is the decoded heap: before the refactor
every scene owned a full copy of the accumulated registry; now the scenes share
immutable record versions and the manifest holds one table.

Run the same corpus through a pre-refactor and a post-refactor binary and
compare peak RSS:

    python3 semantic-engine/tools/identity_table_memory.py \
        --before /tmp/semantic-engine-before-identity \
        --after target/release/semantic-engine \
        --model-dir .tmp/udpipe-models --scenes 50

The generated corpus is deterministic; each scene introduces three new people
and repeats one anchor, which is the quadratic-copy shape the audit describes.
"""

import argparse
import json
import os
import re
import subprocess
import tempfile

FIRST = [
    "Alberto", "Andrea", "Chiara", "Davide", "Elena", "Fabio", "Giulia",
    "Lorenzo", "Marta", "Nicola", "Ornella", "Paolo", "Rita", "Stefano",
    "Teresa", "Umberto", "Valentina", "Walter", "Yara", "Zeno",
]
LAST = [
    "Stasi", "Sempio", "Rossi", "Bianchi", "Conti", "Ferrari", "Greco",
    "Lombardi", "Marino", "Moretti", "Neri", "Pagani", "Rinaldi", "Romano",
    "Sala", "Testa", "Valle", "Vitale", "Zanetti", "Zito",
]
ANCHOR = "Alberto Stasi"


def person(index: int) -> str:
    return f"{FIRST[index % len(FIRST)]} {LAST[(index // len(FIRST)) % len(LAST)]}"


def scene(index: int) -> str:
    introduced = [person(index * 3 + offset) for offset in range(3)]
    return (
        f"{ANCHOR} ha incontrato {introduced[0]}, {introduced[1]} e "
        f"{introduced[2]} a Milano il {3 + index % 25} marzo 2024. "
        f"{introduced[0]} ha illustrato il piano da 42 milioni di euro. "
        f"{introduced[1]} ha chiesto un incontro con la procura di Torino. "
        f"{introduced[2]} ha firmato il verbale insieme al sindaco. "
        f"Secondo il rapporto, il reddito medio è cresciuto del 12 per cento. "
        f"{ANCHOR} ha confermato che il prossimo incontro sarà a Roma."
    )


def request(scenes: int) -> str:
    payload = {
        "operation": "analyze_script",
        "language": "it",
        "manifest_version": "v3",
        "scenes": [
            {"scene_id": f"s{index + 1}", "text": scene(index)}
            for index in range(scenes)
        ],
    }
    return json.dumps(payload) + "\n"


def measure(worker: str, model_dir: str, body: str) -> tuple[float, int]:
    env = dict(os.environ)
    env["VISUALNER_MODEL_DIR"] = model_dir
    env["SEMANTIC_ENGINE_WORKERS"] = "1"
    env["SEMANTIC_SCENE_THREADS"] = "1"
    env.pop("SEMANTIC_CACHE_DIR", None)
    completed = subprocess.run(
        ["/usr/bin/time", "-v", worker],
        input=body,
        text=True,
        capture_output=True,
        env=env,
        check=False,
    )
    if completed.returncode != 0:
        raise SystemExit(completed.stderr)
    lines = [line for line in completed.stdout.splitlines() if line.strip()]
    if len(lines) != 1 or '"ok":false' in lines[0]:
        raise SystemExit(f"unexpected worker output: {lines[:1]}")
    rss = re.search(r"Maximum resident set size \(kbytes\): (\d+)", completed.stderr)
    elapsed = re.search(
        r"Elapsed \(wall clock\) time \(h:mm:ss or m:ss\): ([\d:.]+)", completed.stderr
    )
    if not rss or not elapsed:
        raise SystemExit("missing /usr/bin/time fields")
    parts = [float(part) for part in elapsed.group(1).split(":")]
    seconds = 0.0
    for part in parts:
        seconds = seconds * 60.0 + part
    return seconds, int(rss.group(1))


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--before", required=True)
    parser.add_argument("--after", required=True)
    parser.add_argument("--model-dir", required=True)
    parser.add_argument("--scenes", type=int, action="append", default=None)
    args = parser.parse_args()
    scene_counts = args.scenes or [50, 200]

    print("| scenes | binary | wall_s | max_rss_kb |")
    print("| --- | --- | --- | --- |")
    for scenes in scene_counts:
        body = request(scenes)
        for label, worker in (("before", args.before), ("after", args.after)):
            seconds, rss = measure(worker, args.model_dir, body)
            print(f"| {scenes} | {label} | {seconds:.2f} | {rss} |")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
