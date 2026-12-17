#!/usr/bin/env python3
"""Dead code census with a downward ratchet.

Three classes are measured, because they need different treatment:

1. **Unreachable private items** -- rustc's `dead_code` diagnostics, collected
   from `cargo check --message-format=json`. This is the gated class.
2. **Unused dependencies** -- `cargo udeps`, when the subcommand is installed.
   Reported, not gated: it needs a nightly toolchain that CI does not pin.
3. **Public API without a consumer in this workspace** -- a reference scan.
   Reported, not gated: the PipelineGen Go worker is an external consumer, so
   an unreferenced `pub` item here is a *candidate*, not a proven dead item.

The baseline is per item, not just per count: removing item A and adding item B
does not cancel out. A baseline entry that disappears is allowed (the code was
cleaned) and pruned by `--update`.

Usage:
    python3 tools/dead_code_census.py --check
    python3 tools/dead_code_census.py --report
    python3 tools/dead_code_census.py --update
"""

from __future__ import annotations

import argparse
import json
import os
import re
import shutil
import subprocess
import sys

REPO_ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
BASELINE = os.path.join(REPO_ROOT, "tools", "dead_code_baseline.json")

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import rust_metrics  # noqa: E402

SYMBOL_RE = re.compile(
    r"(?:function|struct|enum|field|method|variant|constant|type alias|"
    r"associated function|union|static|trait|associated type)\s+`([^`]+)`\s+is never"
)
# Only a real attribute counts: a commented-out one must not look documented.
ALLOW_RE = re.compile(r"^\s*#\[allow\(dead_code\)\]")
PUB_RE = re.compile(
    r"^\s*pub(?:\([^)]*\))?\s+(?:async\s+)?(?:fn|struct|enum|trait|const|static|type)\s+([A-Za-z_][A-Za-z0-9_]*)"
)
ALLOWED_CLASSES = {"compat", "oracle", "remove"}
CLASS_MOTIVATIONS = {
    "compat": "Wire or FFI surface the compiler cannot see on this target set.",
    "oracle": "Shared test oracle compiled into every topic binary.",
    "remove": "Reviewed at adoption; must be deleted rather than kept.",
}


def run(cmd: list[str], cwd: str = REPO_ROOT) -> subprocess.CompletedProcess:
    return subprocess.run(cmd, cwd=cwd, capture_output=True, text=True)


def rust_files() -> list[str]:
    # Container CI checkouts are owned by another uid; pass the exemption on
    # the command line instead of relying on the runner's global git config.
    out = run(["git", "-c", "safe.directory=*", "ls-files", "--", "*.rs"]).stdout
    return [p for p in out.splitlines() if p]


def dead_code_items() -> list[dict]:
    """Collect rustc `dead_code` diagnostics, deduplicated across targets."""
    proc = run(
        ["cargo", "check", "--workspace", "--all-targets", "--locked", "--message-format=json"]
    )
    if proc.returncode != 0:
        raise SystemExit(
            "cargo check failed; fix the build before the census\n" + proc.stderr[-2000:]
        )
    items: dict[tuple[str, int, str, str], dict] = {}
    for line in proc.stdout.splitlines():
        try:
            event = json.loads(line)
        except json.JSONDecodeError:
            continue
        message = event.get("message")
        if not message or (message.get("code") or {}).get("code") != "dead_code":
            continue
        text = message.get("message", "")
        span = (message.get("spans") or [{}])[0]
        file = span.get("file_name", "")
        if not file.startswith("../"):
            file = os.path.normpath(file)
        else:
            file = os.path.normpath(file)
        if file.startswith(".."):
            continue
        line_no = span.get("line_start", 0)
        name = (SYMBOL_RE.search(text) or [None, text])[1]
        crate = file.split("/", 1)[0]
        key = (file, line_no, name, text)
        items.setdefault(
            key,
            {
                "crate": crate,
                "file": file,
                "line": line_no,
                "symbol": name,
                "message": text,
                "class": "oracle" if rust_metrics.is_test_path(file) else "compat",
            },
        )
    return sorted(items.values(), key=lambda i: (i["file"], i["line"], i["symbol"]))


def allow_attrs() -> list[dict]:
    """Every `#[allow(dead_code)]` and whether a written motivation precedes it."""
    found = []
    for path in rust_files():
        with open(os.path.join(REPO_ROOT, path), "r", encoding="utf-8", errors="replace") as fh:
            lines = fh.read().splitlines()
        for index, line in enumerate(lines):
            if not ALLOW_RE.search(line):
                continue
            window = "\n".join(lines[max(0, index - 3) : index])
            documented = "//" in window or "///" in window
            found.append(
                {
                    "file": path,
                    "line": index + 1,
                    "documented": documented,
                }
            )
    return found


def unused_deps() -> tuple[bool, list[str]]:
    if shutil.which("cargo") is None:
        return False, []
    probe = run(["cargo", "+nightly", "udeps", "--version"])
    if probe.returncode != 0:
        return False, []
    proc = run(["cargo", "+nightly", "udeps", "--workspace", "--all-targets", "--locked"])
    if proc.returncode not in (0, 1):
        return False, []
    unused = [
        line.strip()
        for line in (proc.stdout + proc.stderr).splitlines()
        if "unused" in line.lower() and "->" in line
    ]
    return True, unused


