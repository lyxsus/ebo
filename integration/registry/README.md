# Workspace registry

The registry is a directory of immutable source snapshots. The consolidated checkout keeps editable packages in `packages/`,
installed versions in `registry/` and archives in `releases/`. Keep `EBO_REGISTRY` pointed at the
directory with `SHA256SUMS` and the package folders. The index lists every
available version and its install command.

## Try the installed packages together

From the Ebo checkout, use the built workspace CLI.

```sh
export PATH="$PWD/target/release:$PATH"
export EBO_REGISTRY="$PWD/../ebo-registry/registry"
(cd "$EBO_REGISTRY" && shasum -a 256 -c SHA256SUMS)
ebo package fetch --locked --offline integration/registry/main.ebo
ebo check --locked --offline integration/registry/main.ebo
```

[main.ebo](main.ebo) is an offline consumer. It sends nothing. The
[shop contract](../openapi/shop.json) pins the allowed mapping. OpenAPI
validates a supplied reply and builds a source ontology. Semiotics links
the selected offer's SKU to `itemCode` and records which other roles were
left out. LLM prepares a local chat request from just that field. The
observation, source path, term IRI and receipt remain with the caller.

```sh
(
  set -eu
  input=$(mktemp)
  trap 'rm -f "$input"' EXIT
  jq -n --rawfile contract integration/openapi/shop.json \
    --rawfile body integration/openapi/offers.json \
    '{contract:$contract, body:$body, shop:"tbilisi", index:2}' >"$input"
  ebo apply integration/registry/main.ebo previewJson "@$input" |
    jq -r 'fromjson | .plan.transport.user, (.withheld | tojson), .observation.value[2].weight'
)
```

Expected output

```text
{"itemCode":"kit"}
["price","currency","available","weight"]
1.5
```

Use `preview` in Ebo for native values. `previewJson` retains the exact
decimal `12345678901234567.89` through the CLI's JSON boundary. The weight's
unit remains unknown. A change to just the weight leaves the model plan
unchanged. Changing the shop changes the source receipt. A modified contract
or an invalid offer cannot produce a model request.

## Reproduce the local releases

Build the CLI and install OpenAPI with the
[OpenAPI release instructions](../openapi/README.md#build-and-verify-a-standalone-registry).
Then run the companion checks. Their default Eboscope checkout is
`../eboscope`. Use `--eboscope PATH` for a different local checkout.
An optional `--ebo PATH` selects a different CLI binary.
The qualification needs Bash, jq, timeout, rustc, gzip and shasum.
The [catalog](catalog.ebo) orders versions and renders the index. The
[consumer check](check.ebo) compares the exact prices, provenance and
model requests. A [Rust host](sources.rs) handles filesystem checks,
archive framing and additive installation. Each run builds that host
in a temporary directory and removes it on exit.

```sh
bash integration/registry/test_sources.sh
bash integration/registry/qualify.sh --output "$EBO_REGISTRY"
bash integration/registry/qualify.sh --verify "$EBO_REGISTRY"
```

Without `--output` or `--verify` the companion check uses disposable
directories. With `--verify` the check reads the installed registry,
recreates fresh consumers and tests the joint example when OpenAPI is
present. No model, provider credential or network access is needed.

| Archive | Included sources |
| --- | --- |
| `ebo-openapi-0.3.0.tar.gz` | OpenAPI 0.3.0, HTTP 0.1.0, JSON Schema 0.1.3 and resources 0.1.0 |
| `ebo-llm-0.2.0.tar.gz` | LLM 0.2.0, HTTP 0.1.0 and JSON Schema 0.1.3 |
| `ebo-semiotics-0.1.0.tar.gz` | Semiotics 0.1.0 with the upstream notice, for private workspace use |

Qualification uses immutable snapshots from `EBO_REGISTRY`. The ten Eboscope operators resolve JSON Schema 0.1.3 and LLM 0.2.0 in both locked and fresh installs.

The checked source installer packages `lib.ebo` entries and transitive
registry dependencies. It checks installed files before merging, rejects
version and archive collisions, and rebuilds the registry index and
checksums after adding versions. Serialize writers to the same directory.
Checksums detect drift. Keep the registry and the expected archive digests
under trusted control.

[Release results and archive digests](../openapi/QUALIFICATION.md)
