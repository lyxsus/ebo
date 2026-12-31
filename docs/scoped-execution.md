# Execution contexts

An `ExecutionContext` is an immutable Ebo value. It holds selected application code, native bindings and the state of a completed sequence of cells. A host can pass it to a function, store it in a record, or keep two successors to compare alternatives. No model, network service or playground is required.

## Start from a running application

[The session example](../integration/scoped/session.ebo) uses a granted observation to receive an order and a submitted program. Here is the same pattern with a fixed order, using the adjacent [pricing module](../integration/scoped/pricing.ebo).

```ebo
...std::prelude.
{ executionContext, evaluate, branch, inspectContext } = std::logic.

pricing = src::"./pricing.ebo".
order = (quantity: 3, price: 7).
base = executionContext((app: pricing, bindings: (current: order), fuel: 2000)).
quote = "app::total(ctx::current)".
a = evaluate(base, quote).
b = evaluate(branch(base, (current: (quantity: 6, price: 7))), quote).
result = (original: a::value, alternative: b::value, initialStep: inspectContext(base)::step).
```

This produces 21, 42 and 0. The host selects the linked module and names the bindings visible to submitted code. Passing the module grants access to its source and all reachable linked Ebo dependencies, including private source text. Export rules still govern calls. Only already linked edges resolve. The runtime assigns dependency names such as `dep1.ebo` instead of forwarding host filesystem locations. Choose a narrow entry module when the larger application contains sensitive code. Do not include secrets in bindings.

An application can also supply source text or a canonical program graph as `app`, along with an optional dictionary of dependencies. Omit `app` for a data-only scope. The host explicitly selects the current values. Subsequent edits outside the scope do not change the snapshot.

## Evaluate, recover and branch

- `executionContext(options)` accepts `app`, `modules`, `bindings` and `fuel`. Invalid grants or configuration fail at creation. Import `ExecutionContext` from `std::types` for type annotations.
- `evaluate(c, source, input: value)` runs one cell. The optional input remains native. Sources can be expressions, modules with `pub run(ctx)` or canonical Ebo program graphs. The expression form opens the standard prelude. Use explicit imports in modules.
- A successful result has `ok`, `value`, `context`, `info`, `type`, `fuel`, `syntax`, `calls` and `qualifiedCalls`. The successor advances exactly one step. A rejected cell returns `ok: false`, an `error` diagnostic and the original `context`. Check `ok` before reading `value`. This covers ordinary parse, link, budget, capability and evaluation errors. Process termination still requires host recovery.
- Evaluate twice from the same context to fork. `branch(c, changes)` replaces or adds top-level bindings on one branch while sharing the application, preceding modules and state. Neither operation mutates its parent.
- `inspectContext(c)` returns `app`, `bindings`, `state`, `step` and the per-cell `fuel` limit. Context handles are opaque to child code, JSON and portable value transfer. A context can be held in memory. To persist across restarts, store the authorized inputs, revision and accepted cells.
- A cell sees binding fields on `ctx`. Use `ctx::bindings` for the original record, including any names shadowed by `app`, `state`, `step`, `input`, `scratch` or `bindings`. The alias `prev` refers to the prior module's exports. `ctx::step` starts at zero.
- Return an ordinary value to keep state unchanged. Import `emitValue` from `std::logic` and return `emitValue(value, state: next, info: details)` to change state and attach information. Both named arguments are optional. Only this explicit return form carries transition semantics. A record like `(control: "manual", value: 42)` is ordinary data.
- A child cannot create or receive a context handle or perform nested execution. It uses the same bounded evaluator as [invokeGraph](graph-program.md), with the additional ability to emit state. Each new cell links and checks its program. It shares the frozen description and prior frames without executing earlier cell bodies again.

Run `ebo run --offline examples/logic/context.ebo --select main` to see recovery and branching. Both continuations use the same saved state. One produces 14 and the other 17.

## External hosts

For interactive sessions, start `ebo app scope --session`. Write one JSON object per line and read one response per line. The following example keeps the first step's state, recovers from a rejected step, then forks.

```sh
ebo app scope --session <<'EOF'
{"op":"open","context":{"order":7}}
{"op":"step","from":0,"cell":{"source":"work::keep(ctx::order, true)"}}
{"op":"step","from":1,"cell":{"source":"ctx::missing"}}
{"op":"step","from":1,"cell":{"source":"ctx::state * 6"}}
{"op":"step","from":1,"cell":{"source":"ctx::state * 2"}}
EOF
```

