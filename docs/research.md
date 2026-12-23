# Reproducing the Ebo experiments

The question is whether a replacement preserves the observations a caller needs.
These are deterministic examples and small CPU comparisons. They do not estimate
performance on unseen models or production workloads.

[Vision & Research](https://lyxsus.github.io/ebo/vision.html) ·
[Public conformance runs](https://github.com/lyxsus/ebo/actions/workflows/neural.yml) ·
[Compiler runs](https://github.com/lyxsus/ebo/actions/workflows/compiler.yml)

## Reproduce from source

Use a clean checkout, stable Rust, uv and Python 3.12 on Linux or macOS.
Record the commit and tool versions alongside the output. No external model
weights, private data or API keys are required. The initial setup downloads dependencies.

```sh
set -e
git rev-parse HEAD
rustc -Vv
uv sync --locked --python 3.12 --group inference --group binary
.venv/bin/python -c 'import sys, torch; print(sys.version, torch.__version__)'
cargo build --locked --workspace
cargo test --locked -p ebo-cli --test adapters
export OMP_NUM_THREADS=1 MKL_NUM_THREADS=1 CUDA_VISIBLE_DEVICES=""
.venv/bin/python -m conformance.compare_adapters target/debug/ebo
.venv/bin/python -m conformance.compare_causal_training target/debug/ebo
.venv/bin/python -m conformance.compare_packing target/debug/ebo target/debug/ebo-skill-verify
```

The results below are local observations. Select a CI run for the exact revision,
environment, exit status and outputs from a clean Linux build.

## Equal predictions can hide different training behavior

The [quantizer test](../crates/ebo-cli/tests/adapters.rs) uses the same
input and Int4 quantizer with two explicit backward rules. Both produce
`[-7, 0, 2]`. For the sum of squares, the straight-through rule yields
`[-14, 0, 4]` and the zero rule yields `[0, 0, 0]`. These are chosen
surrogate rules. Neither result proves differentiability of rounding.

- [Adapter comparison](../conformance/compare_adapters.py) — 6 adapter and 4
  surrogate runs matched PyTorch after five steps. Packed codes and bytes
  matched exactly on 4 model matrices and 4 boundary matrices.
- [Causal training](../conformance/compare_causal_training.py) — all 33 states
  of the [small causal model](../examples/training/causal.ebo) matched the
  independent CPU reference for both losses, four matrices, gradients and
  AdamW moments. This includes initialization and 32 updates. The scripts
  specify the numerical tolerances. These checks do not cover GPU training.

## Transfer a finite controller

[Try the browser experiment](https://lyxsus.github.io/ebo/playground.html#skill).
The [fixture](../crates/ebo-cli/tests/fixtures/e183/main.ebo) has two
four-valued state components and four possible events. Each transition applies
four gathers to a 16-slot payload. The [browser extractor](../website/transfer.mjs)
labels slots 0 through 15 and runs the fixture's operation sequence on the
labels for every state and event. Each output label identifies a source slot.
The resulting table can process a new payload without consulting the operation
bank. The WebAssembly runtime executes the Ebo source for comparison.

1. Replay the original 24 events. The final state is `[0, 3]`.
2. Transfer to the new payload 100 through 115 and five events. Every state
   and payload must match. Edit the JSON and run again to vary the input.
3. Corrupt one route. Checking all rows detects row zero even when a selected
   trajectory skips it. The edit affects only a disposable copy.

The [native packing comparison](../conformance/compare_packing.py) tests a
different representation of the same controller. Across 203 partitions of
the output fields, the smallest searched record layout used 32 data bytes
and two records per lookup. The checker covered 64 transitions, 1,024 route
coordinates and 24 replay steps under three budget and reuse policies.
The 32 bytes exclude routes, the operation bank, source, metadata and evidence.
This is a minimum within the specified search space.

Both paths start from a supplied controller and bank. The state interface is
known, and actions cannot branch on payload values. A single tagged probe
would be insufficient if either assumption changed. These checks establish
neither extraction from arbitrary weights nor generalization to new tasks.

For scalar proof replay and same-host binary repeatability, follow the
[release checks](../CONTRIBUTING.md). Those checks cover a separate compiler
example and do not certify the training runtime.

## A bounded research core

[RCA](rca.md) separates an observable world graph, uncertain identity,
conditional hypotheses, predictive-value probe selection, and bounded
rule composition. The Python ARC3 pilot is retained as an independent
reference; the Ebo implementation exposes executable conformance checks.