def unreferenced_public() -> list[dict]:
    """Public items whose identifier has no other reference in this workspace."""
    files = rust_files()
    corpus = {}
    for path in files:
        with open(os.path.join(REPO_ROOT, path), "r", encoding="utf-8", errors="replace") as fh:
            corpus[path] = fh.read()
    results = []
    for path, text in corpus.items():
        if not re.match(r"^[^/]+/src/", path):
            continue
        for match in PUB_RE.finditer(text):
            name = match.group(1)
            if len(name) <= 3 or name in {"new", "default", "from", "fmt", "drop", "clone", "main"}:
                continue
            pattern = re.compile(r"\b" + re.escape(name) + r"\b")
            references = sum(len(pattern.findall(body)) for body in corpus.values())
            # One occurrence is the definition itself. Trait impls and derives
            # can reference the name once more, so require >1 to be safe.
            if references <= 1:
                results.append({"file": path, "symbol": name})
    return sorted(results, key=lambda r: (r["file"], r["symbol"]))


def load_baseline(path: str) -> dict:
    if not os.path.exists(path):
        return {"version": 1, "items": []}
    with open(path, "r", encoding="utf-8") as fh:
        data = json.load(fh)
    data.setdefault("version", 1)
    data.setdefault("items", [])
    return data


def key(item: dict) -> tuple:
    return (item["file"], item["line"], item["symbol"])


def check(items: list[dict], baseline: dict, attrs: list[dict]) -> list[str]:
    errors: list[str] = []
    known = {key(i): i for i in baseline.get("items", [])}

    for item in baseline.get("items", []):
        if item.get("class") not in ALLOWED_CLASSES:
            errors.append(f"{item['file']}:{item['line']} {item['symbol']}: invalid class")
        if not item.get("motivation", "").strip():
            errors.append(f"{item['file']}:{item['line']} {item['symbol']}: no motivation")

    measured = {key(i): i for i in items}
    for item in items:
        entry = known.get(key(item))
        if entry is None:
            errors.append(
                f"{item['file']}:{item['line']} {item['symbol']}: new dead item ({item['message']})"
            )
        elif entry.get("class") == "remove":
            errors.append(
                f"{item['file']}:{item['line']} {item['symbol']}: remove candidate is still present"
            )

    for attr in attrs:
        if not attr["documented"]:
            errors.append(
                f"{attr['file']}:{attr['line']}: #[allow(dead_code)] has no written motivation above it"
            )
    return errors


def build_baseline(items: list[dict], previous: dict) -> dict:
    prior = {key(i): i for i in previous.get("items", [])}
    entries = []
    for item in items:
        old = prior.get(key(item), {})
        cls = old.get("class") or item["class"]
        entries.append(
            {
                "file": item["file"],
                "line": item["line"],
                "symbol": item["symbol"],
                "crate": item["crate"],
                "class": cls,
                "motivation": old.get("motivation") or CLASS_MOTIVATIONS[cls],
            }
        )
    return {"version": 1, "items": entries}


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true", help="fail on a new dead item")
    parser.add_argument("--report", action="store_true", help="print every class")
    parser.add_argument("--update", action="store_true", help="rewrite the baseline")
    parser.add_argument("--baseline", default=BASELINE)
    args = parser.parse_args(argv)

    items = dead_code_items()
    attrs = allow_attrs()
    baseline = load_baseline(args.baseline)

    if args.update:
        updated = build_baseline(items, baseline)
        with open(args.baseline, "w", encoding="utf-8") as fh:
            json.dump(updated, fh, indent=2, sort_keys=True)
            fh.write("\n")
        print(f"wrote {args.baseline} ({len(updated['items'])} items)")
        return 0

    if args.report:
        # The reference scan is O(pub items x files) and the udeps probe spawns
        # cargo; both exist for the human report, not for the gate.
        deps_available, deps = unused_deps()
        public = unreferenced_public()
        print(f"unreachable private items: {len(items)}")
        for item in items:
            print(f"  {item['file']}:{item['line']} {item['symbol']} -- {item['message']}")
        print(f"#[allow(dead_code)]: {len(attrs)} ({sum(1 for a in attrs if a['documented'])} documented)")
        for attr in attrs:
            mark = "ok" if attr["documented"] else "MISSING MOTIVATION"
            print(f"  {attr['file']}:{attr['line']} -- {mark}")
        if deps_available:
            print(f"unused dependencies: {len(deps)}")
            for line in deps:
                print(f"  {line}")
        else:
            print("unused dependencies: unavailable (cargo-udeps is not installed)")
        print(f"public items with no workspace reference: {len(public)} (candidates, external consumers not visible)")
        for entry in public:
            print(f"  {entry['file']} {entry['symbol']}")
        for error in check(items, baseline, attrs):
            print(f"error: {error}")
        return 0

    errors = check(items, baseline, attrs)
    for error in errors:
        print(f"error: {error}")
    if errors:
        print(f"dead code census: {len(errors)} violation(s)")
        return 1
    print(f"dead code census: ok ({len(items)} frozen items, {len(attrs)} documented allows)")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
