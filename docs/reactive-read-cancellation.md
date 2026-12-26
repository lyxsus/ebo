# Cooperative cancellation of a request read

**Local Runtime API.** One admitted pure read owns one cancellation
identity. The host publishes a clone of its weak signal for that request
and moves the single-use scope to the worker. Events uses that same
signal. The host keeps its existing future, queue and worker.

## Current boundaries

| Control | What it can stop today |
| --- | --- |
| [Subscription cancellation](../crates/ebo-runtime/src/reactive.rs) | A weak, owner-local slot handle closes the watch, invalidates its in-flight attempt, clears pending input and wakes parked readers and writers. Dropping just a wait releases its waker. |
| [Live process](../crates/ebo-runtime/src/program/live.rs) | Dropping an unfinished edit discards staged work between callbacks. Explicit process cancellation revokes delivery credit and closes the subscription. The last accepted record survives. |
| [Execution session](../crates/ebo-runtime/src/execution/session.rs) | Host cancellation ends an unfinished logical session and fences late replies. |
| [CLI](../crates/ebo-cli/src/live.rs) | A cancellation command runs between edits after the previous output flush. |

None of these controls interrupts a synchronous evaluator call. Keep
subscription handles on their owner. Never use a worker ID, revision,
attempt token or `DeliveryId` to target a read. A disconnected request
does not itself cancel a shared process, acknowledge an output, advance a
cursor or return delivery credit.

## Smallest integration

1. **Runtime** owns the single-use read scope, weak signal, typed stop
   reason and checkpoints in [ebo-memory](../crates/ebo-memory/src/read.rs),
   exposed through [runtime memory](../crates/ebo-runtime/src/memory.rs).
   Completion and the first live cancellation must have one atomic order.
   Check before entry, during work and at completion, including with no
   allowance. Preserve deadline and memory reasons. Nested work observes
   parent cancellation. Restore the previous context on return or unwind.
2. **Request host** keeps one publication cell per request. The
   `OnceLock<Option<CancelRead>>` has three states. Unset means pending
   registration. `None` records early disconnect. `Some` holds the weak
   signal. The existing future's drop guard closes the queue receiver,
   then records disconnect or signals the published handle. Registration
   losing to `None` cancels its own scope before entry. Reject a second
   live registration without replacing the first. Disarm on normal
   completion. Never clear or reuse the cell.
3. **Worker** installs that scope inside Ebonest's `Engine::run` around
   `exec::query_limited` only. Keep the original deadline and allowances
   and hold admission and handler permits through actual worker return.
   Check during conversion and serialization too. Suppress abandoned
   results. Preserve typed cancellation until the host has classified
   it separately from a query limit or evaluation error.
4. **Events** reuses the same weak signal if it has to withdraw that
   read. No second registration path is needed. A signal request is
   distinct from observing a checkpoint and from worker exit. Only the
   owner decides whether to accept a still-current successful result.
   Never wrap an entire `Process::apply` or terminal `Edit::step` in a
   read scope. They can publish before a final cancellation check.

Admission, refresh, updates, commit, replay, compaction and upkeep stay
outside the read scope. A cooperative check gives no deadline for an
indivisible native call, a blocked write or independently scheduled work.

## Using the result

`ebo_runtime::memory::read_scope()` returns `(ReadScope, CancelRead)`.
The first successful `cancel()` wins against completion. The worker can
still be active. Keep the outer result of `scope.run(|| work())` typed
across the worker boundary, including when the application itself returns
a `Result`. Only an outer success can carry a usable application answer.

| Outer error | Observation |
| --- | --- |
| `Cancelled::Before` | The callback never started. |
| `Cancelled::Evaluator` | A native evaluator check observed cancellation first. |
| `Cancelled::Host` | A host `checkpoint()` observed it first, for example between serialized rows. |
| `Cancelled::Completion` | The signal won without an earlier checkpoint. Discard the computed value. |

Keep any allowance failure separately. A diagnostic such as M009 cannot
distinguish these cases. The host can release its permit when the worker
returns, including any cleanup after scope exit.

## Five acceptance cases

Use barriers for the orderings below. Timeouts detect a stalled test.
Record registration, signal success, first typed observation, scope exit,
permit release and accepted output separately for each request. Record
the request identity only in the test harness. No polling task is needed.

