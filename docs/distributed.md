# M14 · Placement, workers and restart

[Program](../examples/compiler/distributed.ebo) · [Local host permissions](../examples/compiler/workers.json) · [Independent optimizer](../conformance/compare_distributed.py)

The reviewer query has eight variable assertions. Three local processes
can hold up to six bits each. Which workers should hold each assertion
if any one process can disappear during a read?

## Try it

```sh
cargo build --release --locked
bin=target/release/ebo
file=examples/compiler/distributed.ebo
host=examples/compiler/workers.json
dir=$(mktemp -d target/placement.XXXXXX)
$bin run --checked "$file"
$bin app cluster audit "$file" deployment > "$dir/audit.json"
$bin app cluster run "$file" deployment currentView "$host" "$dir/read" --pause-after 2
$bin app cluster resume "$file" deployment currentView "$host" "$dir/read" --verify
$bin app cluster resume "$file" deployment currentView "$host" "$dir/read" --verify
$bin app cluster run "$file" deployment currentView "$host" "$dir/loss" \
  --drop https://example.org/review/east --reverse --verify
```

On the first run the host checkpoints two replies. Resuming sends the
one remaining request. A second resume reuses the completed trace
without launching workers. In the last run, the launcher terminates the
east child after dispatch and asks a surviving replica for its portion.
All complete results should match `accepted`. Try `otherView` in a fresh
directory to see the shortfall. Resuming a different view fails.

## Placement and cost

```ebo
sites = [[::east, 63, 6, 2, 2], [::west, 255, 6, 5, 1], [::north, 255, 6, 4, 2]].
deployment = place(plans::decide, sites, replicas: 2, failures: 1).
withoutWest = preview(deployment, currentView, offline: [::west]).
```

Each site row gives an IRI, possible holder mask, number of slots, fixed
request cost and price per bit. Bit zero is the first triple in the M12
contract. A site mask describes a proposed placement. The CLI requires
a separate grant for every assigned bit. `preview` is an in-memory
calculation over a local view. Neither source evaluation nor the language
server starts processes or creates a checkpoint. The [combined
example](../examples/compiler/pipeline.ebo) uses `answer(preview(...))`
to read a typed scalar from the simulation. An incomplete result keeps
its explanation and fails scalar extraction.

The optimizer fixes the verified read tree and collects the frequency of
each batch over all input assignments. It enumerates capacity-feasible
replica assignments and routes every batch under the declared outages.
For a fixed set of contacted sites, each bit can go to the least expensive
available reader. Enumerating site subsets accounts for the fixed costs.
The objective sums the two prices over all worlds and outage scenarios.
Ties prefer lower worst batch cost and then lexicographic site masks.

The example has 260 legal assignments. With equally weighted worlds and
zero or one unavailable worker, the winning masks are `[23, 235, 252]`.
The total is 13,184 modeled units across 1,024 cases. The check covers
1,536 legal receive orders within synchronous round boundaries. It does
not model startup latency or physical bytes. The CLI separately reports
bytes sent and received on this invocation, including projected shard
installation, and the cumulative modeled cost of recorded events.

The search admits one to four sites, up to eight slots per site and
zero or one budgeted outage. Replica count must exceed the outage bound.
An exhausted search with a verified incumbent reports `optimal: false`.
A zero budget, lack of a legal holder and a capacity failure are distinct
diagnostics. The cost search is bounded to 100,000 complete placements.
The optimizer rechecks the selected layout on every world and outage.

## Local transport and recovery

* The coordinator owns an immutable admitted view. It sends one projected
  shard to each contacted worker and dispatches that round's requests
  before waiting. A worker receives its own site, placement ID, revision,
  mask and local values. Workers never need the program, graph path or
  another worker's answers. JSON-line frames are bounded to 4 KiB and a
  response wait to five seconds. Worker processes are read-only copies of
  the same binary communicating over local pipes.
* Replies bind the deployment, revision, site, logical round, attempt
  and fragment mask. A valid duplicate has no effect. A stale, wider or
  conflicting response is rejected. The coordinator checks fragments
  against its admitted snapshot. Only a complete batch can select the
  next branch. The launcher's `--reverse` changes receive order within a
  round, and `--drop SITE` injects a process failure at first contact.
