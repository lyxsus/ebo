# RDFx for VS Code

This local extension opens `.rdfx` files in RDFx language mode. It starts
`rdfx lsp` over stdio for file and untitled buffers. The Rust server supplies
syntax diagnostics, the legacy namespace warning, document symbols, formatting,
completion, definitions, references and rename. It resolves imports among open
buffers only. It cannot read the disk, fetch a module or run a program on behalf
of a document.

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

The [headless test](extension.test.js) checks the language registration and
sends a formatting request through the configured server command. It runs
without a GUI and accepts an absolute binary path in `RDFX_BIN`.
The extension follows the [VS Code language server guide](https://code.visualstudio.com/api/language-extensions/language-server-extension-guide).