The replies identify root 0, snapshot 1, a diagnostic, snapshot 2 with value 42 and snapshot 3 with value 14. An error creates no snapshot. All steps have zero replay fuel. The host selects which successors to retain after its own validation. Keep IDs private to one connection. Never accept a model-selected ID. `open` accepts the same application, dependencies, context and fuel as the batch adapter. `step` also accepts an optional graph preview offset.

Each process supports one root and 64 successful successors with a depth of at most 16. Closing stdin releases all snapshots. The Unix CPU limit applies to the whole process. Set a wall-clock timeout and retain a durable replay path for eviction or unexpected exit.

## Batch compatibility

`std::logic::invokeScoped(request)` and one-shot `ebo app scope` remain available. Batch mode evaluates the supplied prefix again. Use `evaluate` when the Ebo host needs to catch a cell failure and continue. These adapters supply the [work library](../packages/agent/work.ebo) for existing agents. The first-class API uses `emitValue` directly.

```sh
printf '%s\n' '{"app":"...std::prelude. pub total(o) = o::quantity * o::price.","context":{"session":{"current":{"quantity":3,"price":7}}},"cells":[{"source":"app::total(ctx::session::current) * 2"}]}' | ebo app scope
```

Send one JSON object to stdin and close it. Read the response from stdout. Check the process status, then check for an `error` field before reading `value`. A rejected program returns a diagnostic with no partial result. Abnormal termination or an operating system limit can leave no response. Set a parent timeout. The command accepts up to 1 MiB and emits up to 512 KiB, with a 192 MiB allocator ceiling and a four-second CPU limit on Unix. Those process limits apply to the CLI adapter. The in-process primitive runs under its caller's process limits.

## Request

| Field | Meaning |
| --- | --- |
| `cells` | Required list of up to 16 records with `source` and optional `input`. An empty list returns application metadata under `app`. |
| `app` | Optional root program, up to 64 KiB. Supplying this grants access to its source as well as its public functions. |
| `modules` | Optional record of linked dependencies keyed by flat `.ebo` filenames. Use up to 16 files, 128 KiB each and 256 KiB combined. Keys use ASCII letters, digits, hyphens and underscores before the extension. The runtime reserves `app`, `work` and numbered cell names. Unused dependencies are rejected. |
| `context` | Optional record. Choose only fields the submitted code may read. `session` is a convention the host can populate. |
| `fuel` | Integer from 1 to 100,000 per cell, default 100,000. Replaying the prefix consumes fuel again. |
| `offset` | Starting triple for graph previews at the JSON boundary. |

Each cell accepts up to 16 KiB of source. An expression uses the standard prelude. A module supplies `pub run(ctx)` and its own imports. Inside Ebo, source fields also accept a canonical program graph from `reflect(parseProgram(text))` or `reflect(syntax(resource))`. The JSON adapter accepts source text. The semantic graph exposed as `ctx::app::code` describes linked code and differs from the canonical syntax graph.

## Results and replay

- `ctx::app` contains the granted source, exports, revision, semantic graph, triple count and any linked dependency sources and digests. With no application grant it is null. The `app` alias calls public functions.
- The runtime supplies `ctx::step` (zero based), `ctx::input` and `ctx::scratch`. These fields and `ctx::app` override supplied fields. The alias `prev` exposes the preceding module's exports.
- Ordinary results finish with `control` set to `finish`. A returned record containing `control` stays intact. Only explicit emissions set the outer operation. `work::keep(scratch, value)` replaces scratch for the next cell. The other helpers are `show`, `finish`, `panel`, `ask`, `abstain`, `propose` and `patch`. They only return data. The host decides what to display, approve or persist.
- The last cell returns `value`, `type`, `control`, optional panel title, scratch type, syntax identity, root dispatch counts (`calls`), counts by file and function (`qualifiedCalls`), `fuel` and `replayFuel`. The CLI previews graphs in pages of up to 48 triples. A preview cannot restore the original graph.
- Calls start with empty scratch. To continue, submit the accepted prefix with its inputs, the same application and the same snapshot, then append the new cell. Keep failed cells out of the prefix. A new call does not inherit any permissions or state.

The child shares the [graph evaluator's restrictions](graph-program.md). Only supplied modules resolve. Runtime file reads, observations, provider access and nested execution are denied. Context and results use bounded data transfer. Treat every returned value, including proposals and patches, as untrusted. Check authorization, revision and domain constraints in the host before applying any effect. For untrusted deployments use a separate process with external resource and access controls.
