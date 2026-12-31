# Checked remote Ebo execution

`ebo-remote` is an opt-in CPU placement host for trusted, preinstalled Ebo
programs. Normal `ebo apply` and `ebo-parallel` invocations stay local. To
trace a distributed read over local pipes, see [the cluster CLI](distributed.md).
A remote job never supplies source, imports, a path, a callback or a read
capability. Use a restricted account and an OS resource limit on each host.
A child process provides supervised lifetime management. It is not a sandbox
for arbitrary untrusted programs.

## Start with a reproducible loopback check

With Rust, Python 3.11+ and OpenSSL 3 installed, run from the repository root.

```sh
cargo build --locked --release -p ebo-cli --bin ebo --bin ebo-remote
python3 -m conformance.compare_remote_cli target/release/ebo
python3 -m conformance.compare_remote target/release/ebo-remote
```

This starts real worker processes, provisions ephemeral test certificates and
verifies independent answers over mutually authenticated TLS on loopback. The
test uses `walk(12)` returning 42 and a strict diamond returning 1808. Its
temporary key material must never be deployed. It does not qualify a network
between separate machines.

## Use the Ebo CLI

Install both executables together in a trusted directory. All public
`ebo-remote` commands are available as `ebo app remote` followed by the same
command and arguments. The launcher resolves the sibling executable beside
`ebo`. This keeps program verification, process supervision and the runtime pin
identical when using either entry point. Supply limits through the two grants.
Global Ebo evaluation flags do not apply to this command.

```sh
ebo app remote --help
ebo app remote serve worker.json
# In a second shell
ebo app remote run client.json args.json run-01
ebo app remote replay run-01/events.ndjson
```

A waiting frame carries an `assigned` worker ID and epoch from the supervisor's
admission ticket. This lets the inspector distinguish an assigned worker from
a child that has actually started reporting. A recovered outstanding attempt
marks the stream incomplete even if the new worker later returns a verified
answer. The previous process may have emitted events that never reached disk.

## Deploy a single approved entry

Use the same executable bytes on every peer. Install the same source on both
sides. Distribute the reviewed SHA-256 of the file independently. Give the
controller, each worker and each observer separate certificates and private
keys. Use a dedicated trusted CA, certificates suitable for their respective
TLS roles, and a worker certificate with a matching subject alternative name.
Use absolute paths in the JSON files. Protect all private keys and argument
files. Replace the example paths, endpoints and digest with provisioned values.

For a simple function the entire source can be

```ebo
...std::prelude.
pub walk(n) = if(n == 0, 42, walk(n - 1)).
```

A worker grant in `worker.json` binds one program, function and controller.
The optional observer list contains leaf certificate files. The example binds
to loopback. On a private network bind to the explicitly approved interface.

```json
{
  "listen": "127.0.0.1:8443",
  "worker_id": 1,
  "capacity": 2,
  "tls": {"ca": "/srv/ebo/ca.pem", "certificate": "/srv/ebo/worker.pem", "key": "/srv/ebo/worker.key"},
  "controller": "/srv/ebo/coordinator.pem",
  "observers": ["/srv/ebo/observer.pem"],
  "program": {"source": "/srv/ebo/walk.ebo", "sha256": "REVIEWED_LOWERCASE_FILE_SHA256", "entry": "function", "target": "walk"},
  "budget": {"milliseconds": 15000, "bytes": 134217728},
  "diagnostic": false,
  "allow_terminate": false
}
```

The controller's `client.json` must pin the specific server leaf, verify its
name and request a budget no greater than the worker grant.

```json
{
  "workers": [{"address": "127.0.0.1:8443", "server_name": "localhost", "certificate": "/srv/ebo/worker.pem"}],
  "tls": {"ca": "/srv/ebo/ca.pem", "certificate": "/srv/ebo/coordinator.pem", "key": "/srv/ebo/coordinator.key"},
  "program": {"source": "/srv/ebo/walk.ebo", "sha256": "REVIEWED_LOWERCASE_FILE_SHA256", "entry": "function", "target": "walk"},
  "budget": {"milliseconds": 15000, "bytes": 134217728},
  "mode": "progress",
  "retries": 1
}
```

