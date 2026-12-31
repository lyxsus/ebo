# Ebo Live steering protocol

## Live execution graph

Build both executables with `cargo build --locked --release -p ebo-cli --bin ebo --bin ebo-remote`. Set `observe: true` in the host. In another terminal, point the viewer at the same directory once it exists.

```sh
python3 -B tools/live-debug.py /tmp/new-investigation
```

Open the private loopback URL printed by the viewer. It refreshes every second. Select a case to inspect a turn, its source, released observation, diagnostic, token use and module-qualified calls. **Open in Eboscope** shows the actual execution tree, lanes and dependency edges for that cell, with a separate read-only link. Use Ctrl-C to close the viewer. The default projector and UI come from the sibling Eboscope checkout. Override the checkout or canonical decoder with `--eboscope PATH` and `--remote PATH`.

Use `--export /tmp/report.html` to write a standalone snapshot instead. It includes the local result and task tables. Only the live server provides interactive Eboscope links. Protect the folder, URLs and export as sensitive data. The viewer requires no provider key or LangSmith access and accepts no execution commands.

* The research host writes `progress.ndjson`. With observation enabled it invokes `ebo app scope --session --observe NEW_DIRECTORY`. The CLI owns the destination and records local `ebo/observation/1` frames in `native/turn-N.ndjson`, one journal per research turn. A separate reader drains the native journal while evaluation proceeds. A parse failure may have a diagnostic and no native tasks.
* The viewer uses Eboscope's projector and the typed `ebo-remote canonical` decoder. The host joins model turns to native events by turn number. The graph records interpreter execution only. Model latency and independent verification are separate phases. This path does not allocate remote workers.
* A finite suite displays checked cases divided by scheduled cases, and shows passes separately. Exact native work such as map items has its own percentage. An open-ended investigation shows its current phase, turns and budgets. It has no known denominator.
* Keep the model-facing conversation, research data and observations separate. The native journal uses opaque run identifiers. Local submissions and released text in the surrounding host logs may be sensitive even when tracing is disabled.

### Branch history

Pass `history: true` to the runner or set `"history":true` when opening a native research session. Each cell can query `ctx::execution` as an ordinary immutable Ebo record. The [S1 qualification](live-steering.md) covers this read-only capability. Use `--observe` as well to save full per-turn task journals for the debugger. Neither option requires the other.

The record is scoped to the current researcher in the current session. Its `cursor` counts earlier attempts. Its `revision` counts accepted cells. Its `attempts` list is chronological, omits the currently evaluating cell and contains only the following metadata.

| Field | Meaning |
|---|---|
| `attempt` | One-based position in this branch, including rejected cells |
| `base`, `revision` | Accepted cell count before and after the attempt |
| `outcome` | `accepted` or `rejected`, including validation of control requests |
| `graph` | Native root `phase`, optional error `code`, counts of `events`, `tasks` and `omitted` tasks |

The native reply also includes the attempt's `receipt`. The host correlates it with the session, researcher and turn. An attempted cell can fail before evaluation, leaving a null phase and zero graph events. A completed evaluation can still request an invalid action and be rejected. Rejections consume turns while preserving the accepted prefix. Protocol errors such as addressing a suspended researcher never start an attempt.

A child starts with an empty history. Its cells never enter the parent's list. A parent records its own delegation. A terminal reply carries its receipt to the host even when the branch closes. History lives only in the active research stack, bounded by the native 64-turn ceiling. It omits source, result values, raw diagnostics, file contents and timing. Observations released to Luna use the same disclosure budget as other cell outputs.

### Active execution snapshots

For S2 the trusted host opens a research session with both `history: true` and `live: true`. The root researcher can evaluate `ctx::execution::runs` in an ordinary cell. Each entry includes a session-local name, current phase, journal cursor, omitted task count, truncated counter count and a list of measured counters. A counter names its task, kind, phase and native work record. Only exact counters support an accepted fraction. Keep units and totals local to that task. An empty list offers no measured fraction, even for a completed job.

