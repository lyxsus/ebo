# In-memory subscriptions

## A live Ebo program

The [counter](../integration/live/count.ebo) keeps the size of a query result
as graph edits arrive. Its handler runs once per change batch.

```ebo
...std::prelude.
...std::rdf::prelude.
live = std::live.
:: = <urn:tasks:>.

source = snapshot(graph {}, incremental: true).
items = pattern(?task, ?value) { ?task tag ?value. }.
changes = live::subscribe(source, items, (initial: false)).

react(n, event) = {
    size = n + count(event::added) - count(event::removed).
    (state: size, output: size)
}.
pub counter = live::start(react, changes, (state: 0)).
```

Ordinary evaluation constructs a declaration. Use `ebo live FILE ENTRY` to
open it once and keep the graph, incremental watch and checked evaluator
alive between edits. The CLI blocks on stdin between requests. It flushes
each response before processing another request. External graph reads are
disabled. On a shared research host, run CLI examples and tests under the
existing native runner ownership protocol.

```sh
ebo live integration/live/count.ebo counter <<'EOF'
{"base":0,"add":"<urn:a> <urn:tasks:tag> 1 ."}
{"base":1,"remove":"<urn:a> <urn:tasks:tag> 1 ."}
{"cancel":true}
EOF
```

```jsonl
{"status":"ready","revision":0}
{"status":"accepted","revision":1,"output":1}
{"status":"accepted","revision":2,"output":0}
{"status":"cancelled","revision":2}
```

Send one JSON object per line, at most 1 MiB including the newline. Use the
last returned `revision` as `base`. Each edit removes then adds optional
Turtle fragments as a single revision. An unrelated edit returns `idle` and
advances the revision without calling the handler. A stale base, malformed
request, failed handler or invalid proposal returns `error` with the previous
revision. The owner retains the accepted graph and state. A corrected edit
may use that same base. Cancellation takes effect between edits. EOF closes
the process. A write failure after acceptance cannot roll back an edit.

### Subscription and handler contract

- `live::subscribe(snapshot, pattern, options)` requires a tracked,
  uncanonicalized snapshot and a watch with no outstanding obligations.
  `by` groups rows by column names such as `["?person"]`. By default the
  starting rows are silent. With `initial: true` the handler also sees the
  initial batch, even when empty. Its output accompanies `ready`.
- `event` has `initial`, `revision` and `previous` (null initially).
  `added`, `removed`, `evidence` and `reasons` are lists of RDF term lists.
  Use `termInfo` for portable values. An evidence change can leave both
  membership lists empty. The event also includes `completenessChanged`,
  `insertedWitnesses` and `deletedWitnesses`.
- `live::map(function, stream)` returns a new subscription declaration.
  The unary Ebo function takes the event or the preceding stage's result.
  Standard list `map` still operates on items within one batch.
- `live::start(handler, subscription, limits)` requires `state`. A two-argument
  Ebo function receives the last accepted state and the final stage value
  (the event for an unmapped subscription). It proposes
  exactly `(state: next, output: result)`. State uses null, booleans, strings,
  signed 64-bit integers, lists and records. Output can also contain portable
  JSON numbers. The maximum value depth is 128 including the root.
- `maxBytes` in the subscription bounds each native batch (including the
  initial projection), each intermediate value and each encoded output
  separately. Intermediate values can contain numbers, booleans, null,
  strings, RDF terms, lists and records. The runtime charges native value
  slots and lexical bytes, including repeated references. `maxStateBytes`
  bounds encoded state. Both default to 1 MiB. Keep graph size and evaluator
  allocations within separate budgets. Optional `maxEvents` counts accepted
  deliveries including a requested initial delivery. With no event cap the
  process runs until closed. The last response at the cap has `exhausted: true`.
  All explicit limits must be positive integers.

## Composing stages

The same counter can be expressed as a pipeline of small transformations.

