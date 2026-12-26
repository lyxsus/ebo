# Set up Ebo

You can [try a complete program](playground.html#review) without installing anything. Get the native tools when you want to read files on disk, integrate an editor or check an artifact outside the browser.

If you have a native archive, [verify it and run a starter project](#install-a-native-archive) without installing Rust.

## Build the command line tool

You’ll need Git, a C compiler and Rust with Cargo. On Linux, include the linker and system development headers. The locked default CLI dependencies require Rust 1.97.0 or newer. Native packaging uses 1.97.1. Check your version with `rustc -V`. The first build downloads missing dependencies from crates.io. These commands use a Unix shell. If you already have a checkout, start with the build command at its root.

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

On Linux or macOS, run `cargo build --release --locked -p ebo-cli` at the checkout root, then run `sh scripts/install.sh "$HOME/.local"`. Add the chosen prefix’s `bin` directory to your search path. The installer replaces the CLI, C header and matching native library under that prefix. Choose an empty prefix to keep an older installation.

The installer copies a trusted local build. If you set a custom target directory, pass the directory containing the CLI and library as the second argument, such as `sh scripts/install.sh "$HOME/.local" "$CARGO_TARGET_DIR/release"`. The example programs and tests stay in the checkout. From its root, run `"$HOME/.local/bin/ebo" test integration/general/cart.ebo` and look for `2/2 passed`.

On macOS, distribution builds link the library as `@rpath/libebo_ffi.dylib`. The installer corrects older absolute names and adds an ad hoc signature when needed. A C host installed in the same `bin` directory can link with `-Wl,-rpath,@loader_path/../lib`.

## Install a native archive

Start with a build you trust for your operating system and processor. The manual [Native distributions workflow](https://github.com/lyxsus/ebo/actions/workflows/installers.yml) makes test artifacts. A successful run does not publish a release. If you received a `-bundle.zip` from the workflow, unpack that outer ZIP into a new folder first.

Open a terminal in the folder containing **one archive and its matching `.sha256` file**. The checksum covers the inner archive. It detects changed bytes. Anyone who can replace both files can also change the checksum.

### Linux and macOS

Use a shell in that folder. Choose a GNU/Linux build for a glibc system. The commands check the filename against the host and verify the checksum before extracting anything. The CLI runs by its full path.

For a release candidate, first compare the archive with the expected digest and clean revision using the [independent verification steps](https://github.com/lyxsus/ebo/blob/main/docs/native-release.md). A development archive can contain changes beyond the recorded commit.

```sh
(
  set -e
  set -- ebo-*.tar.gz
  test "$#" -eq 1 && test -f "$1" || exit 1
  case "$(uname -s)-$(uname -m)" in
    Darwin-arm64) target=aarch64-apple-darwin ;;
    Darwin-x86_64) target=x86_64-apple-darwin ;;
    Linux-aarch64) target=aarch64-unknown-linux-gnu ;;
    Linux-x86_64) target=x86_64-unknown-linux-gnu ;;
    *) echo "Unsupported host" >&2; exit 1 ;;
  esac
  case "$1" in
    *-"$target".tar.gz) ;;
    *) echo "Expected an archive for $target" >&2; exit 1 ;;
  esac
  expected=$(cat "$1.sha256")
  if [ "$(uname -s)" = Darwin ]; then
    actual=$(shasum -a 256 "$1")
  else
    actual=$(sha256sum "$1")
  fi
  if [ "$actual" != "$expected" ]; then
    echo "Checksum mismatch" >&2
    exit 1
  fi
  mkdir unpacked
  tar -xzf "$1" -C unpacked
  cli="$PWD/unpacked/${1%.tar.gz}/bin/ebo"
  "$cli" --version
  "$cli" new demo
  "$cli" test demo/main.ebo
  "$cli" run --select answer demo/main.ebo
)
```

Expect two passing tests and an answer of **49**. Compare the CLI version with `version.json` in the extracted folder. The folder name includes the version and Rust target, such as `aarch64-apple-darwin` for Apple silicon. A `-dev.` label marks a development build.

Keep the versioned folder together. Move it to a permanent location and add its `bin` directory to your search path to use `ebo` anywhere. The [C interface](live.html#call-ebo-from-c) uses the header in `include` and library in `lib`.
