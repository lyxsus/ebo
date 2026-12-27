# Audit 02 source screen

The five pinned trees contain 2,800 tracked Ebo paths, including symlinks.
The previous screen counted 2,677 paths. This refresh reads committed
blobs and leaves symlinks undereferenced.

| Repository | HEAD | Paths |
| --- | --- | ---: |
| Ebo | `2dbdec974cb06728ca3be0935fc2f8100a03e852` | 489 |
| Ebobo | `eb212b42b2ed5407773f129f2961e4b7fa017e87` | 2,123 |
| Ebonest | `7579ed8bd01e0dfc57729439bf2f630b86e6e646` | 17 |
| Eboscope | `0f8eb6adc203be634bc4ad41c59e4178e3aa5f82` | 100 |
| Crux | `593a88e6a8b68e9c83f76164367c48a0b1b609f4` | 71 |

| Path classification | B01 | B03 |
| --- | ---: | ---: |
| Maintained source pending ownership review | 158 | 135 |
| Protected G08 compatibility evidence | 4 | 0 |
| Versioned Eboscope source pending ownership classification | 0 | 3 |
| Historical and replay source | 71 | 35 |
| Frozen or pinned evidence | 493 | 380 |
| Generated output | 19 | 14 |
| Tests, examples, artifacts and negative-control paths | 0 | 0 |

The TSV records single-line helper matches. Path labels are review hints.
Multiline bodies, alternate callee spellings, exactly-one checks and other
predicates fall outside the screen. The negative controls for shadowing,
record equality, tensors and range boundaries remain in the idiom tests.

The one new maintained B01 candidate is Ebobo
`src/ebobo/research-loop/cold-investigation-v1/policy.ebo:5`.
Its helper imports collections and calls qualified nn arange with the
original bound. The proposed body is `std::nn::arange(n)`.
The same shape in `research-loop/investigation-recipient-v2/record.ebo:7`
belongs to the replay directory and stays out of the production batch.
There are no new maintained B03 matches and no newly qualified rewrites.

## First B01 review batch

- Ebobo `src/ebobo/representation/grid.ebo:9`,
  `src/ebobo/acquisition/relations.ebo:22`, and
  `src/ebobo/investigation/engine.ebo:7`.
  Replace the helper body with `std::nn::arange(n)`.
- Crux `integration/company-identity-web/main.ebo:13`. Replace the
  helper body with `std::nn::arange(n)`.
The existing CLI linked these entries during the previous audit. Import inspection found the
collections open or explicit sortOrder selection and the qualified nn
arange or explicit arange selection. Run the declaration-identity inventory
with the project linker and qualify both forms on the target native
revision before authorizing any edit. Ebo Polyview's `store.ebo:18` uses
an arbitrary iterator and falls outside the screened B01 range idiom.

## Eboscope compatibility and ownership

The four G08 scene snapshots under `src/eboscope/{annotation-layout-v6,blank-app-v1,unified-model-program-v1/luna-page-v2,ux-program-real-v2}/scene.ebo:68`
are protected compatibility evidence. Their TSV rows retain the observed
expressions and leave the proposed body blank. The corresponding
`host/eboscope/` paths are symlinks in the pinned tree.

The B03 helpers in `blank-app-v1/compose.ebo`,
`blank-proposer-v2/compose.ebo`, and `live-stage-source-v1/compose.ebo`
await ownership classification before consideration for migration.

## B03 decisions

The earlier native controls found that the count expression returns true
for a matching record while membership fails with K001. Tensor input
fails with P001 in the count form and K001 in the membership form.
These controls remain part of qualification on the target revision.

- Ebobo `acquisition/relations.ebo:23` is a review candidate for
  `x in xs`. The callers pass literal string lists and fields from
  incoming records. Verify those fields always carry supported scalars.
- Ebobo `lib/collections.ebo:7` exports a generic helper. Preserve it
  unless the full input contract can be established.
- Eboscope `query/compose.ebo:102` handles record equality in
  `uniqueRecords` and RDF terms in row cells. Preserve the helper.
- Eboscope `composition/primitives.ebo:41` and
  `composition/search.ebo:9` use fields of incoming values. Review
  the calling contracts before considering the proposed expressions.
- Ebo `crates/ebo-runtime/src/lang/editor.ebo:15` compares definition
  positions and search results. Preserve the helper pending structural
  value qualification. The existing CLI could not link the whole editor
  dependency graph in this checkout.
- Ebo SHACL `crates/ebo-runtime/src/validation/shacl.ebo:33` projects a
  constant and compares RDF values. Keep it outside this pass.

Frozen evidence, generated outputs, pinned copies, historical versions
and negative tests require source ownership or provenance review before
any candidate can be promoted. In particular, `current-source` nested
under Ebobo evidence is part of a capture. The remaining linked census
and target native qualification belong to the heavy stage.
