# One capture for the Events and Ebonet checks

This agreement extends the [native verification plan](reactive-negotiation.md).
The [frozen scorer](../scripts/score_live_negotiation.py) remains unchanged.
Its SHA-256 is `fa187c71ba00a84bf1e67b0db70d2a255cd45a6d6f0fb516191e05182474bcac`.
The earlier readers address different event indices and frame counts.
Neither earlier score supplies an observation here.

## One owner across a transport reset

Use one run identity, two distinct relay sessions, the initial-null and
ordinary openings in the same Rust host, and one retained accumulator.
Each returned typed record must bind the native revision and integer.
Count actual bytes in the relays. Decode the integer from the returned
record and compare it to the native pending output before application.

| Source revision | Transport position per lane | Logical effect position | Required result |
| --- | --- | --- | --- |
| 0 | None | None | Initial null, blocked edit, local Accepted(0), no DATA |
| 1 | 0 | 0 | Add 7 once across two attempts, then acknowledge |
| 2 | None | None | Silent, no charge or acknowledgement |
| 3 | 1 | 1 | Add 7 again under a new ID, then acknowledge |
| 4 | 2 | 2 | Admit 11 only with both limits sufficient, then acknowledge |
| 5 | 0 in the fresh epoch | 3 | Add 7, then cancel with total 32 and no fourth acknowledgement |

After both confirmations at revision 4, require no outstanding work and
an accumulator total of 25. Challenge equal-length conflicting history
on one lane and loss of retained history on the other. Each must return
a gap and complete an explicit reset. No new credit carries over. Bind
the fresh position zero to the fourth logical effect at revision 5.
Neither the native opening nor the accumulator may restart. Report any
locally injected old reply separately from socket observations.

## Witness rules

Use one ordered capture with raw frames in both directions, exact host
response lines, before and after state, controller timestamps, opening,
session, epoch, contract, link, revision, position and attempt. Verify
source and binary pins, host and worker exits, build and runner receipts
and a separately supplied digest. Correlate each host decision with the
same relay bytes and accumulator request. Keep every DeliveryId local.

- Challenge admission before negotiation and a checksummed zero revision
  independently of the real initial null. With both slots clear after two
  4,096-byte inputs, repeat (2,8192). Challenge (3,8192) and (2,12288)
  on different lanes, then (3,12287). Require the same pending revision
  4 at (3,12288). Each lane admits position 2 once. Verify all refusals
  by request and bounded response, with no extra DATA.
- At revision 1 retain the verified prefix, limits and charges across
  reconnect. Fence the old attempt. Identify the old fragment release
  and old reply while the current continuation is outstanding. Neither
  frees the buffer or advances the head. Require the matching release
  before fragment two. Count one effect across both attempts.
- Capture 16 blocked edits, one for the initial null and three for each
  of five deliveries including the retry. Check pending identity, value
  and heads at byte receipt, buffer release and proposal. Check foreign,
  duplicate and stale acknowledgements. Only exact native acceptance can
  precede transport confirmation. After cancellation require history
  (5,7), no pending result, Closed for the held ID and no extra effect,
  acceptance or resume.

The machine-readable matrix is a verbatim extraction of the scorer's
14 transport tuples, 11 native tuples and six fault targets. Apply each
fault to a separate in-memory copy of the verified original. Preserve
framing, record changed indices and digests and require the exact
target deviation. No parse error, absence of evidence or summary counts
as a detected fault. Evaluate both gates on the same digest. Keep missing
rows incomplete. This review covers local retained state only.
