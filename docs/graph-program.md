# Executing a program graph in-process

For a sequence of cells with access to selected application code and session values, see [Scoped execution](scoped-execution.md).

The native logic namespace supports a bounded, pure program-graph execution path:

- `parseProgram(text)` parses a general Ebo module into inert `Syntax` without resolving imports or executing code. `syntax(resource)` exposes the entire linked resource's lossless syntax, as before.
- `reflect(syntax)` returns content-addressed RDF for ordered syntax children and tokens. This is the **concrete syntax tree (CST)**, not a resolved executable semantic RDF IR.
- `reviseProgram(graph, edits)` accepts a canonical full program graph and 1–64 ordered nonoverlapping edits `(start: Int, end: Int, text: String)` in UTF-8 byte offsets against that exact prior source. It reparses and returns a fresh canonical graph with a new content identity. The old graph is unchanged. A malformed or stale graph, invalid UTF-8 boundary or invalid revised syntax is refused. It is an inert proposal, not qualification or activation.
- `invokeGraph(graph, exportName, arguments, contract)` reconstructs the canonical module, links a real `Program` in memory and invokes an exported entry function in a fresh scoped evaluator in the **same** Ebo process. The contract is `(inputs: [String], output: String, fuel: Int)`. The evaluator checks both caller transfer contract and the callee's actual written type/validation requirements. It returns only transferable data, not a child closure or bound resource handle.

```ebo
...std::prelude.
...std::logic::prelude.

program = parseProgram("...std::prelude. pub twice(x:Int):Int=x*2.").
graphCode = reflect(program).
answer = invokeGraph(graphCode, "twice", [21],
    (inputs:["Int"], output:"Int", fuel:1000)).
```

`answer` is 42. See `integration/graph-program/demo.ebo` for a linked source resource, native graph construction, a user-defined function mapped over a collection, tensor operations, graph revision and comparison to the direct existing exported function.

## Safety and authority

This is a bounded language evaluation API, not arbitrary unsafe source eval or a hard OS sandbox. The decoder requires one default graph, named syntax nodes, contiguous byte-ordered text tokens, bounded source/node/triple counts and exact triple equality against a fresh complete program parse. All IDs, kinds, ordered child edges, indexes, offsets and token text must match. Simply changing a content-addressed token while retaining stale IDs is not a valid program revision. No untrusted graph metadata is accepted as code authority.

Linker resolver rejects **all external imports** (including statically requested but unused external dependencies); intrinsic standard namespaces remain available. Child runtime reader always denies. No inherited host source resolver, credentials, neural grants, model checkpoint, session state, JIT/VM or external effects; CPU evaluator with fusion disabled. Native operators require an explicit allowlist at the real dispatch point, including aliases and higher-order calls; general graph invocation from a child is not allowed. Runtime checks remain active even if a function calls another function with a dynamically chosen callable. A lazy unused local definition is not executed; when it is forced its calls remain under the same gate. Neither name spelling nor reflection implies an effect permission. New operators must be reviewed and admitted explicitly. Linker and interpreter are in the trusted computing base.

Current transfer contracts: Int, Rational, Bool, String, Bytes, IRI, Term, List, Tuple, Record, Graph, Tensor, Float. Containers traverse nested values and refuse closures, partials, native callables, namespaces, resources, snapshots with engine-local state, proof/optimizer handles and unsupported symbolic values. Only bare graph datasets cross, including named graph catalog; provenance caches and engine-local derivation handles do not cross. This is not a proof-carrying transfer or universal semantic closure. Type-name contract describes the boundary, not a replacement for the program's own narrower annotations.

Scoped work limits: source <=64 KiB, CST <=3000 elements, projected RDF <=16384 triples; 1–100000 evaluator fuel, shared by evaluation, actual dispatch, invocation and tail jumps; depth <=256; <=32 arguments; generator, range, take and list concat preallocation caps, bounded string/bytes and tensor cell cap <=65536 (restored on return). Boundary transfer has aggregate item, triple, byte and tensor-cell budgets, not merely a per-object cap. Numeric and RDF kernels retain their existing internal resource limits; not all pure native kernels charge primitive work per inner loop, nor are there hard per-child OS memory or wall-time guarantees. This is why it is incorrect to advertise unrestricted evaluation of arbitrary hostile programs. Callers can use the process-wide memory limit as before, plus an outer process sandbox when handling untrusted adversarial programs.

A new root call gets fresh fuel/state. Nested `invokeGraph` in child source is refused rather than multiplying budget; the caller may make several explicitly budgeted calls. Returned immutable data do not reference child lexical instances. Previous source graphs are immutable. Application-level qualification should separately bind capability scope, execution/confirmation evidence, revision pin and rollback policy.

## Linked semantic inspection

[Semantic reflection](semantic.md) exposes the linked program, lexical identities,
type information and dependency edges through `reflect(src, semantic: true)`.
The execution API above still accepts only canonical syntax graphs.

## Next IR steps

The graph accepted by `invokeGraph` represents exact syntax and supports source edits. A resolved semantic program IR ought to encode binding identities, typed declarations and function/operator contracts, import/effect permissions, graph/region dependencies and a proof or checked replay for graph transformation. Lowering that IR to `Program` must be verified against current syntax/linker semantics. Do not conflate the CST mechanism here with semantic compilation, arbitrary graph bytecode, or support for every Ebo runtime primitive.
