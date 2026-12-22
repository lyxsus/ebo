# Typed observations and replay

A binding can suspend when it reaches a missing input. The [camera example](../examples/training/session.ebo) uses a direct annotation for each reply type.

```ebo
image: Float32[2] = observe("camera").
prediction = image[0] + image[1].
label: Int = observe("human", prediction).
answer = [prediction, label, label].
```

Build the CLI with `cargo build --locked -p ebo-cli`. From the project root, run the following in a shell with jq. Choose a fresh directory for each run. Each invocation is a new process.

```sh
bin=target/debug/ebo
src=examples/training/session.ebo
d=$(mktemp -d)
"$bin" app session start "$src" answer demo-1 "$d/first"
jq '{id: .pending.id, value: [1.5, 2]}' "$d/first" > "$d/image"
"$bin" app session resume "$src" "$d/first" "$d/image" "$d/second" --permit camera
jq '{id: .pending.id, value: 4}' "$d/second" > "$d/label"
"$bin" app session resume "$src" "$d/second" "$d/label" "$d/end" --permit human
"$bin" app session inspect "$d/end"
"$bin" app session replay "$src" "$d/end" | jq .result
```

The second request carries the prediction 3.5. The final result is `[3.5,4,4]`. Only one reply supplies both uses of `label`. Giving two calls the same channel and payload still creates distinct requests. Give independent sessions different logical names. Each successful write creates an immutable checkpoint and prints it on stdout.

## Types and effects

- Use `observe("camera", Float32[2])` or `observe("human", Int, prediction)` inside expressions. A direct annotation lets you omit the type. With two arguments the second is a type if it names a supported contract, otherwise it supplies a payload for the direct annotation.
- Use JSON strings for String, IRI and base64 Bytes, signed 64-bit integers for Int, booleans for Bool and finite numbers for Float32 and Float64. Dense tensors accept rectangular arrays of matching rank, element type and extents, or an object containing exactly `dtype`, `shape` and `base64` with the [binary layout](binary.md). Use binary above 1,048,576 elements. Floating replies must be finite. The payload and final value may contain nested lists, typed tensors, scalars, tagged IRIs, exact values and buffers.
- The ordinary evaluator never contacts a sensor. An unused branch never prompts. A session emits a request for the first unresolved demand and stops. The host acquires the observation separately and grants a channel for one resume. `typecheck` lists possible host calls without evaluating them.
- A reply is exactly `{"id":"…","value":…}`. Redelivering an identical reply to a later checkpoint returns that checkpoint. A different value for an already accepted request fails. Resuming the same earlier checkpoint with different choices creates separate histories. Hosts that perform external writes still need durable, atomic deduplication by request ID.

## What a checkpoint preserves

The `ebo-session/1:cpu-checked` profile uses the linked program plus an accepted input prefix as the continuation. It records the selected target, session name, linked source and SafeTensors identity, import edges, acquired RDF input digests, typed request sites, payloads and replies. A request ID covers its ordinal and the entire preceding history. Moving the project intact preserves these IDs. Keep the original program and data available. No network access, model handle, secret, or live authority is stored.

`inspect` checks the file digest without running Ebo. `replay` relinks and rechecks all previous observations and compares the resulting request or value. `resume` verifies that history before evaluating the next prefix. This reconstructs pure bindings and their type evidence. Cost grows with the work repeated at each suspension. The profile allows up to 65,536 demands and files up to 64 MiB. A local digest detects corruption. A malicious writer can recompute it, so authenticate externally supplied checkpoints and restrict project reads in the host. Treat checkpoint files and stdout as sensitive observation data.

The [process tests](../crates/ebo-cli/tests/session.rs) cover relocation, stale graph and module revisions, request order, branching, denied channels, duplicates, invalid shapes, nonfinite data and damaged receipts.

## Resident execution

Use `app session serve` to keep one checked interpreter suspended at its
current demand. Each live trajectory has its own evaluation stack,
bindings, optimizer state and accepted replies. A reply resumes the same
call to `observe`. The host can ask for a portable copy at any pause.
A restore reconstructs the trajectory once and verifies its pending
request or terminal result before accepting more replies.

```sh
cargo build --locked --release -p ebo-cli
target/release/ebo app session serve --offline examples/training/session.ebo answer \
  --capacity 2 --permit camera --permit human --device cpu
```

Write one JSON command per line to stdin and read one response line from
stdout. To try the camera program interactively, begin with the following.

```json
{"op":"start","session":"demo"}
```

Copy `pending.id` into the next message and use the channel named in
`pending.channel`. Repeat with the *new* ID for the human answer.

