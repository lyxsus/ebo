# Scoped execution

Use `std::logic::invokeScoped` to run a sequence of Ebo expressions or programs on selected values from a running application. A model can write the program. An Ebo host decides which values and source modules it can see. The runtime has no dependency on a model, a UI or a network service.

## From Ebo

Run `ebo run --offline examples/logic/scoped.ebo --select main`. The first cell saves the order total of 21. The second returns 22. Both run in the calling process.

For a real session, [session.ebo](../integration/scoped/session.ebo) accepts a JSON string on the outer application's `request` channel. The host reflects a linked module and passes a snapshot of the current order.

```ebo
...std::prelude.
{ invokeScoped, reflect } = std::logic.
{ syntax } = std::rdf.

pricing = src::"./pricing.ebo".
answer = invokeScoped((
    app: reflect(syntax(pricing)),
    context: (session: (current: (quantity: 3, price: 7))),
    cells: [(source: "app::total(ctx::session::current) * 2")],
    fuel: 2000
)).
result = answer::value.
```

With [pricing.ebo](../integration/scoped/pricing.ebo) this evaluates to 42. The outer host can pass graphs, terms, tensors and exact numbers directly. A returned graph is still a graph and can be queried in Ebo. Use [invokeGraph](graph-program.md) for a single named export with an explicit input and output contract.

## From a host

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
- Ordinary results finish with `control` set to `finish`. A top-level record containing `control` is reserved for the work protocol. Use `work::finish(record)` to return such a record as data. `work::keep(scratch, value)` replaces scratch for the next cell. The other helpers are `show`, `finish`, `panel`, `ask`, `abstain`, `propose` and `patch`. They only return data. The host decides what to display, approve or persist.
- The last cell returns `value`, `type`, `control`, optional panel title, scratch type, syntax identity, application dispatch counts, `fuel` and `replayFuel`. The CLI previews graphs in pages of up to 48 triples. A preview cannot restore the original graph.
- Calls start with empty scratch. To continue, submit the accepted prefix with its inputs, the same application and the same snapshot, then append the new cell. Keep failed cells out of the prefix. A new call does not inherit any permissions or state.

The child shares the [graph evaluator's restrictions](graph-program.md). Only supplied modules resolve. Runtime file reads, observations, provider access and nested execution are denied. Context and results use bounded data transfer. Treat every returned value, including proposals and patches, as untrusted. Check authorization, revision and domain constraints in the host before applying any effect. For untrusted deployments use a separate process with external resource and access controls.
