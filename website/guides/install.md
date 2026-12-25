# Set up Ebo

You can [try a complete program](playground.html#review) without installing anything. Get the native tools when you want to read files on disk, integrate an editor or check an artifact outside the browser.

## Build the command line tool

You’ll need Git and a stable Rust toolchain with Cargo. These commands use a Unix shell. If you already have a checkout, start with the build command at its root.

```sh
git clone https://github.com/lyxsus/ebo.git
cd ebo
cargo build --locked
target/debug/ebo --version
target/debug/ebo run examples/review.ebo
```

Look for **7 rows** and **9 witnesses**. Near the end are the two explanations for Bo and b1. If the executable is missing, check the last lines of the build output and make sure your terminal is in the directory containing `Cargo.toml`.

The guides use `target/debug/ebo` so that the examples and executable come from the same checkout. An existing installation on your search path may be older.

## Check your own file

Save this program as `ticket.ebo` next to `Cargo.toml`. Choose **Copy** for the complete source or **Run** to check it here.

```ebo
ticket(n) = 7 * n + 2.
ticket(3).
```

```sh
target/debug/ebo check ticket.ebo
target/debug/ebo run ticket.ebo
```

The first command checks the source. The second evaluates it and prints 23. Change the number of tickets to four. The fixed fee is paid once, so the result becomes 30.

## Connect an editor

Configure your editor’s language server for `.ebo` files with the absolute path to the built binary, a single argument `lsp` and standard input and output as the transport. Leave the process under the editor’s control.

For VS Code, the repository contains a [development extension](https://github.com/lyxsus/ebo/tree/main/editors/vscode). With Node, npm and the `code` command available, run from the repository root.

```sh
npm ci --prefix editors/vscode --ignore-scripts
npm test --prefix editors/vscode
PATH="$PWD/target/debug:$PATH" code --extensionDevelopmentPath="$PWD/editors/vscode" "$PWD/examples/data.ebo"
```

If the extension cannot find the binary, set `ebo.serverPath` in User Settings to its absolute path and reload the window.

## Check that the editor understands your project

1. Open `examples/queries/library.ebo` and `examples/queries/shortlist.ebo` together. Request completion after `lib::` in the second document. Look for `works`.
2. Go to the definition of `works`. You should arrive in the library. Semantic requests resolve open buffers, so open the relevant clients before renaming an export.
3. Remove a period in a scratch document. A diagnostic should appear. Restore the period and format the file. Incomplete syntax can prevent formatting.

The Ebo formatter uses four spaces and a blank line between top-level shapes, functions and graphs. The extension defaults to four-space indentation and provides the Ebo file icon in compatible file icon themes.
4. For evidence in a trusted workspace, read [the graph access settings](https://github.com/lyxsus/ebo/blob/main/editors/vscode/README.md#inspect-graph-evidence). Static type hints can work before the server has access to graph data.

## Work in the browser

In the [playground](playground.html), use **Types** to toggle inferred labels, **Suggest** for completion and **Format** for formatting. These controls appear in inline examples when you choose **Edit**. The type labels are editor decorations. Copying the source leaves them out.

The browser provides an in-memory set of project files. An edit in one playground session does not change the repository. Use [the command reference](cli.html) for native files, journals and replay.

## Install native tools from a release build

Run `cargo build --release --locked -p ebo-cli` at the checkout root. On macOS or Linux run `sh scripts/install.sh "$HOME/.local"`. On Windows with MSVC run `./scripts/install.ps1 "$HOME/.ebo"` in PowerShell. Add the chosen prefix’s `bin` directory to your search path. Both scripts replace the CLI, C header and matching native library under that prefix. Choose an empty prefix to keep an older installation.

Verify with `ebo test integration/general/cart.ebo`. The manual Native distributions workflow builds each platform separately and checks the installed command before uploading artifacts. Restore executable permissions on Unix after unpacking a ZIP.