| Case | Controlled order | Required observations |
| --- | --- | --- |
| 1. Disconnect first | Drop a queued request, then separately drop an admitted request before signal publication. Attempt registration and entry in the second case. | The queued waiter exits without a scope. Early disconnect wins the cell in the admitted case. The callback count is zero, entry reports cancellation and no result is published. |
| 2. Register first | Publish, reject a duplicate registration, then drop before entry. Repeat during a running read, once with limits and once without. Hold the worker at a barrier before its next checkpoint. | Only the first live signal succeeds. Pre-entry cancellation invokes no callback. During work, permits remain held while paused. The checkpoint stops the read, no late result escapes, and the worker becomes reusable. Exercise evaluator and host checkpoints separately. |
| 3. Stale signal | Retain a signal from read A through success, error, cancellation or panic. Enter B on the same worker and signal A again. Also force both orders at final completion. | A's retired signal returns false. B completes normally. Cancellation winning at completion suppresses A's value. Completion winning makes a later signal ineffective. Normal completion disarms the guard. |
| 4. Unrelated process | Hold the initial output of a separate acknowledged [keyed subscription owner](../integration/live/keyed.ebo) while cancelling A. Compare the pending ID and value, then acknowledge it and replay the [edits](../integration/live/keyed-input.jsonl). | The exact initial ID and output remain pending at revision 0. Only the correct acknowledgement releases credit. The peer matches the [golden transcript](../integration/live/keyed-output.jsonl), including evidence at 1, idle at 2 and removal at 3. |
| 5. Lost write acknowledgement | In Ebonest's disposable write fixture, hold an admitted write until its client disconnects. Include an acknowledged write, expired waiters and acknowledged fences. | No write installs or signals a read scope. The disconnected outcome stays **unknown** until reconciliation. After release, verify both admitted writes and both fences exactly once, no expired markers and no other changes. Never retry a non-idempotent write solely on disconnect. |

## Local results on the adopted Runtime

All five Events cases passed with the 34 selected regressions. The
Runtime handoff's 714-file source manifest has SHA-256
`87215af67d99b4908dec9b090699753bee20a03763a40cb9324a40a969cb1754`.
The clean Events build and the staged Ebonest service used matching
sources. The independent trace check rejected seven altered records.

The keyed subscription peer kept the same revision-zero ID and payload and refused
further edits before acknowledgement. Its full transcript matched after
acknowledgement. The connected query reached the second graph load
while the cancelled one exited before that load.

Ebonest's separate service build passed 22 selected tests. The controlled
service traces distinguish both pre-entry orders, evaluator interruption
with and without allowances, host interruption and cancellation at
completion. Each cancelled read held the worker permit through return,
suppressed the abandoned response and allowed two follow-up reads. A
connected time limit retained its own reason.

In the ordinary service run, the disconnected admitted write persisted.
Reopening the disposable store found exactly eight expected markers and
no expired writes. The traced write trial produced the same graph and
no read cancellation signals. The client's outcome stays unknown until
it checks the authoritative effect.

## Reproduction and scope

The [Events tests](../crates/ebo-runtime/tests/live_read_cancellation.rs)
use a real feed and evaluator, a test host with a request cell and a
permit, and the existing keyed program. A channel pauses the evaluator
inside its first graph read. The connected control reaches its second
load while the cancelled worker stops. The test also interrupts a host
between JSON rows. The permit is checked while paused and after scope
exit, then rechecked after the worker has joined. No timer orders the
test. The last case compares two indistinguishable lost replies with
zero and one committed rows on a surviving in-memory feed.

Use the shared runner guard on a shared host.

```sh
cargo test --offline --locked -p ebo-runtime --no-default-features \
  --test live_read_cancellation -- --test-threads=1 --show-output
```

The sibling `ebonest/notes/http-read-cancellation.md` describes the
original prototype. The adopted service evidence is in the local
`ebonest/target/service-runtime.pZM49vQg` directory. The Events tests
alone cannot establish HTTP cleanup or storage behavior. This
qualification applies to the local builds and changes no dependency pin.
See also the [credit](../crates/ebo-runtime/tests/live_credit.rs)
and [publication](../crates/ebo-runtime/tests/reactive_publication.rs)
controls.
