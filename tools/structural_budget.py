#!/usr/bin/env python3
"""Structural budget gate: file, function, complexity and parameter limits.

A file may not grow past the error threshold, and a function may not exceed the
error thresholds for length, cyclomatic complexity, cognitive complexity or
parameter count. Existing violations are frozen in
`tools/structural_budget_baseline.json`; the check fails when:

* a violation appears that the baseline does not know about;
* a baselined violation grows past its recorded value;
* a baseline entry no longer corresponds to a real file/function;
* an exception lacks a written motivation or an owner.

The thresholds live in this file, not in the baseline: raising one is a code
change under review, never a JSON edit that unblocks a PR. Warnings (the lower
thresholds) are printed but do not fail the build.

Usage:
    python3 tools/structural_budget.py --check     # CI
    python3 tools/structural_budget.py --report    # full measurement
    python3 tools/structural_budget.py --update    # rewrite the baseline
"""

from __future__ import annotations

import argparse
import json
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import rust_metrics  # noqa: E402

REPO_ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
BASELINE = os.path.join(REPO_ROOT, "tools", "structural_budget_baseline.json")

# (warning, error). The error row is the gate; the warning row is a review cue.
LIMITS = {
    "file_loc": (500, 800),
    "fn_loc": (60, 100),
    "cc": (15, 30),
    "cognitive": (15, 25),
    "params": (5, 8),
}


def is_test_module(path: str) -> bool:
    """Unit-test modules live under `src/` but are not production surface."""
    parts = path.split("/")
    base = parts[-1]
    return "tests" in parts[:-1] or base.endswith("_tests.rs") or base.endswith("_test.rs")


def measure() -> dict[str, dict]:
    """Return {path: {"loc": int, "functions": {name: metrics}}}."""
    measured: dict[str, dict] = {}
    for path in rust_metrics.production_files(REPO_ROOT):
        if is_test_module(path):
            continue
        absolute = rust_metrics.abs_path(REPO_ROOT, path)
        measured[path] = {
            "loc": rust_metrics.file_loc(absolute),
            "functions": {f.name: f for f in rust_metrics.functions(absolute)},
        }
    return measured


def load_baseline(path: str) -> dict:
    if not os.path.exists(path):
        return {"version": 1, "exceptions": {}}
    with open(path, "r", encoding="utf-8") as fh:
        data = json.load(fh)
    data.setdefault("version", 1)
    data.setdefault("exceptions", {})
    return data


def metric_value(fn, metric: str) -> int:
    return fn.loc if metric == "fn_loc" else getattr(fn, metric)


def as_record(fn) -> dict:
    return {
        "fn_loc": fn.loc,
        "cc": fn.cc,
        "cognitive": fn.cognitive,
        "params": fn.params,
    }


CRATE_OWNERS = {
    "overlay-compiler": (
        "overlay-compiler",
        "Editorial planner surface frozen at adoption 2026-11-29; any split needs the "
        "golden parity of the overlay plan (BR-HOT-01, BR-RES-05).",
    ),
    "semantic-core": (
        "semantic-core",
        "Legacy extractive/editorial branches stay until the parity corpus of BR-HOT-01 "
        "can prove an equivalence-preserving extraction.",
    ),
    "semantic-engine": (
        "semantic-engine",
        "Stage orchestration frozen at adoption 2026-11-29; per-stage work is tracked by "
        "BR-RES-08 and the complexity splits by BR-HOT-01.",
    ),
    "visualner": (
        "visualner",
        "Lexical scanners are declarative tables; BR-HOT-01 forbids splitting them "
        "without a corpus, so the measured value is frozen.",
    ),
    "pipelinegen-muscles": (
        "pipelinegen-muscles",
        "Worker transforms frozen at adoption 2026-11-29; outcome semantics are handled "
        "by BR-RES-07 before any structural split.",
    ),
}
DEFAULT_OWNER = (
    "workspace",
    "Cohesive module frozen at adoption 2026-11-29 by BR-RES-03; the value may only "
    "shrink, never grow.",
)


def owner_and_motivation(path: str, previous: dict) -> tuple[str, str]:
    if previous.get("owner") and previous.get("motivation"):
        return previous["owner"], previous["motivation"]
    return CRATE_OWNERS.get(path.split("/", 1)[0], DEFAULT_OWNER)