```ebo
...std::prelude.
...std::rdf::prelude.
live = std::live.
:: = <urn:tasks:>.

source = snapshot(graph {}, incremental: true).
items = pattern(?task, ?value) { ?task tag ?value. }.
changes = live::subscribe(source, items, (initial: false)).

counts(e) = (plus: count(e::added), minus: count(e::removed)).
net(c) = c::plus - c::minus.
sizes = live::map(counts, changes).
deltas = live::map(net, sizes).
accumulate(n, delta) = (state: n + delta, output: n + delta).
pub counter = live::start(accumulate, deltas, (state: 0)).
```

Stages run once per delivered batch in declaration order, including an
explicit initial batch. Evidence-only deliveries reach the handler with
a zero membership delta here. Silent edits bypass every stage. Only the
terminal handler can propose a new state. Failure or an oversized value
discards the whole attempt and leaves the base and delivery budget intact.
Two processes built from the same declaration have independent watches
and state. There is no queue or worker between stages.

The CLI finishes a whole edit before reading another request. An explicit
`{"inspect":true}` returns `status: "running"`, `revision` and the ordered
`stages` without consuming a delivery. The response describes the process
at that instant. Use runtime receipts for cancellation and exhaustion.

## Offline keyed consumer

The [keyed owner query](../integration/live/keyed.ebo) projects the raw event
into a portable record. Compare decoded JSON objects with the
[expected transcript](../integration/live/keyed-output.jsonl).

```sh
ebo live integration/live/keyed.ebo owners < integration/live/keyed-input.jsonl
```

1. Scope a cursor to the authorized source graph, query and a fresh
   host-assigned subscription generation. The two fixture URNs identify
   this example only. Check them against the binding before rendering.
   The initial `ready.output` has `previous: null`, `initial: true`,
   `revision: 0` and the complete starting rows in `added`.
2. Allow one revision in flight. For `accepted`, require the same source,
   query and column types, `initial: false`, `previous` equal to the
   acknowledged cursor and both revisions equal to the cursor plus one.
   Keys are ordered pairs of person and task IRIs. Patch membership with
   `added` and `removed`. Refresh justifications on `evidence` or `reasons`.
   Preserve `completenessChanged` separately. Only coalesce within one
   revision and within the consumer's key budget.
3. Advance the cursor after the patch succeeds. A contiguous explicit
   `idle` also advances it. The fixture refreshes Ada's row at revision 1,
   advances silently to 2 and removes the row at 3. Inspection and failed
   edits never advance the cursor.
4. On a gap, overflow, failed patch, disconnect, changed identity or
   `resnapshot: true`, discard the cursor and request a fresh authorized
   full snapshot. The CLI flags stale bases. It cannot restore edits
   from a previous process. The consumer owns acknowledgement and credit.
   Flushing stdout alone does not confirm a UI patch.

## Continuous Ebobo investigator

The [investigator](../integration/live/investigator.ebo) opens a case on a
failed prediction. Ebobo's actual `investigate` function chooses the next
probe. Two mapped stages decode the RDF message and classify it as a
failure or a probe reply. The handler checks the scope and pending probe before accepting each
reply, updates the observation history and records the last consensus finding.
It keeps one active case. The [offline driver](../scripts/check_live_investigator.py)
stages the sibling Ebobo engine beside the fixture in a temporary directory.
Only the driver holds the scripted observations. It replaces the previous
message in each edit to keep the input graph small.

```sh
cargo build --locked -p ebo-cli --bin ebo
python3 scripts/check_live_investigator.py target/debug/ebo ../ebobo
```

One process handles three synthetic failures, an idle edit, a stale replay
and a fabricated out-of-order reply. A correctly requested source probe then
reuses the cache receipt ID. The driver checks that Ebobo rejects the ID
inside replay and that a fresh ID succeeds at the same graph revision.
It verifies two findings, an outside-model refusal that preserves the last
finding, and explicit shutdown with stdin still open. This offline check performs no
training, production observation or durable storage. Ebonest remains deferred.

## Native embedding

