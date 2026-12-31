# Measuring execution observation

Run these checks from the repository root on a quiet Linux host. Use a trusted
checkout and synthetic data. Keep raw results and the hashes printed by the
build commands. The benchmark drivers validate answers before reporting any
measurements. Leave Python assertions enabled.

## Comparable releases

Use the same toolchain, locked dependencies, Cargo profile, feature flags and
machine for each pair. Save each binary under a different name. Keep a matched
`ebo` and `ebo-remote` together for CLI runs. Control releases can be built
in isolated source directories extracted from the named commits.

| Reference | What it can compare |
| --- | --- |
| `6b855f21fda2a33184a234e15249b0b249a8c9c9` | Original local evaluator, CPU build without default features |
| `30d37c3afcd00e5e9a69a7ca3032061f898437ed` | First lifecycle recorder with the same CPU-only feature selection |
| `c6b70a530c631342ad992be30e61a4c47240dbac` | Prior local lifecycle recorder, unobserved cluster CLI and direct function calls with default features |
| `2a76ad3777bcfe616589a41226973063b830bdbb` | JIT accounting with the previous event transport, default features |
| The candidate with remote observation off | Same authenticated dispatch, process isolation, validation and checkpoint work as observed remote trials |

The original evaluator predates the lifecycle API. Add just the example harness
to a disposable copy of its source and remove the arm that references that API.
The engine stays unchanged. Use absolute paths in the following commands.
Use Bash, set `CPU` and `PRIOR` to the control source directories and set
`OUT` to a new results directory. Leave `CARGO_TARGET_DIR` unset. Each
checkout needs its own build directory. Pre-fetch dependencies for an offline
build.

```sh
test -n "$CPU" && test -n "$PRIOR" && test -n "$OUT" || exit 1
mkdir -p "$CPU/crates/ebo-runtime/examples" "$OUT"
test ! -e "$CPU/crates/ebo-runtime/examples/lifecycle_cost.rs" || exit 1
sed '/"on" => engine.run_observed/d' crates/ebo-runtime/examples/lifecycle_cost.rs \
  > "$CPU/crates/ebo-runtime/examples/lifecycle_cost.rs"
(cd "$CPU" && cargo build --release --locked --no-default-features -p ebo-runtime --example lifecycle_cost)
cargo build --release --locked --no-default-features -p ebo-runtime --example lifecycle_cost
cp target/release/examples/lifecycle_cost "$OUT/cpu"
(cd "$PRIOR" && cargo build --release --locked -p ebo-cli -p ebo-runtime --bin ebo --example lifecycle_cost)
cargo build --release --locked -p ebo-cli -p ebo-runtime --bin ebo --bin ebo-remote \
  --example lifecycle_cost --example observation_latency
sha256sum "$CPU"/target/release/examples/lifecycle_cost "$OUT/cpu" \
  "$PRIOR"/target/release/{ebo,examples/lifecycle_cost} \
  target/release/{ebo,ebo-remote,examples/lifecycle_cost,examples/observation_latency}
```

## Local results and visibility

```sh
python3 -m conformance.benchmark_lifecycle "$CPU/target/release/examples/lifecycle_cost" \
  "$OUT/cpu" "$OUT/original.json" --cycles 3
python3 -m conformance.benchmark_lifecycle "$PRIOR/target/release/examples/lifecycle_cost" \
  target/release/examples/lifecycle_cost "$OUT/prior.json" --reference-observed --cycles 1
target/release/examples/observation_latency > "$OUT/local-latency.json"
cargo test --locked --release --no-default-features -p ebo-runtime --test execution_observation \
  -- --ignored --nocapture --test-threads=1
```

For an additional CPU-only comparison to the first lifecycle recorder,
set `FIRST` to the directory for `30d37c3`.

```sh
(cd "$FIRST" && cargo build --release --locked --no-default-features -p ebo-runtime --example lifecycle_cost)
python3 -m conformance.benchmark_lifecycle "$FIRST/target/release/examples/lifecycle_cost" \
  "$OUT/cpu" "$OUT/first.json" --reference-observed --cycles 1
```

