#!/usr/bin/env python3
"""Rank BrainRust production files by churn x size x complexity.

The ranking answers one question the audits left open: *which* file deserves a
refactor now, given how often it changes, how large it is and how much
branching it carries. It is dependency-free (Python stdlib plus `git`) so it
runs in CI and offline. Metrics come from `tools/rust_metrics.py`, the same
parser the structural budget gate uses.

Measurements are exhaustive over the selected window, not sampled:

* churn   -- commits in the window that touched the file (merges included)
* authors -- distinct commit authors in the window
* loc     -- physical lines in the file
* cc      -- highest function cyclomatic complexity (review heuristic)

Usage:
    python3 tools/churn_hotspots.py                       # whole history
    python3 tools/churn_hotspots.py --commits 150         # last 150 commits
    python3 tools/churn_hotspots.py --days 90             # last 90 days
    python3 tools/churn_hotspots.py --format json --top 30
"""

from __future__ import annotations

import argparse
import json
import os
import re
import subprocess
import sys
from dataclasses import dataclass, field

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import rust_metrics  # noqa: E402

REPO_ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))

# Only production Rust under a crate's `src/` competes: tests and fixtures are
# measured by the test suite, not by a refactor budget.
SOURCE_RE = re.compile(r"^[^/]+/src/.+\.rs$")


@dataclass
class FileStats:
    path: str
    loc: int = 0
    max_cc: int = 0
    max_fn_loc: int = 0
    max_fn: str = ""
    churn: int = 0
    authors: set[str] = field(default_factory=set)

    @property
    def author_count(self) -> int:
        return len(self.authors)


def git(*args: str) -> str:
    # Keep the tool usable on container checkouts with a foreign owner.
    return subprocess.run(
        ["git", "-c", "safe.directory=*", "-C", REPO_ROOT, *args],
        check=True,
        capture_output=True,
        text=True,
    ).stdout


def window_rev(args: argparse.Namespace) -> str:
    if args.days:
        return f"--since={args.days} days ago"
    if args.commits:
        return f"-{args.commits}"
    return "HEAD"


def collect_churn(rev: str) -> dict[str, FileStats]:
    """Map production files to commit count and distinct authors in the window."""
    fmt = "%H%x1f%an%x1e"
    # `-m` makes merge commits list their files; without it `--name-only`
    # silently drops every merge, undercounting the central files this ranking
    # exists to find. A merge repeats its header once per parent, so the
    # (commit, path) pair is deduplicated.
    out = git("log", rev, "-m", "--pretty=format:" + fmt, "--name-only", "--", "*.rs")
    stats: dict[str, FileStats] = {}
    last_sha = ""
    author = ""
    seen: set[str] = set()
    for raw in out.splitlines():
        if "\x1f" in raw:
            sha, name = raw.split("\x1f", 1)
            author = name.rstrip("\x1e")
            if sha != last_sha:
                last_sha = sha
                seen = set()
            continue
        path = raw.strip()
        if not path or not SOURCE_RE.match(path) or path in seen:
            continue
        seen.add(path)
        entry = stats.setdefault(path, FileStats(path=path))
        entry.churn += 1
        entry.authors.add(author)
    return stats


def percentile(values: list[float]) -> list[float]:
    """Mid-rank percentile in [0, 1]; ties receive the same value."""
    if not values:
        return []
    order = sorted(range(len(values)), key=lambda i: values[i])
    ranks = [0.0] * len(values)
    i = 0
    while i < len(order):
        j = i
        while j + 1 < len(order) and values[order[j + 1]] == values[order[i]]:
            j += 1
        mid = (i + j) / 2.0
        pct = mid / (len(values) - 1) if len(values) > 1 else 1.0
        for k in range(i, j + 1):
            ranks[order[k]] = pct
        i = j + 1
    return ranks


def tracked_files() -> set[str]:
    """Files present at HEAD; a path deleted in history has nothing to refactor."""
    return set(rust_metrics.production_files(REPO_ROOT))


def rank(args: argparse.Namespace) -> list[dict]:
    existing = tracked_files()
    churn = {
        path: entry
        for path, entry in collect_churn(window_rev(args)).items()
        if path in existing
    }
    for path, entry in churn.items():
        entry.loc = rust_metrics.file_loc(rust_metrics.abs_path(REPO_ROOT, path))
        fns = rust_metrics.functions(rust_metrics.abs_path(REPO_ROOT, path))
        if fns:
            hottest = max(fns, key=lambda f: (f.cc, f.loc))
            entry.max_cc = hottest.cc
            entry.max_fn_loc = hottest.loc
            entry.max_fn = hottest.name

    entries = sorted(churn.values(), key=lambda e: e.path)
    churn_pct = percentile([float(e.churn) for e in entries])
    size_pct = percentile([float(e.loc) for e in entries])
    cc_pct = percentile([float(e.max_cc) for e in entries])

    rows = []
    for entry, cp, sp, xp in zip(entries, churn_pct, size_pct, cc_pct):
        rows.append(
            {
                "path": entry.path,
                "commits": entry.churn,
                "authors": entry.author_count,
                "loc": entry.loc,
                "max_cc": entry.max_cc,
                "max_fn": entry.max_fn,
                "max_fn_loc": entry.max_fn_loc,
                "score": round(cp * sp * xp, 6),
            }
        )
    rows.sort(key=lambda r: (-r["score"], -r["commits"], -r["loc"], r["path"]))
    return rows[: args.top]


def as_markdown(rows: list[dict], window: str) -> str:
    lines = [
        "| # | File | Commits | Authors | LOC | Max CC | Hot function | Score |",
        "| ---: | --- | ---: | ---: | ---: | ---: | --- | ---: |",
    ]
    for i, row in enumerate(rows, 1):
        lines.append(
            "| {i} | `{path}` | {commits} | {authors} | {loc} | {cc} | `{fn}` | {score:.4f} |".format(
                i=i,
                path=row["path"],
                commits=row["commits"],
                authors=row["authors"],
                loc=row["loc"],
                cc=row["max_cc"],
                fn=row["max_fn"] or "-",
                score=row["score"],
            )
        )
    lines.append("")
    lines.append(f"Window: {window}. Score = churn pct x size pct x max-CC pct.")
    return "\n".join(lines)


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--commits", type=int, default=0, help="only the last N commits")
    parser.add_argument("--days", type=int, default=0, help="only commits from the last N days")
    parser.add_argument("--top", type=int, default=20)
    parser.add_argument("--format", choices=["markdown", "json"], default="markdown")
    args = parser.parse_args(argv)
    if args.commits and args.days:
        parser.error("--commits and --days are mutually exclusive")

    rows = rank(args)
    window = (
        f"last {args.commits} commits"
        if args.commits
        else f"last {args.days} days"
        if args.days
        else "whole history"
    )
    if args.format == "json":
        print(json.dumps({"window": window, "rows": rows}, indent=2, sort_keys=True))
    else:
        print(as_markdown(rows, window))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