`ebo_runtime::program::live::Process::open` accepts a linked program, entry and
reader. Use `apply` for Turtle edits or `commit` for a tracked successor view.
For cooperative scheduling use `begin` and inspect `Edit::next_stage()`
for the zero-based index and callback name. `step()` returns
`Progress::Pending(edit)` or `Progress::Complete(output)`. The outstanding
edit borrows the owner exclusively. It can be dropped between callbacks to
abort the attempt, or consumed by `finish()` to run the remaining stages.
An independent owner can run while the first edit is suspended.
Call `cancel` to refuse further edits and drop the process to release the
evaluator, graph and accepted record. The lower-level `ebo_runtime::reactive`
API reuses `Watch::new` and `Watch::advance`. A host supplies tracked views in
commit order and runs both ends on its local executor. An immutable attempt
can cross threads.

For a pure query, use the [request-local read scope](reactive-read-cancellation.md).
Closing a subscription wakes a waiting consumer. A running synchronous read
observes cancellation on its own worker. The host keeps the worker permit
through cleanup and leaves unrelated delivery credit intact.

## One outstanding delivery per process

Choose the delivery contract when opening the native process. Both use
the same Ebo declaration, evaluator and subscription.

| Contract | `Process::open` | `Process::open_acknowledged` |
| --- | --- | --- |
| Return value | Process and optional initial output | Process only |
| Recover an output | `last_delivery()` until overwritten | `pending_delivery()` until acknowledged or cancelled |
| Next edit before acknowledgement | Allowed, can replace the output | Refused before evaluation, even for an idle edit |
| Flow control | Host-managed | One slot per owner, no cross-revision coalescing |

With the acknowledged interface, check for a pending output immediately
after opening and after each edit. This synchronous helper borrows the
owner so errors leave it available for reconciliation. Its caller supplies
a consumer that returns success only after confirming the exact record.

```rust
use ebo_runtime::program::live::{DeliveryId, Process};

fn deliver(
    process: &mut Process<'_>,
    consume: impl FnOnce(&DeliveryId, &serde_json::Value) -> Result<(), String>,
) -> Result<(), String> {
    if let Some((id, output)) = process.pending_delivery() {
        consume(&id, output)?;
        process.acknowledge(&id).map_err(|e| e.to_string())?;
    }
    Ok(())
}
```

Preserve the process on recoverable errors. For asynchronous delivery,
keep the exact ID sent to the consumer and pass it back on confirmation.
Never substitute the newest ID when a late reply arrives. Use the existing
executor's completion signal to resume input. The API adds no polling loop.

- An opaque `DeliveryId` binds a local process opening and its source
  revision. `id.revision()` is for inspection. A revision number alone
  cannot authorize an acknowledgement. Equal outputs at different
  revisions require distinct acknowledgements.
- `acknowledge` first returns `Receipt::Accepted`. Replaying that ID
  returns `Duplicate` until another delivery is accepted. An older ID
  or one from another opening fails with `Error::StaleAttempt`. These
  receipts concern process credit. A result feed has separate receipts.
- A requested initial batch consumes credit even if its output is null.
  Rejected or dropped edits consume none. An admitted silent edit advances
  the source without producing a delivery. With a pending result, retain
  the proposed input and its base for retry. No input queue is allocated.
- The final output can still be acknowledged after `exhausted()`.
  Cancellation withdraws the pending delivery and closes acknowledgement.
  The last committed record stays readable as history. `Error::Closed`
  also applies to acknowledgement on an ordinary process.

The bound covers the owner's single accepted output subject to `maxBytes`.
It excludes graph storage and copies retained by callers. The CLI continues
to use ordinary opening. Its stdout flush does not acknowledge a consumer.
See the [paired interface tests](../crates/ebo-runtime/tests/live_credit.rs).

### Who can confirm consumption?

The same [keyed subscription program](../integration/live/keyed.ebo) works with either
opening policy. `live::subscribe` and `live::map` return `LiveSubscription`
declarations. `live::start` returns a `LiveProcess` declaration. Its handler
proposes state and output before a consumer can see the result. A successful
handler therefore cannot confirm that the consumer applied the change.

The host opens the declaration and chooses where to enforce credit.

- A native host can open `owners` with `Process::open_acknowledged`.
  Read `pending_delivery() -> Option<(DeliveryId, &serde_json::Value)>`.
  Once the consumer confirms that exact output, call
  `acknowledge(&DeliveryId) -> Result<Receipt, Error>` on the same owner.
