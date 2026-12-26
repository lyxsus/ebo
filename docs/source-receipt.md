# Local verification of ordered source receipts

Host interface v1 · [implementation](../crates/ebo-runtime/src/execution/receipt.rs) · [synthetic tests](../crates/ebo-runtime/tests/source_receipt.rs)

Use `ebo_runtime::execution::receipt::verify(expected, lookup, claimed, order, record, packet, limits)` only inside the trusted host. This checks exact agreement with one independently selected decision. It has no network, registration, signature, durable storage or source-reading capability. Success returns unit. It does not grant read, publication, training, evaluation or effect authority.

## Inputs and custody

1. Before reading a candidate, the host fixes the authority configuration, source handle, current revision, selector, mode, policy commitment, observation commitment and ordinal count in `Selection`. Use the immutable snapshot or a transaction that keeps its observation valid through use. Re-resolve before reuse. Freshness cannot be inferred from two matching old inputs.
2. `lookup` receives only the expected selection. Use one authenticated independent decision or one derived by the approved implementation over the immutable host observation. Return `Decision::Unavailable` for absent, ambiguous, stale or unauthenticated evidence, and `Refused` for denied, unsupported or incomplete decisions. Only `Accepted(Binding)` supplies the exact selection, original order and two independent SHA-256 byte commitments. A callback that trusts the candidate defeats this precondition. There is no candidate acceptance flag.
3. Require a versioned, unambiguous representation for both commitments. The observation binds the capture event, ordered document identities and byte hashes or immutable snapshot, scopes, reader versions, typed inventory and retained map to original ordinals. Policy binds the approved algorithm, dictionary, limits, implementation and verifier pins. These are opaque digests here. The host checks their construction, provenance and allowed versions independently.
4. Bound input sizes before decoding. Supply the candidate's claimed selection and rank-to-original permutation. The trusted verifier must reconstruct the complete record from the frozen observation and order, check decoding and exact re-encoding, and supply the reconstructed bytes and exact packet bytes. The comparator separately checks size bounds, exact acceptance, a full permutation and both byte hashes. It cannot reconstruct a graph from a digest or detect a dishonest host. Keep refusals terminal.

## Consumer boundaries

- **E694** · Use the [authority handoff](../../ebobo/research/g34/e694-qualification/AUTHORITY.md). A fixture position is insufficient as an external selector. Preserve the independently chosen case and mode, scopes and reader order including blank graph headers and recursive quoted terms. For identity the witness must match exactly even when two permutations produce identical bytes. Check the inverse in the graph verifier. This interface admits only exact order. It does not implement the weaker canonical-equivalence path or derive an original address from packet bytes.
- **RCA** · Preserve the [capture owner's identities](../../ebobo/research/rca/experience-v1/capture.py). Keep graph URI, source revision, scope, case, event pin and authorized role distinct from graph head, record pin and source packet pin. A family receipt may cover multiple events. Use owner-defined byte representations for record and packet commitments. An event without an ordered witness must not invent one. Zero ordinals means a verified empty domain. Corpus eligibility, terminal assessment, reward and custody remain separate checks.
- **Ebonet** · The [matched controller](../../ebobo/research/ebonet/matched/README.md) already grants from local pending state. Preserve the exact attempt, session, epoch, revision and position. A transport acknowledgement cannot provide a source decision.
- **Ebonest** · The [synthetic receipt query](../../ebonest/notes/graph-query-qualification.md) can expose conflicts. Require the complete typed bag against the independently pinned expectation. Neither a single row nor a successful endpoint response establishes freshness or authority.

The [existing witness verifier](../crates/ebo-runtime/src/evidence.rs) checks local observation identity. The [execution revision](../crates/ebo-runtime/src/execution/mod.rs) covers a selected view and its triples. Neither attests the original reader order. This host helper is additive and has no automatic call sites. Independent source acquisition, issuer authentication, numbering reconstruction, live adoption and formal qualification remain open.

## Sparse ordinal domains · ordered observation v1

The optional `execution::receipt::OrdinalMap` keeps the dense verifier unchanged. Its inputs are canonical nonnegative ASCII decimal strings. Require strict numeric ascending order, unique values and no leading zeros except the single digit zero. Comparison uses digit count then bytes, without converting an original ID to a machine integer. Pin the scheme and limits in host policy. Scheme names are nonempty ASCII letters, digits or characters from `-_.:`.

The table digest is SHA-256 over the compact UTF-8 JSON array `[scheme, table]` with both the scheme and each ordinal encoded as JSON strings. No spaces, escaping, BOM or final newline occur. For the [E694 handoff](../../ebobo/research/g34/e694-receipt-order/README.md), use `OrdinalMap::new("E694-dense-ordinals-v1", &table, 32, 128)`. Use only identity mode in this adapter.

The combined observation is SHA-256 over these concatenated **raw bytes**, in order.

1. ASCII `ebo:ordered-observation:v1` followed by one zero byte.
2. The 32-byte base observation commitment.
3. The 32-byte table digest.

Use `map.bind(base)` exactly once with `base.count == table.len()`. It returns the selection with only its observation field changed. For table `["0","1","3","5"]`, the map digest is `fc82a29c51da93eda9b07e077f84f89508534f7a5dc006cbf8f85ce75cad5eaf`. With a synthetic base of 32 bytes each equal to 2, the combined digest is `be830d1b6ff32d5a6bd45fcfb217212b04ae2b758fa8ab61a17b0639a0080546`.

The source owner retains one immutable table spanning all relevant scopes. The issuer binds that exact table and the original authorized witness before seeing any candidate. The verifier independently derives the expected bound selection from the trusted table. Require the authenticated decision to carry that selection already. Never upgrade an old decision by wrapping it after receipt. Bind any submitted table independently to the claimed base and require equality with the expected selection. Translate both original orders against the trusted table using `map.dense(original)`. Never accept a candidate-supplied dense permutation as proof of its original domain. Pass the bound selections, authorized and submitted dense orders and checked artifacts to the existing verifier. Recover each original ID as `table[dense[rank]]` and check the original witness commitment and inverse graph relation separately.

The map digest alone does not attest a source. This helper has no issuer, source lookup, ordinal discovery, graph reconstruction or canonical alternative-order acceptance. An independently held observation, authenticated decision and complete graph verification remain prerequisites.