```json
{"op":"reply","session":"demo","channel":"camera","id":"<first ID>","value":[1.5,2]}
{"op":"inspect","session":"demo"}
{"op":"checkpoint","session":"demo"}
{"op":"reply","session":"demo","channel":"human","id":"<second ID>","value":4}
{"op":"close","session":"demo"}
```

A self-contained driver for [online adapter training](../examples/training/resident.ebo)
uses the same wire protocol. This example keeps a packed projection
and both Adam moments through three observations. It uses the Python
standard library as a host. Ebo performs all numerical computation.

```sh
python3 - <<'PY'
from conformance.compare_resident import serve, supply
with serve("target/release/ebo","examples/training/resident.ebo",["labels"]) as send:
    state = send("start","adapter")
    for labels in [[0]*5, [1,0,1,0,1], [0]*5]:
        assert state["pending"]["channel"] == "labels"
        state = supply(send,state,labels)
    assert state["result"][0] == 3 and state["work"]["chunks"] == 9
    checkpoint = send("checkpoint","adapter")["checkpoint"]
    send("close","adapter")
    restored = send("restore","adapter",checkpoint=checkpoint)
    assert restored["result"] == state["result"]
    print(restored["result"][:2])
PY
```

| Operation | Result |
| --- | --- |
| `start` | Open a fresh session. `state` is `pending` or `done`. |
| `reply` | Validate the ID, grant, channel and type. Return the next pending demand or final result. A matching redelivery returns the current state. |
| `inspect` | Return the current state, live work counters and device profile without advancing. |
| `checkpoint` | Return a compact, sealed `checkpoint` object. Persist it separately if recovery is needed. |
| `restore` | Supply the saved object as `checkpoint` and the same `session`. Open a free slot under the same program, target, dataset pins and device profile. |
| `close` | Release the trajectory. The worker can serve another one. EOF closes all slots. |

**Authority and retries.** Permissions come only from `--permit` at
process startup. Every new reply must match an allowed channel. An
identical duplicate also needs a grant. A restored receipt is verified
history and grants no future access. The host must authenticate the origin
of saved checkpoints. Choose unique session names for independent runs.
A malformed, denied, conflicting or stale reply returns `ok:false` and
leaves the pending request intact. A terminal program error releases the
slot. An interrupted process loses progress since the last saved checkpoint.

**Batching and limits.** An input line can be an array of 1–256 commands.
The server parses the outer frame before dispatch and replies in order.
Operations in a batch execute serially and succeed or fail independently.
The default capacity is four slots. Set `--capacity` from 1 through 16.
A completed session occupies a slot until closed. A frame allows 64 MiB
plus 4 KiB of envelope space. Compact checkpoints retain the file
profile's 64 MiB limit. Each session permits up to 65,536 demands. The
stream is local to the process, with no listening socket.

**Model lifetime.** Imported sources and SafeTensors snapshots are
captured at startup. Each worker links those pinned inputs once, then
reuses immutable unkeyed affine handles backed by those exact archive
views. By default each worker reserves up to 512 MiB for group pairs and
potential device copies across 512 cached handles. Set `--model-cache-mib N`
per worker. Zero disables reuse across evaluations. The limit changes
retention, independent of the program and checkpoint identity. Reserve
enough per worker for the entire model if each pass reads every layer.
For example, `--capacity 1 --model-cache-mib 3584` covers the tested
36-layer affine Qwen3-4B readout. A larger limit allocates space only as
needed. The host must also budget for the archive, live arrays and stacks.

This cache excludes tensors supplied by observations and weights created
during learning. Worker
eviction affects reuse across trajectories. The live engine can still hold
weights referenced by its own bindings. `work.handles` counts creation
and reuse over the worker's lifetime. Product and chunk counters are per
trajectory. See [kernel reporting](affine.md#what-ran) for their scope.

CPU checkpoint objects are interchangeable with the file protocol.
Metal uses `ebo-session/1:metal-checked`. Restore those with a Metal
worker. The `auto` setting reports its actual profile and any device
fallback. Avoid assuming bitwise equivalence between hardware profiles.

**Rust embedding.** `ebo_runtime::program::session::Resident::new` borrows
a linked program. Call `run` with the graph reader, target, session,
optional checkpoint and a handler. Use `Pause::request`, `work` and
`checkpoint` inside the handler. `Pause::accept(reply, permit)` returns
`Some(Accepted)` for a checked reply, `None` for a matching retry, or
an error. To preserve a pending demand on a recoverable host error,
handle that error within the callback and obtain a corrected reply.
Returning an error from the callback terminates that trajectory.