Cheap binding trials use every mode ordering on one logical CPU. Each sample
includes a fresh engine for each evaluation. The benchmark checks every encoded
output, warms the engine path and then measures the run without linking,
encoding or an attached reader. A small workload can show a large percentage
change for a fraction of a microsecond. Always compare both time and ratio.
For the dense kernel, validate the 64 by 64 product against independent
arithmetic and compare observed and disabled medians within the same build.

The latency example records 100 monotonic start-to-observed-binding intervals
in nanoseconds after five warmups. The resource read stays blocked until the
observer sees the start. This is a live check with a deliberate barrier.

## Worker processes and loopback

```sh
python3 -m conformance.benchmark_cluster "$PRIOR/target/release/ebo" target/release/ebo \
  "$OUT/cluster.json" --cycles 3
python3 -m conformance.benchmark_remote target/release/ebo-remote "$PRIOR/target/release/ebo" \
  "$OUT/remote.json" --trials 10
```

The cluster harness checks the complete response in every trial. It compares
the same three-command verified deployment with and without an 18-event
stream. It records wall time, CPU, peak RSS and trace size. Use the Python
environment required by the distributed conformance suite.

The remote harness creates temporary local TLS identities and worker processes.
It rotates four observation modes plus direct execution of the reference.
Direct execution is an answer oracle and a separate timing. It omits remote
dispatch, verification and checkpointing, so a direct-to-remote ratio cannot
isolate observation cost. Compare observed modes to remote off.

For a change to the remote collector, add `--previous-remote /path/to/old/ebo-remote`
and use `--trials 18` in place of ten. Each build starts its own matching
worker. The nine configurations rotate through every starting position twice.
The report adds the median change against the previous build in the same
mode. Never supply a build that predates remote execution here.

For the paired trial below, set `PREVIOUS` to the directory for `2a76ad3`.

```sh
(cd "$PREVIOUS" && cargo build --release --locked -p ebo-cli --bin ebo-remote)
python3 -m conformance.benchmark_remote target/release/ebo-remote "$PRIOR/target/release/ebo" \
  "$OUT/remote-paired.json" --previous-remote "$PREVIOUS/target/release/ebo-remote" --trials 18
```

The separate live probe measures from the beginning of submit through the
first observed page on one clock, including authentication and launch.
It checks whether the worker is still running. Subscriber tests poll a
separate result channel while another client drains events, leaves its TLS
response unread or disconnects. Recovery tests interrupt the coordinator after
a real receipt, restart unfinished work and count verified reuse on a second
resume. Offline replay has its own distribution.

