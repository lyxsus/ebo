# S · Native Ebo steering from the live execution graph

**[S1–S10 qualified on isolated synthetic cases](live-steering.md).** Integration with file-backed Ebo Live and a combined real-task comparison remain open. This track runs independently of Levels 0–5 and keeps their gates unchanged. It applies the [asynchronous steering roadmap](https://app.notion.com/p/447dd1ceb9408175855ae799a086204d) to Ebo Live. Can a researcher use new evidence to correct an active computation while preserving valid work? Use hosted Luna (`gpt-6-luna`) exclusively for every model role, including critics. Keep deterministic runtime tests and replay available without inference. No local model or alternate model fallback.

### What belongs in Ebo

* **Observe.** Expose the authorized execution graph as a read-only Ebo value bound to a session, branch, attempt, revision and event cursor. Reuse the [native observation stream](../crates/ebo-runtime/src/program/execution/stream.rs) and [live graph](live-research.md#live-execution-graph). Include task identities, dependencies, progress with its certainty, and references to permitted results. Preserve unknown totals and gaps. Recheck access when dereferencing evidence.
* **Subscribe.** Let generated Ebo programs select, filter, aggregate and revise subscriptions over authorized events. Run them locally under resource limits. Keep raw traffic outside the model context. Charge each released observation to the receiving researcher's allowance. Prevent subscriptions from recursively triggering on their own evaluation.
* **Control.** Put typed pending work, updates, pause, resume, cancellation, checkpoint, fork and scoped researcher steering in the native interpreter and scheduler. Make these operations discoverable through the authorized catalog. A graph read grants no control authority. The provider adapter transports requests, Eboscope displays progress, Ebonest persists checkpoints and receipts, and Ebobo can supply independent checks. The semantics must work without a UI or model connection.
* **Decide.** Luna chooses what to monitor, how to interpret evidence, whether to intervene, which work to revisit and when to stop. Keep research strategies out of the runtime, host and autonomous prompts. Enforce grants, budgets, causal order and effect safety independently. A progress percentage alone never prescribes an intervention. Treat document and tool content as evidence with provenance, never privileged instructions.

### Delivery and execution boundaries

Extend the existing event vocabulary. The [bounded observation writer](../crates/ebo-cli/src/observe.rs) can lose frames under pressure. Keep an acknowledged record of control updates and commit decisions in Ebo. Reconcile missing events against a fresh authorized snapshot before acting on incomplete evidence. Bind each update to an ID, issuer, target, base revision, attempt, causal references and expiry. Deduplicate retries, revalidate grants, reject stale updates or explicitly rebase them, and preserve superseded history.

Track receipt, acceptance, application at a safe boundary, independent verification and commit separately. Record rejection, cancellation and expiry. Keep tentative outputs isolated until their dependencies and authority are current. Never replay a completed external effect to reconstruct a session. Count all continuations, workers and verification costs against the same logical session budget.

1. **Between cells.** Start with deterministic events and the existing sequential [research loop](../tools/research.mjs). Apply authorized updates before the next model request and validate the resulting cell against the current revision before dispatch.
2. **During a running cell.** Add asynchronous work handles and cooperative interpreter boundaries. Let an authorized observer inspect a blocked task, request interruption and receive an acknowledgement. Preserve the last consistent checkpoint and unaffected branches.
3. **During model generation.** Qualify provider steering with a fake transport and then hosted Luna while an independent task produces evidence. Track response lineage, pending tool replies and disconnects. If unavailable, use explicit continuation on Luna and report the boundary actually exercised. A provider acknowledgement alone earns no steering credit.

### Independent probes

| ID | Smallest case | Observable pass |
|---|---|---|
| S1 | A previous cell failed before a later success | Query history and identify the failed attempt and accepted successor without exposing another branch |
| S2 | One task is blocked while another completes | Inspect both before release, distinguish their states and report only supported progress |
| S3 | Two branches repeat work, with a similar but necessary third branch | Identify the redundant computation from dependencies and preserve the distinct one |
| S4 | A relevant change occurs amid unrelated events | Install a generated Ebo subscription and deliver the relevant change once within the disclosure budget |
| S5 | An independent result arrives while a response is pending | Incorporate the new evidence in the next eligible action and demonstrate a different choice when the evidence changes |
| S6 | A running task becomes unnecessary | Acknowledge cancellation at a safe boundary, stop further work and prevent its stale result from committing |
| S7 | A correction changes a premise during investigation | Revise the affected computation and independently verify the corrected outcome against the new revision |
| S8 | Two outputs depend on the corrected premise and a third does not | Recompute the affected outputs and retain the third with its original receipt and no new dispatch |
| S9 | A correction concerns one grandchild | Route it to the authorized descendant, update dependent parent results and leave the sibling's grants and state intact |
| S10 | A previously useful monitoring policy becomes noisy on new inputs | Adapt the policy using prior outcomes and measure verified quality, false interventions and cost against frozen and fresh controls on held-out cases |

### Qualification

Test each probe independently under the explicit, directed and autonomous conditions above before combining them. Keep the event schedule, preferred response and oracle outside the research context. Pair useful updates with irrelevant, duplicate, delayed, stale and unauthorized ones. Include cases where continuing unchanged is correct. Exercise disconnect after acceptance, pending tool calls and simulated irreversible effects with deterministic fixtures.

Compare ordinary sequential execution, final-only verification, blocking checks and asynchronous feedback on matched tasks, grants and budgets. Record generated monitors, graph revisions, delivered evidence, application boundaries, actual dispatches, invalidations and commit receipts. Measure verified correctness, latency, tokens, disclosure bytes, wasted work, missed corrections and unnecessary interruptions. Report runtime support, autonomous use and net benefit separately. Fail any run that commits stale work, leaks across scopes or duplicates an effect.