Start a worker in one shell. The process prints its bound address.

```sh
target/release/ebo-remote serve worker.json
```

Use a fresh private directory name and an argument file in another shell.
The result goes to stdout. The observer can follow complete lines of
`run-01/events.ndjson` while the run is active.

```sh
umask 077
printf '%s\n' '[12]' > args.json
target/release/ebo-remote run client.json args.json run-01
target/release/ebo-remote replay run-01/events.ndjson
target/release/ebo-remote canonical run-01/events.ndjson > replay.ndjson
```

`function` executes a single pinned call per attempt, including its ordinary
nested lazy calls. Entered compact bodies carry a `compact` backend. A
`transferred` body has handed off a tail call. Its enclosing invocation can
still fail. Compiled kernel internals stay opaque. More workers allow failover. `plan` uses the existing
parallel planner to distribute independent strict bindings across lanes. For
example, pin the source below, set both entries to `plan`, target `result`,
pass `[]` and add a second worker with a different ID and certificate. Exactly
four verified logical bindings are required. The shared input is computed once
by the worker tier. The coordinator separately checks each value before
unblocking dependents and checks the final result with sequential evaluation.

```ebo
shared = 42.
left = shared + 2.
right = shared * shared.
result = left + right.
```

The qualification policy always checks function results with the local offline
evaluator. It reproduces an evaluation failure locally for the authorized
caller. Refused grants never trigger that fallback. CPU verification adds work.
There is no claim of speedup over local evaluation.

## Protocol and authority

Each bounded request and response uses TLS 1.3, ALPN `ebo-remote/1`, a
four-byte big-endian length and a JSON envelope with `version` set to
`ebo/remote/1` and an operation in `message`. The limit is 2 MiB. The
controller checks the worker boot, runtime digest, artifact identity, entry,
mode and budget. A new evaluator epoch identifies each isolated child.
The controller alone can submit, poll results, cancel and release. A retried
identical submission returns the same ticket. A conflicting one is rejected.
Only loss and capacity errors are eligible for retries.

An observer uses a configuration with `tls` and one `worker` endpoint and a
ticket returned by the controller's authenticated submit operation. It can
use `ebo-remote events observer.json ticket.json 0` to read up to 16 frames
after a cursor and `ebo-remote snapshot observer.json ticket.json` to get
recent span states. The optional wire field `limit` in an events request
accepts 1 through 256 frames. Each page carries at most 1 MiB of frame
data. Advance by the number of frames received, since `last` describes
the entire retained prefix. The built-in collector requests the larger pages
to reduce TLS handshakes. It manages its own tickets and releases
receipts when drained. Prefer a redacted copy of its NDJSON stream for durable
subscribers. Never distribute a run directory or controller credentials.

| Limit | Behavior |
| --- | --- |
| Source and values | 64 KiB of source, up to 256 inputs and 1 MiB of values. Null, bool, signed 64-bit integer, string, list and record recursively. No floats, callbacks, opaque device values or resource reads. |
| Host | Up to eight active attempts, 12 held receipts, 32 simultaneous connections and 512 distinct attempt IDs per boot. Release receipts promptly. Abandoned terminal receipts expire on the next request after 60 seconds. Restart a drained host to rotate the boot and tombstones. |
| Budget | 1 to 300,000 ms and 8 MiB to 1 GiB of evaluator allowance. Cooperative checks cannot interrupt every native instruction. Only explicit host policy permits terminating the isolated process after a 250 ms grace period. |
| Placement | One to eight peers. At most four attempts per binding. Closed plans are at most 256 definitions and 64 levels deep. |
| Trace | Per worker attempt, up to 4,096 frames or 4 MiB of prefix, plus up to 256 recent span states within 1 MiB. Per collector file, at most 32,768 records or 32 MiB. Queue overflow and missing terminals mean incomplete coverage. Snapshots never advance a missing contiguous cursor. |

The collector uses a 512-frame FIFO. With 256 worker frames pending it
starts dropping intermediate worker progress updates. At 448 it refuses
additional worker frames, leaving room for coordinator traffic. Missing
worker history is reported even when the checked answer succeeds.