- An `ebo live` client sends one edit at a time and waits for its own
  consumer before sending the next. The CLI accepts edits, inspection and
  cancellation. It exposes no pending-output handle or acknowledgement
  command. On a disconnect, start a fresh generation from a trusted snapshot.

The [CLI regression](../crates/ebo-cli/tests/live.rs) compares the ordinary
transcript and the acknowledged host against the same initial rows, keyed
changes, idle revision and stale-base rejection. A client that needs the
runtime to enforce credit across a pipe would need an opt-in protocol
that binds each confirmation to a single opening and keeps the last
delivery available even at the event limit.

### Cumulative credit across a reconnect

The [Gate C reference check](../scripts/check_live_epoch_credit.py) combines
Ebonet's fixed transport slot with the recorded native acknowledgements.
Its extra credit rules live in the test. The normal CLI and the current
Ebonet wire format are unchanged.

In one session and epoch, `CREDIT(items, bytes)` sets two absolute limits.
Both must cover the next distinct position. Reject a decrease in either
counter as a unit. Repeating a grant changes nothing. In this fixture
each new position reserves 4,096 bytes. Retries keep the reservation and
change the attempt. Count physical transfers separately.

| Grant after two 4 KiB items | Third item with an empty transport slot |
| --- | --- |
| `(2, 8192)` again | Blocked |
| `(2, 12288)` | Item limit |
| `(3, 8192)` or `(3, 12287)` | Byte limit |
| `(3, 12288)` | Admitted at position 2, source revision 4 |

Receiving bytes occupies the data buffer. Releasing that buffer leaves
the delivery pending. Only the owner's acceptance of its exact local
`DeliveryId` can settle the position. The fixture checks the recorded
native decision against a verified transport proposal. The ID stays in
the Rust host. Silent revision 2 costs no position. An initial output
at revision zero must stay local or use a separately agreed snapshot
mapping. The positive-revision wire refuses zero.

Resume assumes the same live owner and retained receiver. Compare the
contiguous accepted history, including session, epoch, contract, positions,
revisions and values. Preserve the limits and charges. Fence a pending
attempt before replay. Missing or inconsistent history requires a reset.
Retire the old epoch, reconcile with the source and start the new epoch
with no credit. Cancellation cannot be resumed or undo a receiver effect.

From the Ebo root, `python3 -IB scripts/check_live_epoch_credit.py` uses
the sibling Ebobo checkout's shared runner guard and pinned
`research/ebonet/delivery/evidence/session.json`. The 4 KiB records are
synthetic padded requests. The saved native trace used 129-byte requests.
This check covers local accounting and recovery decisions.

### Negotiated local transport

The [independent capture reader](../scripts/score_live_epoch_capture.py)
checked the separate two-worker capture from Ebobo's
`research/ebonet/epoch/evidence/trace.json` against the
[frozen criteria](../scripts/score_live_negotiation.py). All 14 transport
observations matched. Four targeted changes to copies of the trace
produced the expected violations. These workers actually transferred
4,096-byte records. The receiver confirmed 18 transport positions. The
sender settled 17 because one confirmation was deliberately withheld.

Both workers ran pure calls. A transport `CONFIRMED` cannot release
native process credit. The [native verification plan](reactive-negotiation.md)
requires the Rust host and frames in the same capture. The 11 native
observations and two native fault checks are absent from this run.
Keep the earlier delivery transcript separate. Neither receiver restart
nor durable replay was exercised.

### Matched native owner and two local workers

A [second capture reader](../scripts/score_live_matched_capture.py) checked
the distinct `research/ebonet/matched/evidence/trace.json` run. The same
frozen scorer matched all 11 native observations. It also detected both
faults in edited copies, premature settlement at byte receipt and acceptance
after cancellation. This run covered two transport observations, retained
history and retry charging. The other 12 and four transport edits belong
to the separate epoch trial.

The host retained every opaque ID locally. It accepted the initial null
at revision 0 without sending DATA. All 16 premature edits were blocked.
The accumulator applied revision 1 once across two attempts. Revision 2
was silent. The owner acknowledged 1, 3 and 4 before relay confirmation.
Cancellation after applying revision 5 left history `(5, 7)`, no pending
output and total 32. The held ID returned `Closed`. Acknowledgement
revocation cannot undo a receiver effect.

