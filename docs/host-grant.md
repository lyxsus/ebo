# One-use host grant v1

[Runtime interface](../crates/ebo-runtime/src/execution/grant.rs) · [Source receipt and ordinal mapping](source-receipt.md)

This interface supplies a comparison and consumption sequence for a trusted host. It has no built-in trust root, key discovery, signing path, clock, replay database or dispatch path. A host without an independently configured verifier and atomic consumption mechanism must defer. No existing application gained authority through this change.

## Host contract

1. Resolve the current source, revision, selector, mode, scope, exact operation, authorized issuer configuration and observation **outside the claimant**. Bound input lengths before constructing values. Pin the operation-specific schema, verifier and algorithm, limits, purpose, audience, key generation and source-owner policy in the selection policy commitment. Keep each required independent approval separate. An explicit denial from any mandatory gate wins.
2. Construct the expected `Grant` locally. Its action commitment binds the exact ordered actions and inputs, their costs and stop rules, and all relevant record, witness and packet commitments. Use a versioned unambiguous encoding agreed by the owner. The host checks the actual plan length and costs against live limits. One nonce covers one exact operation or one entire bounded plan. Partial execution cannot refresh its budget.
3. Call `expected.verify_once(&policy, proof, authenticate, consume)`. Only the detached proof comes from the claimant. The local enable flag, current time and maximum action count are independent of the proof. Permit must be true, count positive and within the cap, and time in the half-open interval from valid_from to expires in Unix seconds.
4. Authenticate the exact bytes of `Grant::statement()` under the preconfigured issuer. Reject unknown or revoked keys and unsupported algorithms. Never load a key, issuer policy, approval or callback from a submitted record. Returning true without signature verification defeats this contract.
5. In the final trusted callback, atomically recheck the grant, current revision, validity, revocation, applicable owner permissions and remaining budget, then consume the unique (authority, nonce) pair exactly once. Refuse replay, conflict and storage uncertainty. On uncertain outcomes reconcile the original operation before considering any new grant. For later effects the owner must still hold the appropriate lease and enforce per-action bounds. Verification does not execute or roll back effects.

The signed bytes are compact UTF-8 JSON in the fixed order below. Byte arrays are 32 JSON integers, identifiers are exact strings and numbers are unsigned decimal integers. Use the Runtime serializer as the reference for escaping. Never round large integers through floating point.

```text
["ebo:host-grant:1",[authority,source,revision,selector,mode,policy,observation,count],scope,operation,action,actions,valid_from,expires,nonce,permit]
```

## Owner handoff

- [E694](../../ebobo/research/g34/e694-receipt-order/README.md) uses the independently map-bound selection. Pin the original ordered witness and its inverse checks with the artifacts in the action. Require source verification in addition to grant verification. A packet shared by two valid permutations cannot select the authorized one.
- [RCA](../../ebobo/research/rca/game-checkers-interface-v1/SOURCE-HANDOFF.md) retains the G2 refusal. Fixture integrity, source role, dispatch and training are separate. Do not reinterpret a fixture signature as a grant. The source owner must independently authorize the exact plan and the controller must verify the live owner, private sink, action menu, reset, spending and stop conditions.
- [Ebonest](../../ebonest/notes/graph-query-qualification.md) binds the exact endpoint, dataset, request, transport and response policy in its own approved schema. Check each required authority before traffic. Missing permission remains a hard refusal even under SILENT. Response completeness, revision and cancellation are separate checks.

The synthetic consumer uses a fixed test-only Ed25519 public key and a local atomic flag. It checks a separately encoded Python vector with Rust ring 0.17.14. This demonstrates host integration in one process. Durable replay protection, external issuer identity, key lifecycle, real source custody and application adoption remain unverified.
