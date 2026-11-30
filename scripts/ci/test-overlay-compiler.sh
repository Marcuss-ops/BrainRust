#!/usr/bin/env bash
# Run the complete overlay-compiler suite without sharing BrainRust/target.
#
# `cargo test -p overlay-compiler` combines the lib/integration tests with the
# rustdoc doctest phase. When another Cargo build shares the workspace target
# directory, it can replace an rlib between Cargo's fingerprint check and
# rustdoc's `--extern` use; rustdoc then fails with "extern location ... does
# not exist" even though the source and tests are fine.
#
# This runner keeps the exact combined command (lib + integration + doctests)
# but points Cargo at a persistent, package-scoped target directory. Set
# OVERLAY_COMPILER_TARGET_DIR to override it. Extra arguments are forwarded.
set -Eeuo pipefail

ROOT="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)"
TARGET_DIR="${OVERLAY_COMPILER_TARGET_DIR:-$ROOT/target/overlay-compiler-test}"

mkdir -p "$TARGET_DIR"
cd "$ROOT"

exec cargo test -p overlay-compiler --locked --target-dir "$TARGET_DIR" "$@"
