# Read one API operation from its contract

A parts shop publishes an OpenAPI 3.1 contract. [main.ebo](main.ebo) reads it,
plans one GET request, checks the reply and maps it to the same offers that
[stock.ebo](stock.ebo) holds as RDF. The question at the end, which offers are
in stock in euros, never asks where the offers came from.

The application uses the [native OpenAPI package](../../packages/openapi/README.md).
See the [release checks, Crux results and archive digests](QUALIFICATION.md).
Use the registry steps below to install the pinned dependencies on a fresh checkout.
From the Ebo root, serve the sample reply and run the program.

```sh
python3 -m http.server 8931 --bind 127.0.0.1 --directory integration/openapi &
ebo app io integration/openapi/main.ebo '"tbilisi"' \
  --grant Read contract integration/openapi/shop.json \
  --grant Get 'https://parts.example/v1/shops/tbilisi/offers?limit=50' http://127.0.0.1:8931/offers.json \
  --record offers.jsonl
ebo app io integration/openapi/main.ebo '"tbilisi"' --replay offers.jsonl
```

The last line reports the kit at 20.5 euros and `"sameAsRdf":true`. The program
chooses the address from the contract. The host decides whether that exact
address may be read and where it leads, so a contract cannot grant access.
The replay repeats the answer without a grant or a network.

## What is checked

| Step | Refused, with the reason |
| --- | --- |
| Contract | A changed file, because the mapping was written for the pinned one |
| Operation | An ambiguous ID, a write through the GET planner, a GET body or an invalid destination |
| Schema | Unknown assertions in the [shared validator](../../packages/json-schema/README.md) and references outside the document |
| Inputs | Missing, unknown or out of range values, and unsafe path segments |
| Mapping | A number without a unit that the contract requires or [offers.ebo](offers.ebo) states |
| Reply | Each place that breaks the schema, such as `value[0].price: below the minimum` |

All but the last happen before any request is made. A missing `available` is an
error, `null` means that the shop has not counted, and zero means none are left.
The view keeps the last two apart.

Run the cases with `ebo test integration/openapi/tests.ebo`.

## Shop example limits

The [library](../../../ebo-registry/packages/ebo-openapi/README.md#supported-subset) also reads
OpenAPI 3.0, shared parameters, local component references and composed
schemas. This particular mapping still pins the shop contract, one operation
and a body-only JSON 200 reply. It does not follow pages or authenticate.
The unit check looks for a declared unit. It cannot tell whether a price
includes tax. A passing reply fits the contract, which does not make it true.

## Source and domain meaning

A valid observation retains the native rows and a generated ontology.
`mappedView` applies the versioned shop mapping while keeping the original
observation. The offer identity combines shop and SKU. Only the Tbilisi
fixture can match the local RDF identities. Weight remains available in
the source, with no claim about its unit. The kit's 1.5 cannot be used as
kilograms. The summary carries the source ontology IRI, reply and contract
digests, coverage, mapping revision and unmapped field list. Rebuild the
description with `api::describe(op, 200)` from the pinned contract and
use the recording to recover the exact reply.

## Build and verify a standalone registry

From the Ebo repository root, build the CLI with the HTTP grant transport.
The Python scripts orchestrate tests on loopback and copy Ebo source files.
The library uses neither Python nor external validators at runtime.

```sh
cargo build --release --locked --offline -p ebo-cli --bin ebo
export PATH="$PWD/target/release:$PATH"
export EBO_REGISTRY="$PWD/../ebo-registry/registry"
python3 -B integration/openapi/qualify.py --ebo target/release/ebo --output "$EBO_REGISTRY"
(cd "$EBO_REGISTRY" && shasum -a 256 -c SHA256SUMS)
ebo package fetch --locked --offline packages/openapi/lib.ebo
ebo test packages/openapi/tests.ebo
ebo package fetch --locked --offline integration/openapi/tests.ebo
ebo test integration/openapi/tests.ebo
cargo test --locked --offline -p ebo-cli --test general openapi_operation_reads_the_same_offers_as_rdf
```

`qualify.py` installs a fresh consumer from a temporary registry, then tests
authorization, API key placement, Basic and Bearer credentials, four
mutation verbs, binary uploads, paginated reads, redirects, lost replies and single-use
grants. It checks the files and deterministic archive before installing
them. With no `--output` it leaves only the test report on stdout. With
`--output` it also writes `ebo-openapi-0.3.1.tar.gz` in the sibling registry checkout’s `releases/` directory, or beside a standalone registry.
Existing version directories and archives are immutable. The
[registry tools](../registry/README.md) verify existing checksums, add
missing versions and rebuild the shared index. Each archive contains
only its release and the declared dependencies.

### Verify against the Crux development host

The following requires a sibling Crux checkout with its locked dependencies
available. The test uses only a disposable store, a randomly generated
fixture key and an ephemeral loopback port. It never opens a real reference
database. It imports the active contract at `/openapi.json`, cross-checks
`/docs/json` and verifies a 401 without a key. It reviews and executes the
18 active GET operations, including health, and checks the catalog page
metadata, sample records and source ontologies. The larger migration
contract at `/docs/nexus.json` includes inactive routes and writes.

```sh
cargo build --locked --offline --manifest-path ../crux/host/nexus-api/Cargo.toml \
  --features synthetic-fixture --bin crux-nexus-api
python3 -B integration/openapi/verify_crux.py --ebo target/release/ebo --registry "$EBO_REGISTRY"
```

### Check the shared validator

Use a local checkout of the
[JSON Schema Test Suite](https://github.com/json-schema-org/JSON-Schema-Test-Suite/tree/5010d028b8ad1ae1cce4ee85e495730cd38f374a).
The harness selects compatible 2020-12 assertion and applicator cases plus
five optional regex and numeric groups. Ebo parses the original fixture
text so large values reach the validator intact. Dynamic references are
reported separately.

```sh
sh packages/json-schema/verify.sh /path/to/JSON-Schema-Test-Suite \
  --ebo target/release/ebo --registry "$EBO_REGISTRY"
bash integration/llm/qualify.sh --ebo target/release/ebo
```
