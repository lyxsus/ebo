#!/usr/bin/env bash
# Check the two concrete CPU schedules in addition to the library theorems.
set -euo pipefail
cd "$(dirname "$0")/.."
scratch=$(mktemp -d)
trap 'rm -rf "$scratch"' EXIT
cargo test --locked -p ebo-runtime --no-default-features --test reactive_parallel "$@" -- --nocapture > "$scratch/trace"
printf 'import Ebo.Reactive\nopen Ebo.Reactive\n' > "$scratch/Observed.lean"
for workers in 1 2; do
    pattern="^example : check .* = true := by decide -- workers=$workers$"
    test "$(grep -c "$pattern" "$scratch/trace")" = 1
    grep "$pattern" "$scratch/trace" | tee -a "$scratch/Observed.lean"
done
cd lean
lake build Ebo.Audit
lake env lean "$scratch/Observed.lean"