Once the supervisor has seen overflow and all snapshot keys are known,
the child can skip encoding rows that cannot affect either retained set.
It preserves original sequence numbers, updates for retained spans, root
outcomes and final transfer markers. An unusually large early row disables
this shortcut because the byte bound could change which keys fit.

The default mode `off` skips journals and event files. `lifecycle` omits
intermediate map updates. `progress` includes counters for instrumented work.
`diagnostic` requires the worker's explicit grant. Events expose structural
metadata, source ranges, opaque run/input identifiers and artifact/runtime
pins. Arguments, returned values, tokens, documents, tensors and raw diagnostic
messages stay outside telemetry. Protect the events as operational metadata.

A map can enter generated code after a varying number of ordinary calls.
Its children then show a compact prefix and one native Cranelift span for
the compiled suffix. For example, 20 compact calls and a successful native
batch of 492 items explain a 512-item map. The map owns the 512-item total.
Do not add its children to that total. A compiled fallback contributes zero
items. The outer map reports accepted progress after its checks. No events
are fabricated for instructions or progress milestones inside a kernel.

`canonical` validates, orders and deduplicates typed frames. `replay` reduces
them to a task snapshot and reports incomplete coverage. Both work offline
without loading any program. Replay establishes internal consistency of
supplied history. A file from an untrusted writer is not proof of execution.

## Clocks, work and failures

The coordinator records a bracket for each worker's local clock origin. The
child cannot start before dispatch or after its first event is received.
`alignment.lower_ns` and `alignment.upper_ns` are those bounds relative to
the coordinator's monotonic clock. Without a useful bracket, compare only
causal edges and producer-local durations. No synchronized wall clock or
one-way transfer time is assumed.

Diagnostic observation adds these local measurements.

| Span | What the duration includes |
| --- | --- |
| Admission | Controller submit through the admission reply, including a repeated request if its acknowledgement was lost. |
| Reconstruction | Worker-side artifact, identity, budget and argument checks. |
| Compilation | Linking the pinned program or compiling its strict plan. |
| Evaluation | Ordinary observed Ebo execution. Compiled instructions stay opaque. |
| Verification | Worker-side result validation. The controller separately verifies the answer in its reference path. |
| Transfer | Writing the worker result to the supervisor's private pipe. |
| Receipt | Round trip of the final status request. Its optional `launch_ns` measures supervisor admission to child launch on the supervisor's clock. |

An exact map count measures accepted elements of that map. An exact scheduled
count measures checked definitions in one plan. The scheduler advances the
count only on completion. A queued, started, failed or skipped task reports
the count already accepted at that point in the journal. For example, when
the shared definition in the diamond completes, both newly queued branches
report 1 of 4. The join queues at 3 of 4. Replay uses the same rule within
each coordinator interval. A validated reuse contributes once to that
interval and does not run a worker again.

Neither counter supplies a total for an enclosing invocation of unknown
size. Estimated bounds are displayed only when supplied
by a producer. There is no inferred percentage or ETA for unknown work.
Missing pages, an incomplete worker journal or a failed final drain produce a
coverage marker when the coordinator output remains available. Its count is
unknown. Failure categories come from the protocol's closed enumeration.

## Cancellation, shared work and recovery

These commands use the same controller configuration on the host that owns
the private run directory. A new run creates `owner` as the first consumer.
To keep a shared run alive, retain it before revoking the original consumer.
Treat each returned consumer ID as private.

```sh
ebo-remote retain client.json run-01
ebo-remote cancel client.json run-01 owner
ebo-remote result client.json run-01 "$CONSUMER"
```

While a second consumer remains, cancellation returns `retained`. The worker
continues and the original invocation no longer returns its value. A retained
consumer can read the result once the check succeeds. An already published
result wins a late cancellation. To revoke the last consumer, run
`ebo-remote cancel client.json run-01 "$CONSUMER"`. For an unshared run use
`ebo-remote cancel client.json run-01`.

The last revocation is serialized with result publication and persisted before
the controller asks a worker to stop. The worker can acknowledge while an
evaluator is still running. Only a terminal supervisor result or a tombstone
from the same host boot confirms termination. An unreachable worker or a
changed boot returns `unconfirmed`. Reissue the cancellation to check again.
Native code may run to the next safe point. A worker with `allow_terminate`
may kill its isolated evaluator after 250 ms. An observer has no such grant.
Cancellation revokes future acceptance. It cannot undo any effect.

