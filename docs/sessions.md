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
"$bin" session start "$src" answer demo-1 "$d/first"
jq '{id: .pending.id, value: [1.5, 2]}' "$d/first" > "$d/image"
"$bin" session resume "$src" "$d/first" "$d/image" "$d/second" --permit camera
jq '{id: .pending.id, value: 4}' "$d/second" > "$d/label"
"$bin" session resume "$src" "$d/second" "$d/label" "$d/end" --permit human
"$bin" session inspect "$d/end"
"$bin" session replay "$src" "$d/end" | jq .result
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