The [native runtime](../crates/ebo-runtime/src/program/scoped/watch.rs) takes a fresh view at cell entry. Older saved views remain unchanged. The list is private to the authorized root. Children do not inherit it. The observer receives no worker source, page text, result, credentials or channel. The host performs these operations over its private connection.

| Operation | Host request | Result |
|---|---|---|
| Register | `{"op":"watch","name":"sample","source":"app::page(ctx,0,1)","pages":[1]}` | Start an isolated single-cell evaluation of the same frozen app using a separate page manifest. Reserve one native turn. |
| Await | `{"op":"waitRun","name":"sample"}` | Wait until a read is pending or the worker terminates. The same pending request remains observable until answered. |
| Supply | `{"op":"supplyRun","name":"sample","request":1,"text":"granted page"}` | Answer exactly the pending read identified by the job and request number. The worker resumes. Await again to obtain its next boundary. |

Worker source cannot issue host protocol operations. The host can finish servicing existing workers after the observer submits. Closing the session disconnects unanswered reads and joins the threads. A session admits at most four named jobs with up to 256 page requests each. Each snapshot shows at most 32 measured counters per job. Existing scoped fuel, memory, process CPU and frame limits still apply. Each job is sampled independently. The combined view has no cross-job atomicity guarantee.

Use `runApplication` with the `live` option in the [model host](../tools/research.mjs). Supply a `jobs` array with names, Ebo sources and page counts. Trusted `before` and `after` callbacks can use the host port to coordinate page availability. The runner records lifecycle metadata separately from the model conversation. Only observations selected by generated cells enter the conversation through the existing disclosure gate.

### Input dependencies

For each watched job the host may opt into provenance by setting `origins` alongside `pages`. Each entry is a private, nonempty string of up to 128 bytes identifying an immutable file version in this session. A resource changed since the previous read requires a new key. Reuse a key across jobs or slots only if the host authorizes disclosure of their shared identity. Omitting the field preserves the original snapshot shape.

```json
{"op":"watch","name":"sample","source":"app::page(ctx,0,1)","pages":[2],"origins":["report-v4"]}
```

The native runtime checks that the file count matches the grant and that one version always has the same page count. It checks repeated deliveries of a page against its first content digest across all participating jobs. A conflict leaves the request pending. The digest and host key remain private. The host is responsible for assigning trustworthy version keys, including for pages that have never been delivered.

Each authorized job now has `r::provenance`. The observer can query the following fields in any Ebo expression.

| Field | Meaning |
|---|---|
| `program` | Session-local integer identifying the exact source and observable resource shape within the frozen application. Different spellings may yield different IDs. |
| `reads` | Ordered deliveries, including repetitions. Each has a zero-based file `slot`, a session-local resource version ID `input` and a one-based `page`. A grant or unanswered request adds no edge. |
| `complete` | True only when the job has completed successfully. Waiting, running and failed jobs expose a prefix. |

The evidence describes actual scoped page dependencies. It does not establish semantic equivalence of different programs, purity of external effects or authority to discard a job. The interpreter never chooses which computation to retain.

## Protocol

The [native scheduler](../crates/ebo-runtime/src/program/scoped/research.rs) runs inside `ebo app scope --session`. Send newline-delimited JSON over a private pipe. The experiment uses [this Ebo application](../packages/agent/research-files.ebo) which links the [research library](../packages/agent/research.ebo) and [file library](../packages/agent/files.ebo). Other hosts can supply their own app and arbitrary data resources. The [Node host](../tools/research.mjs) handles conversations, disclosure, provider budgets and tracing. It never chooses objectives or generates research cells.

