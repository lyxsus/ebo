# Ebo documentation and WebAssembly playground

[Open the deployed site](https://lyxsus.github.io/ebo/), [try the labs](https://lyxsus.github.io/ebo/labs.html) or [run a project](https://lyxsus.github.io/ebo/playground.html).

Use stable Rust and Node 24. From the website directory run

```sh
rustup target add wasm32-wasip1
npm ci
npm run release
node node_modules/playwright-core/cli.js install webkit
npm run test:browser
python3 -m http.server 8080 --directory dist
```

The release build compiles the local language crates in an isolated Cargo workspace. It reuses the CLI result renderer, bundles CodeMirror and the WASI shim, copies licensed fonts and renders the guides. Build inputs include docs, example index, labs, Ebo and Turtle samples and CPU fixtures. The public site needs only static files.

The browser tests require installed Google Chrome and Playwright WebKit. Run
`npm run test:browser` after the release build. It starts its own loopback
servers, runs the complete inline lesson sweep in Chrome, then checks the
catalog and failed downloads in both browsers. Run `npm run test:browser:live`
separately to send the Berlin and Paris queries to public DBpedia from both
browsers. Neither command deploys the site.

## Browsing Playground examples

The Playground groups programs by the walkthrough category in `tours.txt`. Search matches words across the title, category and source path. Choose a result to open its original project and settings. Choosing the current example again keeps your edits. Use Reset to discard them. Guide links, diagrams and built-in recipes keep their own URL fragments.

After building the site, run `node browser-catalog.mjs chromium` and `node browser-catalog.mjs webkit` with Chrome and Playwright WebKit installed. Set `WEBKIT_EXECUTABLE_PATH` if the WebKit executable is outside Playwright’s default location.

## Live DBpedia example

`playground.html#dbpedia/live.ebo` starts an ordinary Ebo session. Its only network action requires a separate **Query DBpedia** click. The browser checks the compiler’s edge description against the allowed subjects, predicate, output and limit and sends a single credential-free GET to `https://dbpedia.org/sparql`. There is no server proxy. The response must be JSON, no larger than 32 KiB and arrive within 30 seconds. Editing, resetting or leaving the example cancels the pending browser fetch. Replay works from the recorded reply.

The release suite uses synthetic replies offline. To contact DBpedia explicitly and compare the live results with the network response, run `node browser-dbpedia.mjs chromium` or `node browser-dbpedia.mjs webkit`. These checks expect Berlin and Paris to return Germany and France. They also simulate a blocked third request. Remote data, browser policy and endpoint availability can change independently of the local tests.

## Editing the book

The shelf order, navigation labels and suggested next chapters live in `book.mjs`. Give a new chapter a stable key, a `guides/<key>.md` manuscript and a short opening problem. Use `labs.md` for the practice collection. Technical sections from the corresponding repository note remain available below the introduction, including their heading links. Keep browser examples independent of local credentials, paths, devices and external services.

Use an `ebo` fence for a complete program. A fence can specify the mode, CPU host and selected binding, in order. For example, `ebo dataset` runs the dataset reader, `ebo scalar` verifies scalar code, and `ebo program score` uses the scorer. New guide programs start at the example root. Each snippet gets a playground route and an entry in `lesson-cards.txt` with its page key, one-based index, question, reading advice, expected observation and suggested edit. Keep the published order stable for existing links. A normal click transfers an edited draft through tab-local session storage and requires an explicit Run.

For a complete downloadable program, put the source under `examples/programs/`, add its index entry in `examples/README.md`, and reference its path relative to `examples/` inside an `ebo-file` fence in `guides/programs.md`. The guide, lesson, downloadable file and playground share this source and its `tours.txt` walkthrough. Use `result` for the answer. Interactive programs need the session mode in `catalog.mjs` and sample replies in the session and parity tests. The café preview uses nine evaluations of the same file in `visual-build.mjs`.

Place a diagram with `<!--visual:name-->`. The source and state checks live in `visual-programs.mjs`, the rendering in `diagrams.mjs`, and the reading advice on either side of the marker in `guides/visuals.md`. Every diagram state is evaluated before publication. The playground opens the selected state.

New Markdown reports in `docs/` get a page under Project even before they have a guide. Start the report with a level-one title. The build keeps its relative links and checks its Ebo lessons. To pair a report with a teaching chapter, add `website/guides/` followed by the same filename and place the page in `book.mjs`. The report remains available as technical notes at the original URL.

## Verification

- Build the standard library from the playground’s `standard` query. It reads `ebo_modules::standard`, including nested preludes and aliases. Update descriptions in `standard.mjs` when adding a namespace. The tests project every scope and compile the import declarations offered by the function reference.
- Keep runnable examples on the current `src::`, `pub` and `...` forms. A `programs/` or `shop/` source included with an `ebo-file` block is also a download. The tests compare each download to the corresponding source and run the checkout against a changed dependency.
- Run `npm run preflight` from `website` before pushing a language or example change. This works with Node alone. It checks the Rust signature tables against the documentation in `crates/ebo-modules/library` and checks that every example has a walkthrough and an edit in `tours.txt`. The release runs it before compiling either WASM module.
- For a new builtin, include the positional arguments, result, purpose and a working example key. For a new example, use the path as its walkthrough key. Follow it with a question, how the program works, the expected result, a change to try and a line of the form `> original ~~ replacement ~~ expected output`. An optional fourth field selects a project file. Run the release to execute the original and the change.

- After the first release build, run `npm test` to regenerate the pages, check local links and execute every rendered Ebo example and catalog entry against the WASM file. Rebuild WASM when Rust changes. `assets.mjs` supplies a common version for scripts, styles, workers and both WASM modules. The browser test checks that the editor and evaluator request the same release.
- `node browser.mjs` launches Chrome and a temporary loopback server. It tests desktop and mobile widths, the diagram, search, edits, evidence changes, compilation, diagnostics, data export, modules and neural training. Use `--sweep` or set `SWEEP=1` to check every published lesson ID once, including blog posts. Pass a URL with trailing slash to test a deployment.
- Build the native CLI first with `cargo build --locked` from the repository root, then run `node parity.mjs` from here. Use EBO_BIN to override the binary path. The comparison supplies the same source identity to each evaluator. It compares the review program's keys across two output formats, diagnostic codes on rejected files, TriG for datasets and JSON otherwise. It checks the same number of timing samples instead of wall-clock equality. It renames blank nodes consistently and aligns unordered assertion lists in two fixtures. These are checks on the examples, not a general equivalence proof.

## Browser capabilities

The worker gets an in-memory project with no filesystem mounts. Relative imports and loads use the same project paths as the examples. The overview's people module URL resolves to a bundled local copy. No arbitrary URLs are fetched. The evaluator and language server share the package stem resolver, including package-relative project names, source-relative names and manifest editions. Project file edits last until an example is reset or changed. Library files that would only declare functions have a short, visible `Playground caller` appended from `callers.mjs`. The native parity test loads the original library files separately. Only the chosen local CPU model receives its example's scoring inputs. The training demo supplies the local backward7 route. No model call leaves the tab.

The default program mode uses the Rust engine. Other modes expose checked execution, static type analysis, parser trees, dataset export, reviewer evidence, verified scalar compilation, attention merging and skill replay. The review inspector displays the first 100 keys. The evaluator and language server have up to two minutes each to download and initialize WebAssembly. Once a worker signals readiness, execution has 15 seconds and each language request has 12 seconds. A load failure leaves the source editable. Choose Run to retry evaluation, or edit the document to retry diagnostics. CLI host services such as shell commands, general networking, persistent stores, external processes and Metal are outside this browser host.

The browser runs the repository’s GPT-2 and Qwen3 source with the untrained four-ID fixtures in `decoder-inputs.mjs`. Cached examples prefill every token except the last and return the last position. Int8 examples convert projection rows on each request. The affine Q4 example uses a separate 64-wide checkpoint with packed UInt32 words, scales and offsets and exercises the actual groupwise decoder. Its weights are illustrative. The adapter-feedback caller uses a two-class scoring head. In-browser sessions use checked checkpoint replay. Native resident execution and local SafeTensors archives require the CLI. `parity-decoder.mjs` independently writes the inputs as SafeTensors, invokes the native checkpoint host, compares the relevant score rows with absolute tolerance 0.00001 and checks the greedy ID. This tests the teaching fixtures only.

Skill replay compiles a fixed teaching fixture from `crates/ebo-cli/tests/fixtures/e183` into the host. It packs the source, verifies an independent pin, checks the plan and compares the complete trace with the reference. JSON settings supply the starting state, payload, events and cost assumptions. The browser accepts no external archive. Check updated pins and traces with the independent native verifier before changing the test constants.

The examples include intentional syntax errors, one unavailable URL and an illustrative physical-process program whose operations the evaluator does not implement. The alias-cycle examples select Fellow. The expressions sampler selects roots. Clear the Binding field to run the entire module.

## Editor support

The release build also compiles the native Ebo language server and a browser adapter into a WASI reactor. The adapter reuses the native document session, completion, hover, diagnostics and formatting handlers. It adds inferred hints from the same static analysis and uses lexical definitions to find documentation at reference sites. The editor supplements these with builtin signatures and help. Static checks do not run the program. Unresolved types receive no inferred label.

Each page loads the server lazily in a worker. The active document and its import closure come from in-memory project files. Document revisions reject stale replies. The server uses UTF-16 offsets for CodeMirror. Formatting is an ordinary undoable edit. Use Ctrl+Space for completion, Shift+Alt+F for formatting and F8 to visit diagnostics. The Types button controls inferred hints.

To isolate startup checks, run `node browser-cold.mjs chromium` and `node browser-cold.mjs webkit`. These tests delay both WebAssembly responses for 16 seconds and run the offline DBpedia lesson twice. They return HTTP 503 for the evaluator, the language server and both together. Each case checks that the user can edit during the outage, retry without reloading and see the new warehouse name in the result alongside working diagnostics. A final reload checks the original lesson.

Run `node lsp-test.mjs` to check the compiled language server or `SWEEP=1 node browser.mjs` to include the editor on every inline example.

## Analytics

Set `goatcounter` in `build.mjs` to the site's [GoatCounter](https://www.goatcounter.com/) code to count page views on every page. GoatCounter sets no cookies and skips visits from localhost. The URL fragment, which names the Playground program, is not sent.

## Publishing

[The Pages workflow](../.github/workflows/pages.yml) builds both WASM modules, runs the site and language server tests, and deploys only `website/dist` to [Ebo on GitHub Pages](https://lyxsus.github.io/ebo/). It runs automatically only when a push to `main` changes `website/**`. Other changes, including runtime updates, ship with the next website push. To publish sooner, select **Run workflow** in [Ebo documentation](https://github.com/lyxsus/ebo/actions/workflows/pages.yml). The ignored .publish directory belongs to the previous deployment.