### Integrated Gate C qualification

The [combined reader](../scripts/score_live_combined.py) scored the
[frozen matrix](reactive-joint-capture.md) against one corrected capture,
run `f0cb4072b67a9ee7c475bf8da21bd065`. All 14 transport observations and
11 native observations matched. Six changes to separate copies produced
the predicted violations. The earlier two scores remain separate.

Both relays settled revision 4 before resetting. The owner had no pending
output and the accumulator held 25. Each new epoch started with zero
credit. Revision 5 used relay position 0 and logical effect position 3.
Cancellation retained (5, 7) and total 32. The receiver stayed alive
throughout. This qualifies controlled local operation with retained
state. Device links, authenticated peers, durable recovery and exactly-once
external effects remain outside the evidence.

### Slow readers and disconnects

An ordinary CLI flush can complete as soon as the OS accepts the bytes.
Several small replies can fit in a pipe before the client reads the first.
When stdout fills, the current write blocks. An edit or cancellation sent
at that point waits behind the write. The CLI has a single command stream.

- **Graceful stop.** Stop sending edits, keep draining complete replies,
  request cancellation and wait for the cancellation receipt and exit.
- **Abandoning a session.** Close both pipe ends and reap the child.
  Closing only the output reader leaves an idle child waiting for stdin.
  A broken pipe during a write produces an error exit. Discard partial
  frames. The edit may already have committed, so reconcile with the
  authoritative source before starting a fresh generation.
- **Limits.** `maxBytes` bounds the encoded handler output. The JSONL
  envelope and newline add bytes. Budget those separately. Neither free
  pipe space nor a completed flush grants Ebonet credit or confirms that
  a consumer applied a change.

The [external CLI check](../scripts/check_live_cli_pressure.py) runs the
[pressure fixture](../integration/live/pressure.ebo) beside the counter.
Under the shared runner use `python3 -B scripts/check_live_cli_pressure.py PATH_TO_EBO`.
It requires POSIX pipes with `FIONREAD`, `/dev/fd` and capacity below the
274,433-byte test payload. It checks a second owner's progress while
the writer is blocked, reader loss during a write, idle disconnect and
descriptor cleanup. Actual pipe capacity is platform dependent.

## Recovering a delivery while the owner survives

In a native host, `process.last_delivery()` returns
`Option<(u64, &serde_json::Value)>`. The pair borrows the last accepted
output and identifies its **source** revision. It exists even if the
output is JSON null. Before the first delivery it returns `None`.
Reading it consumes no credit and runs no callbacks. Silent source edits
advance `process.revision()` while preserving the pair. Rejected edits
change neither value. The next accepted delivery replaces the pair.

For a lossless handoff, retain the source identity, owner generation,
delivery revision and expected destination base. Permit one outstanding
decision. Withhold new input until its consumer has acknowledged it.
Inspect the outstanding record and the actual destination before retrying.

| Interruption | Action while the necessary state survives |
| --- | --- |
| Before the terminal proposal is accepted | Drop the pending edit. Retry at the original source base. |
| After acceptance, before publication | Read the retained pair and check its identity. Retry publication at the original destination base when credit returns. |
| Publication response lost | Reconcile the destination batch with the exact source key and payload. A stale base by itself cannot confirm which update won. |
| Consumer fails with an outstanding attempt | Call `sub.retry()`. The new token claims the same immutable batch. Reject the old worker. |
| Acknowledgement lost after settlement | With the latest token and identical record, expect `Duplicate`. A changed record conflicts. Older tokens become stale after a later acceptance. |
| Missing owner, generation change or overwritten delivery | Stop and obtain fresh authorized state. Surface unresolved effects for reconciliation. |

The [fault tests](../crates/ebo-runtime/tests/reactive_publication.rs)
deliberately lose the return value and block the result feed. They also
compare two histories with identical local receipts but opposite external
write outcomes. An accepted receipt confirms the local transition only.
Blindly repeating an external write can duplicate it. Recreating the
owner discards the retained pair and its deduplication history. No
automatic republishing, crash recovery or durable storage is provided.