1. Open a fresh connection with `{"op":"research","app":"…","modules":{},"resources":[],"turns":16,"depth":3}`. The returned status names the active researcher, remaining subtree turns, remaining accepted cells, depth and spawn availability.
2. Send `{"op":"turn","id":0,"source":"app::modules(ctx)"}`. Use the returned `next` status for subsequent calls. An ordinary value is a local observation. A rejected cell consumes a turn and leaves accepted state intact. Only the current researcher can run.
3. A model may call `app::spawn(goal,indices,turns)`. Ebo validates the request, suspends the caller and issues a new researcher ID. The trusted host starts a fresh conversation from the returned goal and the local inventory of the selected grants. The child shares frozen code and sees only the selected resources, indexed in selection order. It gets fresh scratch, artifact list, and source history. Grant granularity is one resource, a file in this adapter. A goal can itself contain evidence and passes through the disclosure check.
4. A child may recurse under the same rules. It can finish with `app::report(summary,value)` or `app::submit(value)`. Ebo attaches the original native value to the immediate caller. Only a bounded summary and the new local artifact index are sent back into its model conversation. The caller can compute over `app::artifact(ctx,index)` or include it in another result. A missing report yields no artifact. Reports remain attributable to the issuing researcher through nested calls.
5. `{"op":"cancel","id":1}` unwinds the current frame without a result. Closing the connection discards the stack. The stack runs one researcher at a time. Live suspension survives model I/O in the same process. Durable restart of the entire research tree and model conversations is outside this protocol.

### Journal subscriptions

Set `subscriptionBytes` on a live research session to grant 1–1500 cumulative notification bytes. A root cell can install or replace a monitor by exporting `pub monitor(events)` and emitting `std::logic::emitValue(0,info:(control:"subscribe"))` from `pub run(ctx)`. Use control `"unsubscribe"` to remove it. The accepted cell step identifies the subscription revision.

The embedding host polls with `{"op":"poll","id":0,"revision":1,"bytes":32}` using the actual revision and remaining allowance. The monitor receives one flat list of new journal transitions in registration order and then sequence order per worker. Fields are `job`, `sequence`, `task`, `parent`, `kind`, `phase`, `work` and `dependencies`. Task zero identifies an evaluation root. Task success is distinct from acceptance of an application result.

A callback costs one shared native turn and runs without page reads, control dispatch or a journal of its own. Empty projections advance the cursors silently. Nonempty lists are charged against both native and model disclosure allowances. A repeated poll with no new events costs nothing. Failure leaves cursors unchanged. Replacing a monitor starts at the current journal heads and preserves the remaining allowance. Reconcile against snapshots when coverage is incomplete, including batches above 256 events. Delivery is session-local. A lost transport reply after a successful poll is not recoverable through that poll.

Opening `tools/live-debug.html` directly displays a local picker for exported HTML or snapshot JSON. For live updates use the local URL printed by `python3 tools/live-debug.py RUN_DIRECTORY`.

### Guarded result delivery

For asynchronous input, set `guarded: true` alongside `live: true` on a research session. The returned status includes a generation. Capture it when a model request starts and supply it on the corresponding `turn`. A stale proposal returns `superseded` before evaluation, even for a submission or spawn. Every dispatched proposal advances the generation. A superseded provider response still spends the provider turn.

The host can opt individual workers into result release with `publish: true` at registration. After a successful terminal result the trusted host can submit `{"op":"publishRun","id":0,"name":"sample","generation":0,"bytes":256}` with the current generation and disclosure budget. The runtime returns a bounded update with its ID, base generation, worker, journal cursor and value. Repeating the publication returns its original ID without another payload. The grant is separate from observing graph metadata. The host must only grant publication for values suitable for release to the current researcher.

The model adapter runs the host's optional `live.during(watch,publish)` callback while awaiting the provider. If an update supersedes the proposed tool call, it pairs that call with its rejection and authorized update, then requests a continuation. No assistant message is edited in place. The provider need not implement an interruption protocol. This session-local mechanism does not resume across process failure.

### Cooperative cancellation

A host may explicitly mark a watched job `cancellable: true`. Only the root researcher can request cancellation, using the name and journal cursor of a job that is waiting for input. For example, given the job record `r`, emit `std::logic::emitValue((name:r::name,cursor:r::cursor),info:(control:"cancelRun"))`. The native owner validates the grant, phase and cursor before disconnecting the unanswered input request. This is a scoped page boundary. It does not preempt CPU work, cancel a provider request or roll back already delivered inputs.

