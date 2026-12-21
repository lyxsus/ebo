# Ebo documentation and WebAssembly playground

[Open the deployed site](https://lyxsus.github.io/ebo/), [try the labs](https://lyxsus.github.io/ebo/labs.html) or [run a project](https://lyxsus.github.io/ebo/playground.html).

Use stable Rust and Node 24. From the website directory run

```sh
rustup target add wasm32-wasip1
npm ci
npm run release
SWEEP=1 node browser.mjs
python3 -m http.server 8080 --directory dist
```

The release build compiles the local language crates in an isolated Cargo workspace. It reuses the CLI result renderer, bundles CodeMirror and the WASI shim, copies licensed fonts and renders the guides. Build inputs include docs, the repository README, roadmap, example index, labs, Ebo and Turtle samples and CPU fixtures. The public site needs only static files.

## Verification

- Run `npm run preflight` from `website` before pushing a language or example change. This works with Node alone. It checks the Rust signature tables against `api.txt` and checks that every example has a walkthrough and an edit in `tours.txt`. The release runs it before compiling either WASM module.
- For a new builtin, include the positional arguments, result, purpose and a working example key. For a new example, use the path as its walkthrough key. Follow it with a question, how the program works, the expected result, a change to try and a line of the form `> original ~~ replacement ~~ expected output`. An optional fourth field selects a project file. Run the release to execute the original and the change.

- After the first release build, run `npm test` to regenerate the pages, check local links and execute every rendered Ebo example and catalog entry against the WASM file. Rebuild WASM when Rust changes.
- `node browser.mjs` launches Chrome and a temporary loopback server. It tests desktop and mobile widths, the diagram, search, edits, evidence changes, compilation, diagnostics, data export, modules and neural training. Set `SWEEP=1` to run every inline program. Pass a URL with trailing slash to test a deployment.
- Build the native CLI first with `cargo build --locked` from the repository root, then run `node parity.mjs` from here. Use EBO_BIN to override the binary path. The comparison supplies the same source identity to each evaluator. It compares the review program's keys across two output formats, diagnostic codes on rejected files, TriG for datasets and JSON otherwise. It checks the same number of timing samples instead of wall-clock equality. It renames blank nodes consistently and aligns unordered assertion lists in two fixtures. These are checks on the examples, not a general equivalence proof.

## Browser capabilities

The worker gets an in-memory project with no filesystem mounts. Relative imports and loads use the same project paths as the examples. The overview's people module URL resolves to a bundled local copy. No arbitrary URLs are fetched. Project file edits last until an example is reset or changed. Only the chosen local CPU model receives its example's scoring inputs. The training demo supplies the local backward7 route. No model call leaves the tab.

The default program mode uses the Rust engine. Other modes expose checked execution, static type analysis, parser trees, dataset export, reviewer evidence, verified scalar compilation, attention merging and skill replay. The review inspector displays the first 100 keys. A 15-second timeout stops workers. CLI host services such as shell commands, live networking, persistent stores, external processes and Metal are outside this browser host.

Skill replay compiles a fixed teaching fixture from `crates/ebo-cli/tests/fixtures/e183` into the host. It packs the source, verifies an independent pin, checks the plan and compares the complete trace with the reference. JSON settings supply the starting state, payload, events and cost assumptions. The browser accepts no external archive. Check updated pins and traces with the independent native verifier before changing the test constants.

The examples include intentional syntax errors, one unavailable URL and an illustrative physical-process program whose operations the evaluator does not implement. The alias-cycle examples select Fellow. The expressions sampler selects roots. Clear the Binding field to run the entire module.

## Editor support

The release build also compiles the native Ebo language server and a browser adapter into a WASI reactor. The adapter reuses the native document session, completion, hover, diagnostics and formatting handlers. It adds inferred hints from the same static analysis and uses lexical definitions to find documentation at reference sites. The editor supplements these with builtin signatures and help. Static checks do not run the program. Unresolved types receive no inferred label.

Each page loads the server lazily in a worker. The active document and its import closure come from in-memory project files. Document revisions reject stale replies. The server uses UTF-16 offsets for CodeMirror. Formatting is an ordinary undoable edit. Use Ctrl+Space for completion, Shift+Alt+F for formatting and F8 to visit diagnostics. The Types button controls inferred hints.

Run `node lsp-test.mjs` to check the compiled language server or `SWEEP=1 node browser.mjs` to include the editor on every inline example.

## Publishing

[The Pages workflow](../.github/workflows/pages.yml) builds both WASM modules, runs the site and language server tests, and deploys only `website/dist` to [Ebo on GitHub Pages](https://lyxsus.github.io/ebo/). It runs on pushes to main affecting the site or its inputs, or on manual dispatch. The ignored .publish directory belongs to the previous deployment.
