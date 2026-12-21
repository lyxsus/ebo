# RDFx for VS Code

This local extension opens `.rdfx` files in RDFx language mode. It starts
`rdfx lsp` over stdio for file and untitled buffers. The Rust server supplies
syntax diagnostics, the legacy namespace warning, document symbols, formatting,
completion, definitions, references, rename and static type checks. It
resolves imports among open buffers only. Graph access is off by default.

## Run from the checkout

Use stable Rust, Node.js with npm, and VS Code 1.82 or later. From the
repository root, install the locked client dependencies and build the CLI.

```sh
cargo build --locked
npm ci --prefix editors/vscode --ignore-scripts
npm test --prefix editors/vscode
PATH="$PWD/target/debug:$PATH" code --extensionDevelopmentPath="$PWD/editors/vscode" "$PWD/examples/data.rdfx"
```

The last command opens an extension development host. If the host already has
a different PATH, set `rdfx.serverPath` in **User Settings** to the absolute
path of the built `rdfx` executable. Reload the window after changing the setting.
The setting is machine-scoped. The extension has no bundled compiler.

Open [review.rdfx](../../examples/review.rdfx) and use **Go to Symbol in Editor**.
In a scratch RDFx buffer try `bo:Researcher.# note` and run **Format Document**.
Expect `bo: Researcher. # note` and a final newline. Remove the period to see a
syntax diagnostic. Formatting skips incomplete documents.

Open [library.rdfx](../../examples/queries/library.rdfx) and
[shortlist.rdfx](../../examples/queries/shortlist.rdfx) together. Use **Go to
Definition** on `works` in `lib::works`, then **Find All References**. Try
completion after `lib::`. Rename edits statically resolved lexical names in
the connected open files. It declines changes that risk capture, ambiguity,
dynamic lookup, RDF term identity or implicit joins. Closed files are outside
the edit, so open all relevant clients before renaming an export.

## Inspect graph evidence

Open [contracts.rdfx](../../examples/reasoning/contracts.rdfx). Hover a
definition to see the signature and value kind. Graph-dependent promises
are marked deferred. To inspect graph evidence in a trusted workspace,
set `"rdfx.graphAccess": "openDocuments"` in **User Settings** and reload
the window. This setting is machine-scoped. Other LSP clients can send
`{"graphAccess":"openDocuments"}` in initialization options.

Open [targets.rdfx](../../examples/reasoning/targets.rdfx). Hover the second
`validate` to inspect the range rule and missing email. An evidence action
jumps to the assertion or shape. The client checks the document version
before following the action. Turtle sources link to the open document with
parser event numbers. For [hints.rdfx](../../examples/queries/hints.rdfx)
open [review.ttl](../../examples/review.ttl) alongside the program.
Only open local `.rdfx` and `.ttl` buffers supply graph data. Closing or
editing a dependency recomputes diagnostics. There is no disk or network
fallback. See [contracts and diagnostic codes](../../docs/reasoning.md).

For the [live policy](../../docs/live.md), open
[live.rdfx](../../examples/ui/live.rdfx), [shortlist.rdfx](../../examples/queries/shortlist.rdfx),
[library.rdfx](../../examples/queries/library.rdfx) and [review.ttl](../../examples/review.ttl)
together. Hover `w1` to see updated and reused groups. Inspect
`whyNot(w2, r: bo)` to find the remaining paper. The server never loads
a scoring model. Use the CLI for the ranked view.

## Inspect reductions and proofs

The same opt-in setting enables computation hovers. Open
[reduction.rdfx](../../examples/math/reduction.rdfx) and hover `partial`
for the free slot or `reduce` for the multiplication and reuse count.
Change `x: 3` to `x: 4` to see `18 + ?y` change to `32 + ?y`. Hover `unsafe`
for the zero counterexample. [Closure](../../examples/queries/closure.rdfx)
shows inferred edge evidence for successive rounds. See the
[solver guide](../../docs/solving.md) for the result statuses.

To inspect a plan, open [execute.rdfx](../../examples/compiler/execute.rdfx)
with its imported modules and Turtle graph. With open-document evaluation
enabled, hover `pair` or `decide` to see the number of worlds and reads.
The [retained index](../../examples/compiler/retain.rdfx) exposes its state
count. The [placement](../../examples/compiler/distributed.rdfx) shows the
worker masks and a local preview. The server never starts workers.

In [device.rdfx](../../examples/neural/device.rdfx), hover `scoreGraph`
and `trainGraph` to compare host requirements. Both hints work with graph
access off. The editor has no scorer or backward grant. The
[device guide](../../docs/accelerator.md) shows how to run the program
and inspect a recorded batch in the browser.

The [headless test](extension.test.js) checks the language registration and
sends a formatting request through the configured server command. It runs
without a GUI and accepts an absolute binary path in `RDFX_BIN`.
The extension follows the [VS Code language server guide](https://code.visualstudio.com/api/language-extensions/language-server-extension-guide).