The [four-investigator example](reactive-investigators.md) demonstrates
independent feeds and separate acceptance and acknowledgement cursors.
Its scripted host exercises downstream retries. The fault tests cover
the earlier gap between acceptance and publication.

## Producer

Create a feed with `Feed::new(view)?`. The initial view and every successor
must be tracked and uncanonicalized, with the same graph name and reasoning
profile. This holds even before registration and after the last reader leaves.
Completeness declarations can change. Register each pattern with
`feed.subscribe(plan, by, max_bytes, initial_state)`. Registration captures the
current revision and watch together. Each reader receives a distinct initial
batch, even when empty. React to initial rows only by explicit choice.

Await `feed.ready()` before computing another view, then call
`feed.try_commit(previous_revision, next_view)`. Feed revisions start at zero.
A single reader with an unsettled batch stalls this feed. A separate feed
can progress independently. A stale revision, full slot, invalid watch
advance or oversized projection leaves the feed and every reader unchanged.
Retain the proposed view if retrying after backpressure. Reconcile a stale
base before making another edit.

## Consumer

1. Await `sub.next()` or call `sub.try_next()` from a host already driving
   input events. Inspect `attempt.batch()`. A missing predecessor identifies
   initial data. Subsequent batches keep additions, removals, evidence,
   reasons and completeness separate. A silent edit moves the cursor
   without waking the consumer. After `try_next()` returns `Ok(None)`,
   `is_drained()` distinguishes EOF from a temporarily idle slot.
2. Compute a proposed record from the accepted `sub.state()` and pinned
   input. Keep the record immutable. Bundle output references and any
   effect intents with the state. On a worker failure `sub.retry()` issues a
   fresh token for the same input. Discard results from superseded workers.
3. Call `sub.settle(&attempt, record)` on the owner. Only a fresh
   `Receipt::Accepted` authorizes downstream work. An identical replay of the
   last acceptance returns `Duplicate`. A different record under that token
   returns `Conflict`. Older attempts are stale. The local cursor and state
   change together. The host is responsible for enforcing its own grants
   and checking proposals before settlement.
4. Dropping the feed drains published work before EOF. Dropping a reader or
   calling `sub.cancellation().cancel()` invalidates its outstanding attempt,
   releases its watch and wakes blocked operations. A running worker can still
   finish physically. Cancellation cannot undo an accepted result. Dropping
   just the `next()` or `ready()` future releases its waker while preserving
   the subscription and any unsettled batch.

Each subscription has one batch slot. Its byte budget charges the batch
structure, key vectors, term storage and lexical bytes. The graph, watch
indexes, host state, allocator overhead and externally retained references
have separate lifetimes and are outside the payload budget. Release old
attempts and snapshots promptly. The feed retains weak registration handles.
A call to `sub.watch()` returns the published source view, which may be one
batch ahead of the accepted handler state. No restart or durable delivery
guarantee is made. Receipt identity is local to a live owner.

## External observations and research jobs

The [native observation test](../crates/ebo-runtime/tests/reactive.rs)
(`observation_receipts_wake_a_job_and_preserve_equal_payloads`) uses one
feed per source graph. The producer supplies a previously authorized
observation such as this Turtle fragment.

```turtle
<urn:r1> <urn:research:observedBy> <urn:sensor> ;
         <urn:research:result> <urn:hit> .
```

The pattern selects `(?source, ?receipt, ?value)`. Identical values at
different receipt IRIs remain distinct. The consumer records the occurrence
identity and the accepted revision. The feed owner binds the graph, query
and generation. The host verifies source grants, receipt integrity, scope
and external ID reuse before ingestion. The example uses synthetic input.

| Step | Native boundary |
| --- | --- |
| Subscribe | Register the pattern with `feed.subscribe(plan, &[], 4096, None)` and settle the initial batch. |
| Observe | Await `feed.ready()`. Extend the current graph with `Data::add`, call `View::revise`, then `feed.try_commit(base, next)`. Success advances the actual graph and wakes interested readers. A full slot or stale base leaves the graph intact. |
| Run | Await `job.next()` on the existing executor. Read `attempt.batch()` and the last accepted `job.state()`. Retain the immutable attempt until the proposal is ready. |
| Accept | Call `job.settle(&attempt, record)`. Only `Accepted` permits a downstream action. Duplicate settlement of the latest token is idempotent. A conflicting proposal fails. |
| Retry or stop | `job.retry()` fences the old attempt. `job.cancellation().cancel()` releases credit and invalidates unsettled work. Feed closure permits draining already published data. |

