# ebo-browser

Render trusted, pinned HTML, inspect the DOM and collect PNGs with a single
Ebo program. The [demo](../../integration/browser/demo.ebo) imports this
package through its [manifest](../../integration/browser/package.ebo). A
consumer can vendor this directory and declare a local `browser` dependency
on it. The package needs a native Ebo CLI with the Browser provider on Unix.

## Run the demo

Supply trusted absolute executable paths. The provider checks Blood's
[0.1.13 release](https://github.com/context-dot-dev/blood-browser/releases/tag/v0.1.13)
by DevTools revision because its product string resembles Chrome. Chromium
is the reference engine. The example was tested with Chrome for Testing
headless shell 159.0.8154.112. No Playwright installation, server or running
user browser is required.

```sh
cargo build --locked --bin ebo
export PATH="$PWD/target/debug:$PATH"
export EBO_BLOOD=/absolute/path/to/blood-browser
export EBO_CHROMIUM=/absolute/path/to/chrome-headless-shell
ebo package fetch --locked --offline integration/browser/demo.ebo
work=$(mktemp -d)
for engine in blood chromium; do
    input="{\"engine\":\"$engine\",\"width\":400,\"height\":320,\"pages\":1}"
    ebo app io integration/browser/demo.ebo "$input" \
        --grant Browser demo "integration/browser/$engine.json" \
        --record "$work/$engine.log" > "$work/$engine.json"
    ebo app io integration/browser/demo.ebo "$input" \
        --replay "$work/$engine.log" | cmp - "$work/$engine.json"
done
```

The [fixture](../../integration/browser/card.html) starts with the title
**Draft**. Each run fills in **Ebo**, clicks Save and reads back the title
and the card's `data-state` attribute. Expect two items, `saved`, a 400 × 320
viewport and a 280 × 160 card. The verification script below also saves PNGs.

## Request a session

```ebo
{ browse, session, viewport, navigate, text, screenshotOf, blood } = packages::browser.

pub request(input) = {
    page = navigate("https://demo.invalid/card", [text("#title"), screenshotOf("#card")]).
    browse("demo", session(blood, viewport(400, 320), 5000, [page]), "read")
}.

pub resume(stage, reply) = reply::value.
```

A session is data. Constructing it grants no authority. `browse` returns an
`app io` request and preserves the caller's state for `resume`. One bounded
session launches one process over a private pipe. Each `navigate` gets a new
browser context. Its ordered actions share a document. Contexts close before
the next page starts. The host retires the process and temporary profile on
return or failure.

The result has `ok`, `engine`, `version`, `capabilities`, `pages`, `error`
and `at`. Each completed page carries its URL, document SHA-256 and one
entry in `values` per action. For the example, read `pages[0]::values[0]`
for the title and call `png(pages[0]::values[1])` for digest-checked Ebo
`Bytes`. Check `ok` before accessing results. A failure can still contain
previously completed pages. When known, `at` is the zero-based
`[page, action]` pair.

| Action | Result |
| --- | --- |
| `query(css)` | All matches as records with tag and text content, up to 1,000 |
| `text(css)`, `html(css)` | Text content or outer HTML |
| `attribute(css, name)` | Attribute string or JSON null |
| `waitFor(css, ms)` | True once at least one match exists, or Timeout |
| `fill(css, value)` | Set a writable text or search field or textarea, dispatch input and change, verify its value |
| `click(css)` | Invoke the element's DOM click method |
| `screenshot()`, `screenshotOf(css)` | Viewport or visible element PNG with width, height, base64 and SHA-256 |

Single-element operations refuse missing or ambiguous matches. Element
captures must fit inside the viewport. Check the postcondition after a DOM
click. The package makes no promise of physical input events, visibility
checks, navigation after a click or support for every CSS selector.
`supports(result, action)` checks the adapter's operation list. A particular
element or page can still return `Unsupported`.

Use `blood` explicitly for compatible work. `fallback(plan, result)` returns
a `Some` Chromium session only after Blood reports `Unavailable` or
`Unsupported` on a read-only plan. It returns `None` for clicks, fills,
unrecognized actions, timeouts and any other failures. Nothing retries
automatically. Submit a fallback with a separately granted Chromium key
only when repeating the document read is safe.

## Grant and limits

The host chooses a trusted JSON policy such as
[blood.json](../../integration/browser/blood.json). It fixes the engine and
the permitted documents. Each document has one canonical credential-free
HTTP(S) URL without a fragment, a lowercase SHA-256, and one source.

- `"file": "card.html"` resolves relative to the policy. The browser sees
  the granted URL and verified bytes. It never receives a file path.
- `"get": true` enables one host GET per distinct URL in this session.
  HTTPS is required except on numeric loopback. The same transport used by
  Ebo's IO provider accepts only a complete, digest-matching UTF-8 response
  with status 200 at the exact URL. No redirect, cookies or credentials.

Use only reviewed, self-contained HTML on an isolated test host. Blood is
[experimental](https://bloodbrowser.context.dev/docs/security). The host
clears the environment, keeps the browser offline, intercepts the document,
denies subsequent requests and sets a content security policy allowing
inline scripts and styles. No browser traffic is needed for the local
fixture. These controls do not provide an OS sandbox for hostile code.
External assets, downloads, arbitrary script evaluation, profile reuse,
authentication and cross-origin sessions are outside this interface.

The policy is limited to 64 KiB. A session allows 1–16 pages on one origin,
128 actions in total, 1 MiB per document, an 8 MiB frame and result budget,
and 1–2048 pixels per viewport axis. The session budget is 1–30,000 ms,
including launch and reads. Selector waits are 1–10,000 ms within it.
Selectors use at most 1,024 UTF-8 bytes and fill values at most 16 KiB.

A missing grant, policy mismatch or invalid session stops the CLI.
Operational errors such as `NoMatch`, `Timeout`, `DigestMismatch`,
`VersionMismatch` and `NavigationDenied` return a failed observation.
Recordings contain the plan, including fill values, and the full responses.
Keep them private. Replay checks program, request, digest, engine and page
alignment offline. A recording needs independent authentication for
provenance. Process IDs, profile paths and elapsed time stay out of receipts.

## Verify from the repository root

```sh
ebo test packages/browser/lib.tests.ebo
cargo test --locked --test browser
python3 integration/browser/controls.py
python3 integration/browser/verify.py --out "$work/images"
```

The first two commands need no browsers. The third uses an ephemeral IPv4
loopback server and checks failure cases, credential and subresource policy.
The last requires Pillow and runs both engines at two sizes, three times,
with one and four pages per invocation. It decodes every PNG, checks sample
colors and element crops, compares repeats, requires matching replay output
and measures cross-engine pixel agreement within 12 per RGB channel.
Timings include the CLI and recording. The single-page median measures a
cold browser start. The four-page median covers one cold page and three
pages in the warm process. Dividing that median by four gives the amortized
time per page, including startup, fresh contexts and serialization.
