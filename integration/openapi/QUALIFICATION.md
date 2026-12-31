# Workspace release checks · 29 December 2026

## OpenAPI 0.3.1

Dynamic JSON object construction now comes from `ebo-json-fields` 0.1.0. The five-package standalone release passed 16 loopback requests, the 18-operation synthetic Crux check and all 56 local OpenAPI package tests. The SHA-256 of `ebo-openapi-0.3.1.tar.gz` is `b699ef1c45d6d49c6a68135700f3f529bd7c4487c0be70621a5d7ab94387d253`.

## Earlier 0.2.1 qualification

The workspace registry served `ebo-openapi` 0.2.1, `ebo-llm` 0.1.0 and
`ebo-semiotics` 0.1.0. Each archive is independently installable. OpenAPI
and LLM share `ebo-http` 0.1.0 and `ebo-json-schema` 0.1.3 for new projects.
Earlier releases remain available to pinned consumers. No external
publication, production data or model execution was involved.

## Crux

[The Crux verifier](verify_crux.py) started the real `crux-nexus-api`
development binary with a disposable synthetic store on loopback. It
compared `/openapi.json` with `/docs/json` and used the running origin to
resolve the declared relative server. A request without the required key
returned HTTP 401.

- **18 of 18 active GET operations** survived import, export and reimport
  with matching security requirements and URLs. All 18 returned 200 with
  validated data and distinct, resolvable source ontologies. Health was
  anonymous. The other 17 required an API key.
- The organizations catalog returned one row in one page. Separate
  loopback fixtures exercised multi-page cursor, offset and numbered
  reads, including an empty intermediate page and partial coverage.
- The separate migration document in `host/nexus-api/docs/nexus.json`
  had **38 of 41** successful offline round trips. Three inactive chat
  file routes declare `exclusiveMinimum: true` without a minimum.
  The importer refused `sizeBytes` on complete-upload and presign-upload
  and `expiresInSeconds` on download. No migration operations were sent.

The Crux checkout was used as a test host. The registry contains no Crux
client package.

## Native behavior

| Check | Observed result |
| --- | --- |
| [OpenAPI suite](../../packages/openapi/tests.ebo) | 56 of 56 passed |
| [Shop integration](tests.ebo) | 16 of 16 passed, including scoped shop identity, missing, null, zero and the reviewed RDF comparison |
| [Fresh consumer and local server](qualify.py) | 79 invalid contracts refused, six YAML negatives rejected and 16 HTTP exchanges verified |
| Workspace CLI | All 12 binary unit tests passed, including the two continuation tests. The HTTP integration and shop record/replay tests also passed |
| [Selected JSON Schema cases](../../packages/json-schema/verify.sh) | 1,188 passed, including optional numeric and regex groups. Four dynamic-reference cases were refused |
| [OAI Petstore](https://github.com/OAI/OpenAPI-Specification/blob/main/_archive_/schemas/v3.0/pass/petstore.yaml) | All three operations round-tripped |
| [Swagger Petstore](https://github.com/swagger-api/swagger-petstore/blob/master/src/main/resources/openapi.yaml) | All 19 operations round-tripped, including an octet-stream upload |

The CLI run used `cargo test --locked --offline -p ebo-cli --bin ebo -- --include-ignored`
with `EBO_SURFACE_LIB` set to the workspace Ebonest C library for the
otherwise optional journal test. The CLI build uses refreshed command
bootstrap files. Four previously stale trees for grants, IO, steps and
tools were also regenerated to allow the local CLI to start.

The local service checked header, cookie and query API keys, Basic and
Bearer credentials, JSON POST, PUT and PATCH requests, a bodyless DELETE,
and byte-exact binary upload. It checked refusal before dispatch for
changes to grants, single-use ordering, no redirect follow and one write
attempt when a response was lost. No write was sent to Crux.

The OpenAPI 0.2.0 importer initially round-tripped four of the larger
Petstore's 19 operations. The patch keeps XML annotations and vendor
metadata descriptive and adds an explicit binary request path. Both YAML
documents decoded to the same values as PyYAML 6.0.3. The operation check
compared identifiers, methods, servers, parameters, security, extension
metadata, request bodies and successful responses. It did not contact
either Petstore server.

The shop kit retains weight `1.5` and an unknown unit. The reviewed view
refuses kilogram conversion. Same-SKU rows from other shops keep distinct
identities. The source description is generated from the API contract.
The mapping into shop offers remains explicitly reviewed and versioned.

## Other installed libraries

[The companion checks](../registry/qualify.sh) passed 21 LLM fixtures and
64 offline round trips. The separate [LLM checks](../llm/qualify.sh)
also verified five hard refusals. All ten Eboscope operators produced
identical request plans in fresh projects with their pinned JSON Schema
0.1.0 and with 0.1.3. The operator lockfiles were left intact. Both
installation examples ran, and all 12 semiotics tests passed.

[The combined consumer](../registry/README.md) resolved the five packages
together, preserving an exact decimal price and the source observation.
Its model input contained only `{"itemCode":"kit"}`. Altering the weight
left the model plan unchanged. Altering the shop changed the request
receipt. Invalid data and a changed contract did not produce a plan.

## Reproduction and limits

Use the [OpenAPI instructions](README.md#build-and-verify-a-standalone-registry)
and [registry instructions](../registry/README.md#reproduce-the-local-releases).
The optional document comparison requires local copies of the two linked
YAML fixtures, the sibling Crux document and PyYAML. The
[verifier](verify_documents.py) checks their SHA-256 values before running.

```sh
python3 -B integration/openapi/verify_documents.py --registry "$EBO_REGISTRY" \
  --oai /path/to/petstore.yaml --swagger /path/to/swagger-petstore/openapi.yaml
```

Six [installer tests](../registry/test_sources.sh) passed. Independent builds
produced byte-identical archives. Installing them in reverse order produced
the same registry. All 49 indexed files verified, and the earlier 0.2.0
archive and existing version directories were unchanged.

| Archive | SHA-256 |
| --- | --- |
| `ebo-openapi-0.2.1.tar.gz` | `dbdb659d65daf7cf06711335eeb24fd45fb0d37cb8a91fea2b3304f164dc2001` |
| `ebo-llm-0.1.0.tar.gz` | `5d7f2a08302da52c039af5294e9782b0aac2c9b5c37fca2e75b0f2411e1cc2df` |
| `ebo-semiotics-0.1.0.tar.gz` | `34574bad7bd1e11195d7e4a54d592236c55c770bbfb4754d1181adb37263528e` |

These results cover the [documented subset](../../packages/openapi/README.md#supported-subset).
OAuth and OpenID Connect rely on preissued tokens. Dynamic or remote schema
references, YAML aliases and tags, XML payloads and multipart uploads are
outside this release. Live calls require the workspace CLI with
`--http-grants`. The suites above are targeted package and integration
checks. They do not establish full OpenAPI or JSON Schema conformance.
