# Vendored overlay-v2 protocol contract

`manifest.json` and `fixtures/brainrust/*.json` are byte-for-byte copies of the
shared workspace contract at `<workspace>/contracts/overlay-v2`. They are kept
in this repository because `overlay-compiler/tests/overlay_plan_contract.rs`
must run in standalone CI checkouts, which do not contain the adjacent
workspace contract directory.

Refresh from the workspace root after a protocol change:

```sh
cp contracts/overlay-v2/manifest.json BrainRust/contracts/overlay-v2/manifest.json
cp contracts/overlay-v2/fixtures/brainrust/*.json BrainRust/contracts/overlay-v2/fixtures/brainrust/
```

The test reads these files directly and compiles every declared fixture, so a
stale copy cannot pass as a skipped or vacuous check.
