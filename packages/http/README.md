# Ebo HTTP

A small native Ebo package for composing HTTP request descriptions and
explicitly sending them through the existing `std::http` transport.

## Use

Install the package as a pinned local dependency from your application
directory (adjust the relative path to the Ebo checkout).

```sh
ebo add http --source ../ebo/packages/http --version '^0.1'
ebo package fetch --offline main.ebo
```

```ebo
...std::prelude.
http = packages::http.

request = http::get("https://example.org/api/items").
prepared = http::withQuery(request, [["category", "tea"], ["limit", "10"]]).
response = http::send(prepared).

result = require(http::ok(response), http::json(response),
    message: "unexpected HTTP status").
```

```sh
ebo run --locked --allow-net --select result main.ebo
```

The package lock authorizes source resolution, **not network access**.
The URL is data. The legacy `--allow-net` flag authorizes the host's
whole HTTP transport for that process. It is not a scoped URL grant,
and opening or composing a request grants nothing.

For a JSON POST:

```ebo
base = http::post("https://example.org/api/items").
accepted = http::withHeader(base, "accept", "application/json").
request = http::withJson(accepted, (name: "tea", quantity: 3)).
response = http::send(request).
```

Requests are immutable records. `withHeader`, `withQuery` and body
builders return a new request, leaving the original available for
another hypothesis, replay or request variation.

## Contract

```ebo
Header = (name: String, value: String).
Request = (method: String, url: String, headers: List, body: Bytes).
Response = (status: Int, headers: List, body: Bytes).
```

Lists of headers contain `Header` records. Query parameters are ordered
`[name, value]` pairs of strings. Builders validate the request pieces;
`send` checks the complete URL, method and headers again so a manually
constructed record cannot bypass those structural checks.

| Function | Meaning |
|---|---|
| `request(method, url)`, `get(url)`, `post(url)` | Pure request constructors |
| `withHeader(r, name, value)`, `withHeaders(r, headers)` | Case-insensitive replacement; names normalized; duplicates within one supplied batch refused |
| `withQuery(r, pairs)` | UTF-8 percent encoding; ordered, repeated and empty query values preserved |
| `encodeComponent(value)` | RFC 3986 unreserved characters unchanged; other UTF-8 bytes percent encoded |
| `withBody(r, bytes)` | Retain bytes; no textual conversion |
| `withText(r, text)`, `withJson(r, value)` | Encode once and set the media type |
| `send(r)` | Explicit external HTTP effect |
| `ok(response)` | True for status 200–299 |
| `headerValues(response, name)` | All observed values for a case-insensitive header name |
| `text(response)`, `json(response)` | Explicit UTF-8/JSON decoding, without changing status or body |

The structural URL validator supports ASCII HTTP(S) DNS/IP literals,
ports 1–65535, and escaped path/query text. It refuses raw whitespace,
user information, fragments and malformed percent escapes. It is not
a full URL/IPv6 parser, DNS allowlist or SSRF boundary; the native
transport still parses the target. It accepts no implicit URL authority.
Unicode query values are encoded as UTF-8, not treated as raw URLs.
Header names are ASCII tokens; values reject CR/LF and other disallowed
wire bytes. Framing, host and hop-by-hop request headers belong to the
transport and are not user-overridable through this package.

HTTP errors (including 401, 404 and 500) are real responses. Check
`ok` where the application requires success. `json` does not silently
assert a media type, success or schema; it decodes the received body,
which may be an error payload. A malformed encoding or transport failure
is an evaluator fault, not a made-up status-zero response.

A request or response contains native `Bytes`, not a portable JSON
object. If an application needs to pass it through a host channel,
serialize the body explicitly as base64 (or decode UTF-8 where the
protocol guarantees it). Do not embed raw credentials in source,
request logs, observations or RDF. This package has no auth-reference
resolution. A host-owned authenticated adapter should inject secrets
outside the Ebo record under its own scoped authorization.

## Transport boundary

The current native host buffers whole responses, with a 30-second
transport timeout and a 64 MiB decoded body cap. The legacy redirect
policy remains whatever the existing native transport enforces; this
wrapper does not provide scoped redirects, scoped network permissions,
retry policy, per-request timeouts, cancellation, streaming or host
credential resolution. Do not use broad `--allow-net` as a sandbox for
untrusted request programs. For host-authorized, recorded observations,
use the existing app IO/session boundary; that boundary presently has
more limited HTTP capabilities than the direct native call.

The next native step is a typed HTTP host operation with explicit
method/target grant, request and response byte limits, deadlines,
redirect reauthorization and credential aliases. A later streaming
operation can publish headers and bounded body chunks through the
existing process/delivery protocol with acknowledgement and cancellation,
rather than inventing parallel HTTP-only concurrency semantics.

## Qualify

```sh
ebo test packages/http/tests.ebo
python3 packages/http/qualify.py --binary target/release/ebo \
  --out target/http-qualification
```

The qualification invokes a pinned offline package consumer, then sends
actual requests only to a temporary loopback server. It checks the
network permission refusal, malformed requests refused before any traffic,
UTF-8 query/body parity, binary bytes and digests, non-2xx responses,
header multiplicity, bounded oversized responses and physical connection
counts. It needs no external URL, credentials, build or remote service.
`--legacy-header-duplication` retains the old native header defect and
per-request connection creation as a negative comparison, not as a
passing production result.

### Qualification results

The package passed all 12 native Ebo tests and a locked offline consumer
check. The previous release CLI completed the loopback checks, including
a 256 KiB upload, a 2 MiB download and refusal above the 64 MiB response
cap. Its known header and connection defects were retained as negative
controls.

The patched native transport was also compiled independently of the CLI,
using the actual runtime's `Request` and `Response` types and the same
cached release `ureq` library for both arms. Eight alternating runs
per arm, each with 24 real HTTP/1.1 loopback requests, gave:

| Check | Before | Patched |
|---|---:|---:|
| TCP connections per 24 requests | 24 | 1 |
| Observed values for three repeated response fields | 9 (erroneous) | 3 |
| Median transport-only elapsed time | 8.551 ms | 4.695 ms |

All 384 request/response pairs matched expected status, body and
per-request headers; identical repeated response field values were
preserved by the patched code. The timing (1.82× median in this small
local fixture) is not a general internet workload benchmark. Isolated
native qualification is not an integrated CLI release qualification:
the full release rebuild was stopped at the disk safety floor and
must still pass the strict `qualify.py` run on a rebuilt Ebo binary.

The [isolated harness](qualification/transport.rs.in) and
[recorded measurements](qualification/result.json) are included. To
repeat the comparison using an existing, compatible pair of release
libraries, run:

```sh
python3 packages/http/qualification/replay.py \
  --runtime target/release/deps/libebo_runtime-b3333cab0281b9cb.rlib \
  --ureq target/release/deps/libureq-a85ab4e1fd9391ff.rlib \
  --out target/http-transport-recheck
```

These are the libraries used for the recorded result; substitute another
compatible cached pair if needed.
The script compiles only two small standalone programs and does not
invoke Cargo. It refuses to proceed below the disk safety threshold.
