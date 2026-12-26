# Native delivery over negotiated Ebonet frames

**Queued for an actual trace.** The [independent scorer](../scripts/score_live_negotiation.py)
freezes two decisions. A socket trial can establish transport behavior.
Native qualification additionally requires the Rust owner in the same
captured run. Never splice a historical host transcript into a new run.

## Evidence intake

Use the Ebonet owner's exact capture and separately supplied SHA-256.
Retain the run identity, ordered raw frames in both directions, link and
opening identities, receiver actions, source and binary pins, local host
commands and responses, and exit and guard receipts. Check the active
host against [the API](../crates/ebo-runtime/src/program/live.rs) and
[credit tests](../crates/ebo-runtime/tests/live_credit.rs). Review any
drift from the frozen anchors. No native token crosses a socket.

After handoff, write only the read-only decoder for the supplied format.
Verify lengths, checksums and negotiated version independently. Join
the session, epoch, contract, position, positive revision, payload and
attempt across both endpoints and the native host. Count each logical
position once. Check the actual payload lengths separately from headers
and retransmissions. Inspect the whole capture for missing records,
conflicting duplicates, unexpected accepts and trailing work.

The decoder supplies local measurements to `score(raw, receipt_sha256,
read, edits)`. For each observed case, `read` supplies the ordered record
indices and integer tuple described in `EXPECTED`. These are local scoring
inputs only. Never import producer decisions, read a summary as a capture
or infer a refusal from silence. A zero requires a recorded challenge,
a bounded response or terminal observation and the before and after
state. Omit an unobserved case. Reject malformed or contradictory evidence.
Count an actual violation in its row even if a later retry succeeds.

## Transport controls

- Challenge admission before negotiation. Once negotiated, observe two
  distinct 4,096-byte admissions. Require an empty slot and a ready third
  item. Replay the identical absolute grant `(2,8192)`. Measure prior
  positions and bytes plus newly emitted DATA. Repeat with either limit
  raised alone and with `(3,12287)`. Use separate branches for incomparable
  grants. Only `(3,12288)` admits one new position, index 2.
- Reconstruct each endpoint's contiguous accepted history from actual
  payloads and decisions. Include opening, epoch, contract, positions,
  revisions and values. A matching retained prefix permits a resume with
  the same limits, charges and effect count. Replaying an unfinished
  position requires a fresh attempt. Challenge its occupied buffer with
  the old release and then the old reply. Neither may advance anything.
- Separately challenge a valid but divergent history at equal count and
  revision, and loss of the receiver record. Require explicit reset in
  each case. Check that the old grant, DATA and reply lose authority. The
  new epoch has zero usable credit before a fresh grant. Probe a zero
  revision on the positive-revision wire and require refusal.

## Native owner controls

Use the existing `delivery/owner.rs` and `delivery/source.ebo` fixture in
Ebobo's `research/ebonet` as the behavioral anchor. The host alone checks
the retained `DeliveryId` against `pending_delivery()` and calls
`acknowledge`. Trace the outcome of local equality checks, never token
contents. The original host starts silently and lacks a readout for
retained history after cancellation. Missing witnesses stay open.

1. In a separate opening, use the initial-null case in `live_credit.rs`.
   Observe a pending null at revision 0, a blocked edit and no DATA.
   Local acceptance returns `Accepted(0)` with no transport advance.
   A silent opening at zero cannot stand in for this case.
2. On the ordinary fixture, sample pending identity, value, blocked edit
   and accepted head after bytes arrive, after buffer release and after
   a verified proposal. They must remain stable until the exact native
   acceptance. Check a foreign ID at the same revision, duplicate after
   acceptance and superseded ID after the next output. Require respectively
   `StaleAttempt`, `Duplicate` and `StaleAttempt` without extra acceptance.
3. Require accepted revisions 1, 3 and 4 in order. Revision 2 is silent.
   For revision 5, cancel after receiver application and before native
   acknowledgement. The receiver total stays 32. Require retained history
   `(5, 7)`, no pending delivery, `Closed` on the held ID, and no further
   effect, acceptance or resume after late frames.

## Independent fault scoring

First verify the untouched capture. Only then make isolated, in-memory
edits derived from witnessed records. Preserve valid framing and record
the changed indices. Challenge third-item admission, false resume,
stale buffer release, revision-zero admission, early settlement and
acceptance after cancellation. The six exact target tuples in `FAULTS`
are fixed. A missing row, parse failure or checksum rejection earns no
credit for detecting a semantic fault. Keep each changed digest and
observation beside the original. Report transport and native coverage
separately. Incomplete coverage cannot pass.

Wait for missing captures through the existing handoff. This plan adds
no transport, scheduler, Ebo syntax or durable recovery.