The acknowledgement includes the job, base cursor, request, final journal cursor, cancelled phase and a duplicate flag. It is returned only after joining the worker. Repeating the same request reuses the acknowledgement. A stale request, late page reply or attempted publication of a cancelled job is rejected. Other workers continue independently. The journal can record an error while unwinding the aborted read. The authoritative cancellation state is the owner's acknowledgement.

### Versioned proposals

An embedding host can supply a guarded session with a `revisioned` record containing `premise` (the first input) and `verifier` (trusted Ebo source). In a cell, `ctx::premise` holds the current revision and value. Emit `std::logic::emitValue(candidate,info:(control:"propose"))` to stage a checked proposal. The verifier runs in a separate frozen context with `ctx::input::premise` and `ctx::input::candidate`. Only a plain boolean true accepts the candidate. No generated modules, monitor callbacks or page reader are provided to this verifier. The verifier is part of the host's trust boundary. Its own independent evaluation receives the scoped fuel limit and records fuel on success.

Corrections carry a target researcher ID, an idempotency key, a base premise revision, the current proposal generation and a replacement value. For example, a host may send `{"op":"correct","id":0,"key":"change-1","base":0,"generation":1,"value":24}`. A matching retry returns a duplicate receipt. A conflict, stale base or ineligible owner is rejected. Up to 32 changes are retained within the session, subject to native transfer limits. An accepted correction advances the generation and premise revision, preserving prior accepted code and scratch. Final submission requires a previously verified proposal and a fresh independent check against the current premise.

### Selective recomputation

A revision contract can declare up to 16 named outputs in `nodes`. Each has a unique `name`, a `keys` list of up to 32 premise fields and a trusted Ebo `source`. Its evaluation gets only those input fields in `ctx::input` and no reader or generated cell history. This supports direct dependencies on fields of a JSON record. An application must declare the necessary fields. There is no inference of arbitrary semantic dependencies.

The ordered list `ctx::derived` exposes each node's name, keys, current flag, value and last receipt. A root can issue `std::logic::emitValue(names,info:(control:"derive"))` for an explicit list of node names. Dispatch evaluates exactly the requested nodes, including any current ones requested again. One bounded cell dispatches at most 16 independently fuel-limited computations. A successful batch records a new sequence number, input revision and fuel for each computation. Failed batches publish no results. The previous receipt survives invalidation for comparison while a stale value is cleared. Verification requires every output current. A correction compares each declared input projection and preserves unaffected values and receipts.

### Routing review to an active descendant

Revision contracts belong to individual Ebo research frames. To assign one to a fresh active frame, the host sends `assignReview` with the exact `path` of researcher IDs from root to target, the current guarded generation and a `contract` in the same shape as `revisioned`. The native interpreter rejects another path, a stale generation, a frame that has already accepted code or an existing contract. A successful assignment advances the generation. Only the target receives its premise and review capability. A later `correct` operation must name the active target's ID and current revisions. A child uses `app::report` for its verified submission. Parent researchers see only authorized reports and their own state.

The synthetic host supports `live.reviewAt` for an already open research stack created by the trusted fixture prefix. It resumes each owner's original goal when Ebo returns control. The capability is limited to the active path. Completed siblings are immutable, and a correction to a suspended or closed branch is rejected rather than silently routed to another owner.

### Outcome feedback

Opt in with `feedback: true` on a native research opening with history, live observation and a subscription allowance. The embedding host can append a bounded record of past outcomes with a request such as `{"op":"feedback","id":0,"revision":1,"cursor":0,"evidence":[{"job":"j7","review":true}]}`. Use the active subscription revision or zero when no policy is installed. The cursor is the count of already accepted feedback records. Use the returned `feedback` count for the next append. A successful append advances the generation if guarded execution is enabled.

The root can read `ctx::execution::feedback` in subsequent cells. Each entry has a one-based cursor, the original subscription revision and the supplied evidence. Replacement preserves old labels. Only the active root can receive updates. A child has no feedback binding. Duplicate cursors and mismatched revisions fail without consuming the next slot. Each session accepts up to 16 records of at most 4096 serialized bytes each. The host is responsible for the accuracy and authorization of supplied data. This is an in-process evidence log. It does not infer labels, choose a monitoring rule or persist across restarts.