Report warnings, gaps and incomplete coverage alongside timings. The CPU loop
intentionally exceeds the journal limit. A successful result with partial
history is still partial history. A loopback measurement cannot establish
network latency or clock skew between physical hosts. See the
[two-endpoint runbook](remote.md#check-two-provisioned-worker-endpoints).

## Measured example on one Linux cloud host

Rust 1.100.1, locked release builds and synthetic data. Times below are
medians. Changes are ratios of medians. p95 uses nearest rank, which is
the maximum for a sample of 18. These trials are sensitive to scheduling
and JIT warmup. Small negative changes alone do not establish a speedup.

### Local overhead

CPU-only evaluator at `04cf145a6be6c24f0057ee3642e050455bda831e`
against the unmodified `6b855f2` engine. The only addition to the reference
was the off-only timing harness. Eighteen samples per mode and case.

| Fresh engine | Original | Disabled | Lifecycle |
| --- | ---: | ---: | ---: |
| 1 binding | 2.963 µs | 3.034 µs (+2.41%) | 3.439 µs (+16.07%) |
| 1,024 bindings | 2.892 ms | 2.883 ms (−0.34%) | 3.373 ms (+16.61%) |

Compared to the first recorder with identical CPU features, the two
lifecycle medians changed by −7.43% and −2.64% in 24 samples each.
On the same revision with default features, lifecycle time changed by
−8.58% and −2.63% compared to M2. A separate 64 by 64 CPU
matrix product took 3.204 ms disabled and 3.257 ms observed (+1.67%).
With default features it took 2.892 ms disabled and 2.925 ms observed
(+1.14%). Each kernel check used nine paired samples.

### Worker processes

Measured release at `04cf145a6be6c24f0057ee3642e050455bda831e`. The
blocked-read example gave 0.046 ms median and 0.912 ms p95 across 100 starts.
The local process cluster fixture took 119.46 ms on M2, 112.94 ms disabled
and 221.63 ms observed (+85.52% vs M2). All 54 complete stdout hashes
matched. Observation includes hashing the executable and syncing a trace.

Each remote workload used 18 samples per configuration. All 486 timed
answers matched the independently computed results. The single call adds one to 41.
The map doubles 512 integers. The CPU loop checks a regular expression
35,000 times. Times are in milliseconds. Percentages compare
with observation disabled on the same remote binary.

| Workload | Disabled | Lifecycle | Progress | Diagnostic |
| --- | ---: | ---: | ---: | ---: |
| Single call | 101.46 | 96.22 (−5.17%) | 99.49 (−1.94%) | 112.43 (+10.81%) |
| Map | 99.25 | 141.92 (+42.99%) | 146.28 (+47.39%) | 165.87 (+67.12%) |
| CPU loop | 136.30 | 272.33 (+99.80%) | 251.77 (+84.71%) | 235.78 (+72.98%) |

Change in median time relative to the previous `2a76ad3` transport with
the same mode and a matching worker. Negative values mean less time.

| Workload | Disabled | Lifecycle | Progress | Diagnostic |
| --- | ---: | ---: | ---: | ---: |
| Single call | +1.48% | +0.78% | −15.43% | −2.61% |
| Map | −4.24% | −53.67% | −57.87% | −42.41% |
| CPU loop | −0.03% | −62.59% | −68.86% | −70.68% |

Of 54 observed runs per workload, there were 0 single-call histories,
2 map histories and 54 CPU histories with explicit coverage gaps.
The CPU loop deliberately exceeds retention. In the map runs, 53 of
54 traces accounted for all items at child depth. 14 contained a compiled
suffix. A compiled suffix can reduce the count of individual calls.

The separately timed first observer page had 96.60 ms median and 116.42 ms p95,
including TLS, admission and launch. The worker was still running after
receipt in 18 of 18 trials. This is loopback. Testing a network between
distinct machines and evaluating clock skew remain open.

| Additional check, ten trials each | Median / p95 (ms) |
| --- | ---: |
| No external reader | 315.84 / 366.75 |
| Continuously draining | 342.55 / 413.39 |
| Unread snapshot | 337.75 / 375.06 |
| Disconnected | 311.65 / 423.61 |
| Resume interrupted plan | 281.44 / 368.33 |
| Resume completed plan | 80.78 / 114.83 |
| Offline replay | 9.32 / 11.76 |

The visibility and reader probes use 500,000 CPU iterations. An earlier
100,000-iteration pilot missed a reader window and was excluded. After
sending a snapshot request, the benchmark checks that the worker is
still active. The active reader drains on a separate thread. The terminal poll
ends the measurement before the final observer drain. All retained frames
were checked in order. Every resumed ten-task plan had ten unique receipts.
A second resume reused all ten without dispatch. Interrupted histories
were flagged as incomplete in all ten runs.

### Coverage and targets

| Workload | Prior stderr / gaps | Updated stderr / gaps |
| --- | ---: | ---: |
| Single call | 0 / 0 | 0 / 0 |
| Map | 0 / 0 | 2 / 2 |
| CPU loop | 54 / 54 | 54 / 54 |

Each entry counts runs out of 54 observed trials in that build. The first
count means a non-empty stderr stream. The second means an explicit
coverage marker in the trace. A trace can account for all 512 map items
and still be missing another event. Gap counts and item counts answer
different questions.

The goals were under 1% disabled overhead, 5% lifecycle overhead and 10%
progress overhead. Disabled mode missed the goal on one cheap binding.
Lifecycle missed it on both cheap cases and on the cluster command. Both
remote map and CPU loop exceeded the lifecycle and progress targets.
Local visibility met the 50 ms p95 goal. The separate 250 ms
network target requires a controlled test across distinct hosts.

An early run under concurrent compilation stopped on the map case before
diagnostics could identify the cause. A later restart test exposed held
slots left by interrupted coordinators. The release reclaims terminal
attempts covered by a validated checkpoint. In a separate stress check,
24 interruptions on one supervisor yielded 24 reuses, 216 new checked
results and 23 explicit warnings about incomplete history. The unsuccessful
pilots are excluded from the measurements above.

The paired driver writes a checkpoint after each section. Use only reports
with `complete` set to `true`. The destination must be a new file.
