#!/usr/bin/env python3
"""Shared, dependency-free Rust source metrics for the repository tools.

Both `churn_hotspots.py` (BR-RES-02) and `structural_budget.py` (BR-RES-03)
measure production Rust with the same parser, so a function has one size and
one complexity everywhere. The numbers are review heuristics: they order work
and ratchet regressions, they are never presented as compiler output.
"""

from __future__ import annotations

import os
import re
import subprocess

def is_test_path(path: str) -> bool:
    """True for unit-test modules and integration-test files.

    The structural budget and the dead-code census must agree on what a test
    is; keeping the rule here gives both gates one owner.
    """
    parts = path.split("/")
    base = parts[-1]
    return "tests" in parts[:-1] or base.endswith("_tests.rs") or base.endswith("_test.rs")


RAW_START_RE = re.compile(r'b?r(#*)"')
CHAR_LITERAL_RE = re.compile(r"'(?:\\.|[^'\\])'")
FN_RE = re.compile(r"\bfn\s+([A-Za-z_][A-Za-z0-9_]*)")
DECISION_RE = re.compile(r"\b(?:if|while|for|match)\b|&&|\|\||=>|\?")


def strip_noise(text: str) -> str:
    """Blank comments, strings and char literals, preserving newlines."""
    out: list[str] = []
    i = 0
    n = len(text)
    while i < n:
        ch = text[i]
        nxt = text[i + 1] if i + 1 < n else ""
        if ch == "/" and nxt == "/":
            while i < n and text[i] != "\n":
                i += 1
            continue
        if ch == "/" and nxt == "*":
            i += 2
            while i + 1 < n and not (text[i] == "*" and text[i + 1] == "/"):
                if text[i] == "\n":
                    out.append("\n")
                i += 1
            i += 2
            continue
        if ch in "rb":
            raw = RAW_START_RE.match(text, i)
            if raw:
                hashes = raw.group(1)
                terminator = '"' + hashes
                i = raw.end()
                while i < n and not text.startswith(terminator, i):
                    if text[i] == "\n":
                        out.append("\n")
                    i += 1
                i += len(terminator)
                continue
        if ch == '"':
            i += 1
            while i < n:
                if text[i] == "\\":
                    i += 2
                    continue
                if text[i] == '"':
                    i += 1
                    break
                if text[i] == "\n":
                    out.append("\n")
                i += 1
            continue
        if ch == "'":
            m = CHAR_LITERAL_RE.match(text, i)
            if m:
                i = m.end()
                continue
            out.append(ch)
            i += 1
            continue
        out.append(ch)
        i += 1
    return "".join(out)


def matching(text: str, open_index: int, opener: str, closer: str) -> int:
    depth = 0
    for i in range(open_index, len(text)):
        if text[i] == opener:
            depth += 1
        elif text[i] == closer:
            depth -= 1
            if depth == 0:
                return i
    return len(text) - 1


def count_params(signature: str) -> int:
    """Count top-level parameters, ignoring `self` and nested generics/calls."""
    depth = 0
    params = 0
    current = ""
    for ch in signature:
        if ch in "(<[":
            depth += 1
        elif ch in ")>]":
            depth -= 1
        elif ch == "," and depth == 1:
            if current.strip() and current.strip() != "self":
                params += 1
            current = ""
            continue
        current += ch
    if current.strip() and current.strip() != "self":
        params += 1
    return params


def cognitive_complexity(body: str) -> int:
    """Nesting-weighted decision count (Sonar-style approximation)."""
    score = 0
    depth = 0
    i = 0
    n = len(body)
    while i < n:
        ch = body[i]
        if ch == "{":
            depth += 1
            i += 1
            continue
        if ch == "}":
            depth = max(0, depth - 1)
            i += 1
            continue
        m = re.match(r"(?:else\s+)?if\b|\bfor\b|\bwhile\b|\bmatch\b|&&|\|\|", body[i:])
        if m:
            score += 1 + depth
            i += m.end()
            continue
        i += 1
    return score


class FunctionMetrics:
    __slots__ = ("name", "line", "loc", "cc", "cognitive", "params")

    def __init__(self, name: str, line: int, loc: int, cc: int, cognitive: int, params: int):
        self.name = name
        self.line = line
        self.loc = loc
        self.cc = cc
        self.cognitive = cognitive
        self.params = params

    def as_dict(self) -> dict:
        return {
            "name": self.name,
            "line": self.line,
            "loc": self.loc,
            "cc": self.cc,
            "cognitive": self.cognitive,
            "params": self.params,
        }


def file_loc(path: str) -> int:
    with open(path, "r", encoding="utf-8", errors="replace") as fh:
        raw = fh.read()
    return raw.count("\n") + (0 if raw.endswith("\n") else 1)


def functions(path: str) -> list[FunctionMetrics]:
    """Parse every free method/function body in one Rust file."""
    with open(path, "r", encoding="utf-8", errors="replace") as fh:
        raw = fh.read()
    clean = strip_noise(raw)
    result: list[FunctionMetrics] = []
    for match in FN_RE.finditer(clean):
        paren = clean.find("(", match.end())
        if paren < 0:
            continue
        paren_end = matching(clean, paren, "(", ")")
        brace = clean.find("{", paren_end)
        if brace < 0:
            continue
        # A trait declaration or an `fn` mention in a macro has no body before
        # the next `;`; require the brace to precede the terminator.
        semi = clean.find(";", paren_end)
        if 0 <= semi < brace:
            continue
        end = matching(clean, brace, "{", "}")
        body = clean[brace : end + 1]
        signature = clean[paren : paren_end + 1]
        result.append(
            FunctionMetrics(
                name=match.group(1),
                line=clean.count("\n", 0, match.start()) + 1,
                loc=body.count("\n") + 1,
                cc=1 + len(DECISION_RE.findall(body)),
                cognitive=cognitive_complexity(body),
                params=count_params(signature),
            )
        )
    return result


def production_files(root: str) -> list[str]:
    """Every tracked production Rust file, as a repo-relative path."""
    # CI runs in a container whose checkout is owned by a different uid than
    # the process, so the runner's safe.directory setting is not visible here.
    out = subprocess.run(
        ["git", "-c", "safe.directory=*", "-C", root, "ls-files", "--", "*.rs"],
        check=True,
        capture_output=True,
        text=True,
    ).stdout
    return sorted(
        p for p in out.splitlines() if re.match(r"^[^/]+/src/.+\.rs$", p)
    )


def crate_of(path: str) -> str:
    return path.split("/", 1)[0]


def abs_path(root: str, path: str) -> str:
    return os.path.join(root, path)