Feed publication and job settlement have separate revisions in flight.
Refusing a worker result leaves the published graph visible. Use
`Process::apply` or `Process::commit` when the terminal proposal must
validate the edit before publication, as in the live investigator.
Delivery tokens are local. They cannot authenticate an external receipt,
deduplicate arbitrary historical messages or confirm a remote job's status.

## Check the boundary

Run from the repository root with the locked dependencies.

```sh
cargo test --locked -p ebo-runtime --no-default-features --test incremental --test live --test live_credit --test reactive --test reactive_parallel --test reactive_publication
cargo test --locked -p ebo-runtime --no-default-features --lib program::parallel::tests
cargo test --locked -p ebo-runtime --test live --test reactive --test reactive_parallel
cargo test --locked -p ebo-cli --test live
```

The tests call all five checks exported by [M45](../integration/platform/m45.ebo)
and drive the same views through a subscription. Removing the first tag
changes Ada's evidence while preserving her row. Removing the last tag drops
the row. The test compares both views with fresh evaluation. The parallel
handler test retries on two workers and refuses the old worker's answer
even when the computed values agree.

With the pinned Lean toolchain, check the observed diamond schedules from
the Rust test and the library axiom audit.

```sh
bash scripts/check_reactive_lean.sh
```

The Rust test pins [the diamond source](../integration/parallel/diamond.ebo),
checks the CPU backend, dependency timing and reference output, and emits
one completion order per worker count. Both runs can produce the same order.
The separate runtime barrier test checks that two distinct workers overlap.
Lean checks the diamond's direct reads and replays its four modeled bodies.
This leaves the executable, actor identity and physical timing outside the proof.
The score comparison uses explicit fixed-point error radii supplied by the
caller. A tie or overlap gives no strict winner.

## Long-running regression

Build the CPU-only example once. Run these entries sequentially under
the shared native runner protocol on a shared research host.

```sh
cargo build --locked -p ebo-runtime --no-default-features --example reactive_stress
target/debug/examples/reactive_stress 100000 job
target/debug/examples/reactive_stress 100000 pipeline
```

The [two programs](../integration/live/stress.ebo) share the same expected
receipts. Each cycle uses a new task, two supporting facts and one unrelated
edit. The harness checks the result after every edit against a sequence
oracle and compares an independent incremental watch with fresh evaluation.
It injects stale bases, oversized batches, malformed edits and rejected
values. Separate controls exercise a full slot, retries and cancellation.

The memory check compares live requested Rust heap bytes at revisions
10,000 and 100,000 with a 64 KiB growth limit. It includes the verification
watches and preallocated timing arrays. It excludes allocator overhead,
stacks and mapped storage. Each live callback releases its RDF term cache
when it returns, including on errors. The graph remains small by design.
Use the reported edit latency for the process and the separate watch-only
timings to compare incremental and fresh queries on this graph.

## Offline sibling integration

With Ebobo and Eboscope available as siblings, build the two binaries below.
On a shared research host, run the Node check only under the existing native
runner ownership protocol. It starts local Ebo CLI processes.

```sh
cargo build --locked -p ebo-cli --bin ebo
cargo build --locked -p ebo-runtime --no-default-features --example reactive_stage
node scripts/check_reactive.cjs target/debug/ebo ../ebobo ../eboscope target/debug/examples/reactive_stage
```

This fixture runs the Ebobo reducer and RDF projection, reads two trusted
stage snapshots as JSON lines, checks the native change batches and applies
Eboscope's keyed row updater in a minimal DOM. It checks duplicate refusal,
stage changes and preservation of both rows and cells. The example accepts
complete snapshots from the fixture, without installing a production
listener or changing any existing dashboard refresh policy.