* Transport loss takes that site out of the remaining schedule. Completed
  fragments survive. Only missing positions are reassigned. If no live
  replica covers them, full evaluation requires `allowReference` in the
  host file. Otherwise the result stays residual. `--verify` also needs
  this permission. A missing projection grant fails before dispatch.
* The journal uses a single-writer file lock. Each immutable prefix binds
  the plan, input stamp, starting outage set and accepted events. A staged
  record is flushed, published without replacing an existing prefix, and
  the directory is synchronized on Unix. Resume checks the prefix chain
  and digest, rechecks current permissions and replays every event through
  the same coordinator. It rejects changed scope, missing prefixes and
  corrupted records. An interrupted read may be sent again. Duplicate
  network delivery and a second logical transition are distinct.
* A grant file can include `offline` with an array of site IRIs. A script
  cannot raise permissions. The local host has the complete input for
  staging and checking. This implementation makes no assumption of a
  network trust boundary, multi-host consensus, exactly-once writes or
  a hostile worker sandbox. Checkpoints contain observed data and should
  be handled like the input.

## Reproduce the comparison

```sh
cargo test --workspace --locked
uv run --locked --group conformance python -m conformance.compare_distributed target/release/ebo
```

The Python checker independently enumerates all per-bit owners and their
costs. It compares the winning assignment, recomputes the eligible decision,
replays all within-batch permutations and checks restart at each of the four
cuts of the three-receipt example. The tests also cover stale replies,
revoked grants, changed content and failed or corrupt checkpoints.

## Watch actual worker processes

Use a new private file for each observation interval. Place `--observe` last.
The regular JSON answer stays on stdout. Start a file follower while the
command runs, or read each newline-terminated JSON object as it arrives.

```sh
bin=target/debug/ebo
dir=$(mktemp -d)
file=examples/compiler/distributed.ebo
host=examples/compiler/workers.json
"$bin" app cluster run "$file" deployment currentView "$host" "$dir/read" \
  --pause-after 2 --observe "$dir/start.ndjson"
"$bin" app cluster resume "$file" deployment currentView "$host" "$dir/read" \
  --verify --observe "$dir/resume.ndjson"
"$bin" app cluster resume "$file" deployment currentView "$host" "$dir/read" \
  --verify --observe "$dir/replay.ndjson"
"$bin" app cluster run "$file" deployment currentView "$host" "$dir/lost" \
  --drop https://example.org/review/east --reverse --verify --observe "$dir/lost.ndjson"
```

`ebo/observation/1` records contain a per-interval identity, producer, sequence,
logical key, phase and local elapsed time. A worker pulse travels on a
separate pipe from its fragment, with the same 4 KiB frame limit. A start
can be seen while the child still holds the result. It refers to its parent
request by key. Receipt order can differ between pipes. Only the coordinator's
verified `accepted` event advances work. Compare elapsed times within a
producer. Use the parent and retry links to compare different producers.

The reported read positions are one-based ordinals in one round. A split
retry can have a new group key. Its `retry_of` links identify the lost work.
The journal records no masks, field values, source text, grant paths, worker
addresses or fragment payloads. An exact count belongs to its round. The
enclosing invocation has unknown total work.

A pause closes outstanding waits as `paused`. Resume rechecks the checkpoint
under the current grant and starts a fresh observation interval. Historical
receipts appear as `replayed`, with no fabricated worker activity. A second
resume of a complete query sends no commands. The observer file alone cannot
resume execution.

The writer uses an independent 512-record queue. At most 32,768 frames or
32 MiB are stored per interval. File errors and queue saturation cause a
coverage warning. A partial last line, a sequence gap or a missing terminal
leaves coverage incomplete. The runtime's `program::execution::stream::Replay`
accepts duplicate and out-of-order frames, rejects conflicting records and
advances a cursor only over a contiguous prefix per producer. A worker that
dies before reporting a terminal may be lost even when its retry succeeds.
Local shard processes only run the placed read projection.

To check the worker stream at the CLI boundary, build the CLI and run the
independent comparison from the repository root. The optional capture
directory must be new. It retains only the synthetic event streams.

```sh
python3 -m conformance.compare_distributed_observed target/release/ebo --capture traces
```