def build_baseline(measured: dict[str, dict], previous: dict) -> dict:
    """Freeze every current error-level violation, keeping prior annotations."""
    previous_exc = previous.get("exceptions", {})
    exceptions: dict[str, dict] = {}
    for path, file in sorted(measured.items()):
        prior_file = previous_exc.get(path, {})
        file_violates = file["loc"] > LIMITS["file_loc"][1]
        fn_violations = {
            name: fn
            for name, fn in file["functions"].items()
            if fn.loc > LIMITS["fn_loc"][1]
            or fn.cc > LIMITS["cc"][1]
            or fn.cognitive > LIMITS["cognitive"][1]
            or fn.params > LIMITS["params"][1]
        }
        if not file_violates and not fn_violations:
            continue
        owner, motivation = owner_and_motivation(path, prior_file)
        entry = {"owner": owner, "motivation": motivation}
        if file_violates:
            entry["file_loc"] = file["loc"]
        if fn_violations:
            entry["functions"] = {}
            for name, fn in sorted(fn_violations.items()):
                prior_fn = prior_file.get("functions", {}).get(name, {})
                record = as_record(fn)
                # Never widen a prior freeze: the ratchet only moves down.
                if prior_fn:
                    record = {k: min(record[k], prior_fn.get(k, record[k])) for k in record}
                entry["functions"][name] = record
        exceptions[path] = entry
    return {"version": 1, "exceptions": exceptions}


def check(measured: dict[str, dict], baseline: dict) -> list[str]:
    errors: list[str] = []
    exceptions = baseline.get("exceptions", {})

    for path, entry in exceptions.items():
        if not entry.get("owner", "").strip():
            errors.append(f"{path}: exception has no owner")
        if not entry.get("motivation", "").strip():
            errors.append(f"{path}: exception has no motivation")
        if path not in measured:
            errors.append(f"{path}: baseline entry refers to a file that no longer exists")

    for path, file in sorted(measured.items()):
        entry = exceptions.get(path, {})
        allowed_file = entry.get("file_loc")
        if file["loc"] > LIMITS["file_loc"][1]:
            if allowed_file is None:
                errors.append(
                    f"{path}: {file['loc']} LOC exceeds {LIMITS['file_loc'][1]} and is not in the baseline"
                )
            elif file["loc"] > allowed_file:
                errors.append(
                    f"{path}: {file['loc']} LOC grew past the frozen {allowed_file}"
                )

        allowed_fns = entry.get("functions", {})
        for name, fn in sorted(file["functions"].items()):
            breach = []
            for metric, (_, limit) in LIMITS.items():
                if metric == "file_loc":
                    continue
                value = metric_value(fn, metric)
                if value > limit:
                    breach.append((metric, value, limit))
            if not breach:
                continue
            allowed = allowed_fns.get(name)
            if allowed is None:
                detail = ", ".join(f"{m}={v}>{l}" for m, v, l in breach)
                errors.append(f"{path}:{fn.line} {name}: new violation ({detail})")
                continue
            for metric, value, _ in breach:
                frozen = allowed.get(metric)
                if frozen is None:
                    errors.append(f"{path}:{name}: {metric} violation not frozen")
                elif value > frozen:
                    errors.append(
                        f"{path}:{name}: {metric} grew past the frozen {frozen} (now {value})"
                    )

    # Baseline entries for functions that were renamed or removed are dead
    # weight: they would let a future function with the old name pass.
    for path, entry in exceptions.items():
        if path not in measured:
            continue
        for name in entry.get("functions", {}):
            if name not in measured[path]["functions"]:
                errors.append(f"{path}: baseline function {name} no longer exists")
    return errors


def warnings(measured: dict[str, dict]) -> list[str]:
    notes: list[str] = []
    for path, file in sorted(measured.items()):
        if LIMITS["file_loc"][0] < file["loc"] <= LIMITS["file_loc"][1]:
            notes.append(f"{path}: {file['loc']} LOC (warning > {LIMITS['file_loc'][0]})")
        for name, fn in sorted(file["functions"].items()):
            for metric, (warn, _) in LIMITS.items():
                if metric == "file_loc":
                    continue
                value = metric_value(fn, metric)
                if warn < value <= LIMITS[metric][1]:
                    notes.append(
                        f"{path}:{fn.line} {name}: {metric}={value} (warning > {warn})"
                    )
    return notes


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true", help="fail on regressions (default)")
    parser.add_argument("--report", action="store_true", help="print measurements, never fail")
    parser.add_argument("--update", action="store_true", help="rewrite the baseline")
    parser.add_argument("--baseline", default=BASELINE)
    args = parser.parse_args(argv)

    measured = measure()
    baseline = load_baseline(args.baseline)

    if args.update:
        updated = build_baseline(measured, baseline)
        with open(args.baseline, "w", encoding="utf-8") as fh:
            json.dump(updated, fh, indent=2, sort_keys=True)
            fh.write("\n")
        print(f"wrote {args.baseline} ({len(updated['exceptions'])} exceptions)")
        return 0

    if args.report:
        print(f"{len(measured)} production files measured")
        for error in check(measured, baseline):
            print(f"error: {error}")
        for note in warnings(measured):
            print(f"warning: {note}")
        return 0

    errors = check(measured, baseline)
    for error in errors:
        print(f"error: {error}")
    if errors:
        print(f"structural budget: {len(errors)} violation(s)")
        return 1
    print(f"structural budget: ok ({len(measured)} production files)")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