After a controller failure, use the original configuration and inputs.

```sh
ebo-remote resume client.json args.json run-01
ebo-remote replay run-01/events-01.ndjson
```

`resume` takes the coordinator lock and verifies the runtime, program,
inputs, controller certificate, ordered worker certificates and current
worker grants. It asks the hosts to stop outstanding attempts and never
accepts a superseded reply. An unconfirmed attempt may still consume CPU.
Retries are restricted to the approved deterministic functions. Previously
verified values are checked again locally. They have `replayed` receipts
and cause no new dispatch or new accepted count. A cancelled run cannot
resume. A fresh invocation requires a new directory.

An interrupted controller can leave a worker holding results after its
observer disappears. During resume, the controller freezes the checkpoint's
last issued attempt number for each task. After asking pending attempts to
stop, it sends a controller-only `reclaim` request to each authenticated
worker. The request names the current worker boot, the run and those attempt
limits. A worker frees only matching terminal slots, keeping its duplicate
protection until boot rotation. Active work, later attempts and other runs
are untouched. Repeat requests are safe. Receipt ownership is still decided
by the private checkpoint and independent verification.

Reclaiming an orphan or failing to confirm cleanup marks the stream
incomplete. Normal expiry remains available if the controller never
reconnects. A restart preserves the four-attempt limit across intervals.

The original event stream and the next 15 intervals have separate files and
coordinator epochs. To inspect a combined history, join the complete lines in
interval order within the trace size limit, then use `replay`. It reads only
the supplied events and contacts no workers. A partial final line is reported
as incomplete. `canonical` refuses a truncated record. Keep the original
history when a gap is present.

Keep the run directory on a trusted private local filesystem with working
file locks, atomic rename and sync. The owner-only checkpoint may include
actual values and input digests. Never share it with viewers. Its 40 MiB
limit is separate from the event limits. The checksum detects damage and
does not authenticate a writer who controls the private directory.

On Linux, exercise live delivery, crashes, retries, signal handling and
a delayed loopback partition with synthetic inputs.

```sh
python3 -m conformance.compare_remote_recovery target/release/ebo-remote
```

## Check two provisioned worker endpoints

The acceptance command uses a fixed, synthetic four-definition plan. Start
with a complete rehearsal on one Linux machine.

```sh
python3 -m conformance.qualify_remote_hosts target/release/ebo loopback.json --loopback
```

For operator-provisioned hosts, place the exact same source file on both
workers and the coordinator. Use this command to generate it from the reviewed
checkout in a new directory. The fixture has no trailing newline.

```sh
python3 -c 'from conformance.compare_remote import DIAMOND; print(DIAMOND, end="")' > diamond.ebo
sha256sum diamond.ebo
```

The SHA-256 must be
`d4062d929522ee8deae1e3048b18e1779c303bfdd3b226274d58660ecc0c95a1`.
Review the program and pin that digest in the three grants. Set `entry` to
`plan`, `target` to `result` and the client mode to `progress`. Give each
worker a distinct ID and its own server certificate. Authorize one controller
and one separate read-only identity on both workers. Use only endpoints set
aside for this test. The observer file is the TLS object with the three
absolute paths `ca`, `certificate` and `key`. Keep all private material outside
the checkout. The rehearsal's temporary CA and leaf keys must stay local.

Run `ebo app remote serve worker.json` on each worker. On the controller,
supply the two approved endpoints and their matching certificate files in
the client grant, then run the following command with a new report path.

```sh
python3 -m conformance.qualify_remote_hosts target/release/ebo hosts.json \
  --client client.json --observer-tls reader-tls.json
```

This checks the result against independent arithmetic, four logical receipts,
both assignments and their live events before plan completion, runtime pins,
clock brackets, offline replay, a completed resume and refusal of the observer
as a controller by each host. Startup to observation is measured on one
clock. The report omits addresses, tokens and private arguments.

Two endpoints can share one physical machine. Establish separate host
placement independently, record the test network conditions and verify the
clock uncertainty treatment under controlled skew before closing the
multi-machine gate.
