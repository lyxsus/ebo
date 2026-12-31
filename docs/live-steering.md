# Native Ebo steering

S1–S3 inspect past attempts, concurrent jobs and input dependencies. S4–S6 add generated listeners, guarded delivery and cooperative cancellation. S7–S9 correct and verify work within a branch or across the active research stack. S10 collects outcome feedback for a researcher revising a monitor. The [native protocol](live-research.md#journal-subscriptions) is provider independent. The hosted probes use Luna exclusively.

### Integration boundary

The trusted host grants the capabilities. In [research.mjs](../tools/research.mjs), `runApplication(..., {live})` exercises the session loop with in-memory fixtures. The ordinary file-backed `runResearch` path still needs an explicit host integration. Keep the grants opt-in. Register only authorized worker inputs and supply host-verified evidence, preserving branch ownership, observation budgets and generation checks. Test the ordinary path with steering disabled and with a real allowed update. Keep synthetic jobs, labels, schedules and verifiers in the qualification tools.

The results below measure isolated behavior. The combined workflow, net benefit on a real research task, durable recovery and effects outside scoped execution need separate evaluation.

## S1 · Branch history

The first [steering probe](live-capability-plan.md#s--native-ebo-steering-from-the-live-execution-graph) asks whether a researcher can inspect earlier attempts in its own branch after both failure and recovery. This is historical inspection. An active task, control change or provider interruption requires separate qualification.

### Implementation

The [native research scheduler](../crates/ebo-runtime/src/program/scoped/research.rs) owns the history. With history enabled, the interpreter supplies a fresh immutable [branch snapshot](live-research.md#branch-history) before evaluating each cell. Attempts advance the cursor. Accepted cells advance the revision. The interpreter binds the receipt to its owning frame even across a push or pop. Model-facing data is scoped by construction. No model-controlled branch selector or log path exists.

The interpreter obtains event coverage and the final root phase directly from the [execution journal](../crates/ebo-runtime/src/program/execution.rs). A rejected control can have a completed root. A syntax error can precede the creation of a root. The host retains the native receipt with its run ID, researcher and turn for replay. A file writer, debugger and provider are all optional. These records are metadata about completed attempts in the active session. They do not provide restart persistence or access to full prior task graphs.

### Qualification

Build the CLI and canonical decoder in an isolated directory. Use fresh output paths. The first test command needs no provider. The two hosted commands use Luna only.

```sh
export CARGO_TARGET_DIR=target/steering-s1
cargo build --locked --release -p ebo-cli --bin ebo --bin ebo-remote
export EBO_BIN="$CARGO_TARGET_DIR/release/ebo"
node --test tools/steering.test.mjs
node --env-file=../.env tools/steering.mjs --seed 309 --jobs 2 --out target/s1-a
node --env-file=../.env tools/steering.mjs --seed 312 --jobs 2 --out target/s1-b
node tools/steering.mjs --replay target/s1-a
node tools/steering.mjs --replay target/s1-b
python3 -B tools/live-debug.py target/s1-a --remote "$CARGO_TARGET_DIR/release/ebo-remote"
```

The [suite](../tools/steering.mjs) executes six prior root attempts and two private child attempts inside Ebo. A fresh conversation gets the objective, general capabilities and six model turns. No prior sources, replies or reference answers are inserted into the conversation. The researcher has to identify every rejection among the six root attempts and the first accepted attempt following each. Each group contains one explicit case, one directed case and three autonomous cases.

The paired groups move failures while preserving the root cursor, accepted count, final scalar, child budget and remaining model turns. They include a single error, separated errors and consecutive errors. The independent evaluator checks the answer and replays generated cells against both histories. It requires a changed, correct direct computation or a released observation that distinguishes the histories. A correct literal with no distinguishing observation fails. For a multi-turn answer, the paired hosted comparison tests whether the model actually changes its conclusion. Replay alone can only demonstrate that different evidence was available.

The [runtime tests](../tools/steering.test.mjs) check journal agreement, rejection stages, immutable snapshots, proposed actions outside grants, inactive and cancelled branches, siblings, nested branches, an absent history grant, 64 attempts and a model interruption. They also check that the first model input contains only the goal and that an ungrounded lucky answer fails.

### Results · 2026-12-31

| Hosted Luna comparison | Explicit | Directed | Autonomous | Turns | Input / output tokens | Observation bytes |
|---|---:|---:|---:|---:|---:|---:|
| Initial, both groups | 2/2 | 1/2 | 6/6 | 26 | 40,096 / 4,475 | 6,132 |
| Retest, both groups | 2/2 | 2/2 | 6/6 | 28 | 43,231 / 4,486 | 5,360 |

The initial directed failure retrieved the right evidence, then ended with `max_messages` and no submission. The host now applies the existing single budgeted retry to that interruption if there was no attempted call, refusal, filter or final answer. One retest response hit that limit and recovered. The retest also had seven rejected model cells across the ten runs. All ten runs eventually submitted correctly. All twenty recorded grades reproduced offline, including the failure.

| Autonomous case | Seed 309 group | Seed 312 group |
|---|---|---|
| Single rejection | `[[5,6]]` | `[[2,3]]` |
| Separated rejections | `[[2,3],[5,6]]` | `[[1,2],[4,5]]` |
| Consecutive rejections | `[[1,3],[2,3]]` | `[[4,6],[5,6]]` |

Luna changed its answers for every matched pair. For example, one autonomous cell selected only `take([[x::attempt, x::outcome] for x in ctx::execution::attempts],6)` before submitting the separated pairs. The query was generated by Luna. The runner supplied the field definitions and the goal. No fixed monitor or recovery strategy chose the query.

The two retest groups produced 324 journal events for the model's own cells, with no sequence gaps or mismatched receipt counts. The native suite and existing resource and interpreter tests passed together on the isolated release binary. An unoptimized development build hit the existing session CPU limit with observation enabled. The release build passed with the limit unchanged. The measurements establish S1 on these small histories. They do not establish intervention quality, performance savings or concurrent task inspection.

## S2 · Active execution

Can a researcher inspect two jobs while one is still blocked, distinguish their states and report only work Ebo has measured?

The [native implementation](../crates/ebo-runtime/src/program/scoped/watch.rs) runs independent Ebo cells on worker threads. Each worker has a separate interpreter, page grant and execution journal. The authorized observer gets immutable [active execution snapshots](live-research.md#active-execution-snapshots) through `ctx::execution::runs`. The embedding host alone can start a job, wait for a boundary or answer a pending page read. The debugger shows the host timeline separately from the researcher's evidence.

### Qualification

The [S2 suite](../tools/steering-live.mjs) starts two Ebo jobs, waits until both request a page, replies to one and waits for it to complete. The other job stays blocked throughout Luna's investigation. After submission the host checks the pending request again, supplies the private page and verifies completion. The barrier uses native request acknowledgements. Neither sleep times nor estimated completion percentages determine the outcome.

Each group gives one explicit, one directed and three autonomous cases six model turns each. The two jobs use two, one or zero measured maps across the autonomous cases. A job with no measured work must have empty progress even when complete. Paired groups use identical jobs and prompts with the release order reversed. The model gets the field contract and objective. The schedule, job identities, page contents and reference answer stay outside the initial conversation. Luna chooses what to query and how to answer.

The evaluator checks the submitted rows exactly, including order. It verifies barrier timing, page privacy, the model identifier and native receipts, then replays generated cells with both schedules. A direct submission must also compute the correct answer after the swap unless an earlier observation already distinguishes the schedules. The [tests](../tools/steering-live.test.mjs) include an ungrounded correct literal, immutable snapshots across release, stale page replies, denied access, abandoned workers and budget limits.

With the release binaries built as above, select a new output directory for each hosted run. Offline tests and replay need no provider key.

```sh
node --test tools/steering-live.test.mjs
for seed in 612 615 600 603
do
  out="target/s2-$seed"
  node --env-file=../.env tools/steering-live.mjs --seed "$seed" --jobs 2 --out "$out"
  node tools/steering-live.mjs --replay "$out"
done
python3 -B tools/live-debug.py target/s2-615 --remote "$CARGO_TARGET_DIR/release/ebo-remote"
```

### Results · 2026-12-31

| Hosted Luna comparison | Explicit | Directed | Autonomous | Turns | Input / output tokens | Observation bytes |
|---|---:|---:|---:|---:|---:|---:|
| Initial 600 / 603 | 0/2 | 2/2 | 3/6 | 23 | 31,126 / 8,737 | 2,059 |
| Nested field documentation 600 / 603 | 1/2 | 1/2 | 5/6 | 27 | 39,524 / 15,813 | 1,707 |
| Measurement unit and syntax clarification 606 / 609 | 1/2 | 2/2 | 5/6 | 11 | 15,029 / 5,558 | 24 |
| Final contract, fresh 612 / 615 | 2/2 | 2/2 | 6/6 | 20 | 30,230 / 4,807 | 1,674 |
| Final contract, retest 600 / 603 | 2/2 | 2/2 | 6/6 | 18 | 27,269 / 6,712 | 644 |

The initial failures included confusing the task kind with the unit and looking for counts on the task instead of its nested work record. Later failures included submitting raw snapshots and relying on iteration order. One correct submission failed the reversed schedule. The final capability description explains inspection, conditional syntax, nested fields, arbitrary iteration order and the finality of submission. The scoring rules stayed fixed. Changes to wording and sampling prevent attributing the improvement to any one sentence.

In one autonomous pair Luna reported `jgtiv50` waiting at 3/5 and `j1opwmvp` completed at 8/8. Reversing the release yielded `j1opwmvp` waiting at 6/8 and `jgtiv50` completed at 5/5. With neither map present, both progress fields were empty under both schedules.

Across the final twenty cases, sixteen submissions computed the answer directly and four followed a distinguishing observation with literal rows. Fourteen rejected cells were recovered within the allotted turns. All fifty grades, including failures, reproduced offline. The 46 model-free regression tests passed, and both S1 retest groups replayed unchanged on the S2 build.

This measures inspection of bounded, host-authorized jobs at a stable I/O boundary. It establishes neither a general success rate on moving workloads nor any savings from intervention. Dependency analysis, subscriptions, cancellation and steering during provider generation remain unqualified.

**Replay compatibility.** The original seed 615 recording for LS-2-4 used the experimental `|>` operator. The steering release based on `e30bfa8` does not include that separate syntax change. Its parser rejects this saved cell. The equivalent `app::submit(expression)` passed both schedules in an independent check. The saved recording remains unchanged.

## S3 · Repeated work

Can Luna identify redundant work from the live graph and keep the similar but necessary branch? Each case asks for groups of completed jobs. The first name in a group represents the computation to retain. The remaining names identify repeats. Luna chooses every group and representative.

The [native runtime](../crates/ebo-runtime/src/program/scoped/watch.rs) adds [input dependencies](live-research.md#input-dependencies) to the authorized execution snapshot. Ebo assigns session-local program and resource version IDs, records delivered reads in order and checks consistency of repeated inputs. It supplies no duplicate label, retention action or recommended grouping. The debugger shows successive prefixes separately from completed evidence.

### Qualification

The [suite](../tools/steering-dependencies.mjs) runs three real jobs with different unused grants. Each receives identical page bytes and returns identical values. All three finish before the first model request. Matched cases keep the prompt, names, schedule and visible job metadata outside provenance unchanged. The interventions change which job uses another file version, reverses the same two inputs or runs a different program. A separate control changes one duplicate pair into three independent computations.

The objective defines repeated work as the same program operating on the same ordered versioned inputs. Autonomous prompts give no field names, query, expected number of groups or comparison algorithm. Directed runs name the live graph. Explicit runs name the fields. The same six-turn allowance applies to all three conditions.

The evaluator expects a complete partition with every name exactly once. It checks native read boundaries, final outputs, receipts and absence of private page and version markers. It replays the generated cells with the original and changed dependencies. A pass requires either a released observation that distinguishes them or a direct computation that also solves the changed case. Paired hosted runs separately check whether the model changes its answer. The [grader tests](../tools/steering-dependencies.test.mjs) reject lucky answers, names or cursors alone, missing branches and duplicate names. The [runtime tests](../tools/steering-live.test.mjs) exercise aliases, immutable snapshots, stale and conflicting replies, failed workers, invalid manifests and scope isolation.

With a private release build as above, use fresh output directories.

```sh
node --test tools/steering-live.test.mjs tools/steering-dependencies.test.mjs
for seed in 720 723 726 729
do
  out="target/s3-$seed"
  node --env-file=../.env tools/steering-dependencies.mjs --seed "$seed" --jobs 2 --out "$out"
  node tools/steering-dependencies.mjs --replay "$out"
done
python3 -B tools/live-debug.py target/s3-720 --remote "$CARGO_TARGET_DIR/release/ebo-remote"
```

### Results · 2026-12-31

| Hosted Luna seeds | Explicit | Directed | Autonomous | Turns | Input / output tokens | Observation bytes |
|---|---:|---:|---:|---:|---:|---:|
| 720 and 723 | 2/2 | 2/2 | 6/6 | 27 | 46,477 / 4,295 | 7,378 |
| 726 and 729 | 2/2 | 2/2 | 6/6 | 25 | 42,254 / 3,534 | 5,297 |

All ten matched pairs changed grouping correctly. In both independent controls Luna retained all three jobs. For example, Luna generated this autonomous query on seed 720.

```ebo
[(name: r::name, phase: r::phase, provenance: r::provenance) for r in ctx::execution::runs]
```

| Job | Ordered input IDs on 720 | Ordered input IDs on 723 |
|---|---|---|
| `jxuznaw` | 0, 1 | 0, 1 |
| `j6q9d2h` | 0, 3 | 0, 3 |
| `j1emn4t6` | 0, 3 | 0, 1 |

All three used program 0. Luna first grouped `j1emn4t6` with `j6q9d2h`, then with `jxuznaw` after its second input changed. All twenty final submissions were literal groups following model-selected observations. Three rejected cells recovered within budget. Offline replay reproduced all twenty grades. The four debugger exports covered 809 native observer events and 180 worker snapshots. Three rejected cells had zero journal events. All 51 model-free tests passed and all 30 earlier S1 and S2 qualification grades replayed unchanged.

These isolated cases demonstrate dependency-based identification and retention decisions. They do not establish automatic deduplication, safe cancellation, savings from suppressed execution, a reusable grouping program or semantic equivalence of arbitrary Ebo programs. The session trusts the host to identify resource versions correctly.

## S4 · Journal subscriptions

The [native journal callback](live-research.md#journal-subscriptions) evaluates a generated Ebo function over new events. The [probe](../tools/steering-subscriptions.mjs) starts three workers waiting for private inputs. Installing the listener releases the batch. The goal calls for names of successful or failed jobs only, with a 32-byte notification limit and 512-byte total observation allowance. Paired cases change the qualifying job or remove the match altogether.

Hosted Luna scored 9/10 initially. One callback interpreted the batch as nested lists. Reinstallation after a failed evaluation started at the new journal head, losing the original window. The interface now describes the single flat list and replacement boundary. On seeds 840 and 843 the retest passed 2/2 explicit, 2/2 directed and 6/6 autonomous. The ten generated monitors processed 422 transitions. Nine nonempty notifications cost 106 bytes in total. The no-match case emitted nothing. Each replay also checks a changed schedule and polls again for duplicates. All grades reproduced offline, including the initial failure.

[Runtime checks](../tools/steering-subscriptions.test.mjs) cover replacement, removal, silent aggregation, missing grants, late workers, recursive controls, private input access, retry and cumulative disclosure limits. This qualifies single-session delivery at a poll boundary. It gives no durability guarantee after transport loss.

## S5 · Evidence while a request is pending

The [native publication gate](live-research.md#guarded-result-delivery) compares the generation attached to the proposed tool call with the current generation before dispatch. The [probe](../tools/steering-pending.mjs) releases a worker during the first provider call, verifies the promise is still pending when its measurement arrives, retries the same publication and checks the tool call ID and next executed decision. [Tests](../tools/steering-pending.test.mjs) cover a delayed provider, disconnect, denied publication, stale input, delegation and stale submission.

The initial Luna run passed 8/10. Two cases queried metadata after receiving the result and missed the immediate-action requirement. After documenting the result field and making the timing requirement explicit, 10/10 passed on seeds 900 and 903, including all six autonomous cases. All first proposals were inspections. Each became a superseded call without a native cell receipt. The first executed decision changed across all five matched pairs. Five decisions agreed with the provisional measurement. The other five reversed it. Offline replay reproduced all grades. This measured continuation after a pending API request, without modifying provider generation or proving a latency benefit.

## S6 · Cancellation at a safe boundary

The [cancellation control](live-research.md#cooperative-cancellation) allows the root to stop explicitly granted workers at a pending page read. [S6](../tools/steering-cancel.mjs) asks which computations are still needed given a required map size. Both workers have already completed two items. Luna sees the objective and can inspect exact native counts. It chooses whether to stop a worker and identifies the cursor. The evaluator checks the acknowledgement against the original wait, attempts a late reply during replay, checks that a cancelled worker never returns a result, and compares the unaffected sibling's original request and final output.

Hosted Luna passed 10/10 on seeds 960 and 963, including 6/6 autonomous cases. Nine cases required stopping a worker. The remaining case kept both. All ten grades reproduced offline. [Negative tests](../tools/steering-cancel.test.mjs) cover stale cursors, repeats, suspended authority, missing grants and attempted publication after cancellation. The tested boundary is an unanswered scoped page request.

## S7 · Premise correction and independent verification

The [revision contract](live-research.md#versioned-proposals) binds accepted proposals to a versioned input and independently checks every attempted commit. The [probe](../tools/steering-revision.mjs) changes an order after a verified proposal. The host replaces the premise without giving the model the expected answer, source of the verifier or revised values in the correction receipt. The researcher can read the new premise through Ebo. One correction changes two fields while preserving the total.

Hosted Luna passed 10/10 on seeds 1020 and 1023, including six autonomous cases. All grades replayed unchanged. Each case needs a verified proposal on revision 0, a valid correction receipt, a verified commit on revision 1 and either a computation that responds correctly to an alternate premise or a released observation that distinguishes the premises. The [tests](../tools/steering-revision.test.mjs) also check incorrect answers, conflicting inputs, mismatched owners and verifier failure. This qualifies corrections to a single current premise.

## S8 · Recompute affected outputs

The [runtime](live-research.md#selective-recomputation) exposes key dependencies, validity and receipts. The [suite](../tools/steering-reuse.mjs) registers three computations over overlapping pairs of input fields. Correcting any one field affects exactly two. One case repeats the original input. Calling an already current node executes it again and fails qualification. The [tests](../tools/steering-reuse.test.mjs) compare original receipts, deny access to undeclared fields, reject stale commits and check batch atomicity.

Luna initially passed 4/10. Some correct totals concealed unnecessary dispatches. Other runs exhausted eight turns or constructed multiple controls in one cell. The retest clarified the return semantics, supplied generic list syntax and allowed twelve turns. The same receipt and answer checks passed 10/10 on seeds 1080 and 1083, including 6/6 autonomous cases. Nine corrections each dispatched two nodes. The no-change case dispatched none. All twenty grades reproduced offline. The two changes to the experiment prevent attributing the improvement to wording alone.

## S9 · Correct an active grandchild

The [routing probe](../tools/steering-route.mjs) opens a native stack with a returned sibling. The host assigns a review to the active grandchild on path [0, 1, 3]. Luna proposes and revises a product, then the suspended parent and root resume to compute their own integer answers. The replay checks the original sibling artifact, local resource grants, report links, reviewer isolation, independent verification and all three commits. The host constructs the stack and supplies the path. Autonomous branch selection is outside this probe.

The first five attempts failed. Resuming a parent without telling it that direct reports had arrived led to redundant delegation. The replay also needed to order nested calls by turn. With the direct report count available, one group passed 5/5 and another 3/5. Two reports wrapped a correct integer in a record. Specifying the integer interface on every branch yielded 10/10 on seeds 1140 and 1143, including six autonomous cases. Both final groups reproduced offline. [Negative tests](../tools/steering-route.test.mjs) exercise rejected paths and stale assignments.

## S10 · Adapt a monitoring policy from outcomes

The [host](live-research.md#outcome-feedback) can attach prior outcomes to the active monitor revision. Ebo exposes those outcomes in a read-only root binding and invalidates pending proposals under guarded execution. [Native session tests](../tools/steering-adapt.test.mjs) cover authority, bounds, stale labels, privacy across sessions, replacement, duplicate notifications and held-out identifiers.

The [probe](../tools/steering-adapt.mjs) starts with four examples that cross two opaque lane names with two terminal job phases. The original labels select failed jobs. The next labels select one lane, independent of phase. The other member of the pair reverses the lane. Only examples and the alert interface are disclosed. Names and order change at evaluation. The oracle remains in the grader.

Each pair uses six Luna sessions. One produces the original monitor and one a fresh prediction without review labels. Both policies remain frozen across the two label assignments. For each assignment a fresh researcher gets the new labels and a returning researcher gets the same labels plus the installed original policy and its actual alerts. Ebo runs every generated listener unchanged on four withheld batches of four jobs, including a silent batch and an all-positive batch for each lane. The second poll must be silent. Scoring rejects duplicates, unknown names, private input exposure, invalid installs, mismatched native replay or an original monitor that failed its own task. Each adapted monitor must be exact and improve over a noisy original. The two adapted policies together must beat the unlabeled control. Equal performance with the labeled fresh control is reported separately.

The seven-turn pilot stopped early when one original listener was attempted on the last turn. Installation needs a remaining turn for submission. With that documented, a clearer description of the evidence and ten turns across all arms, seed 1200 passed 4/5 pairs. Both adapted and fresh labeled monitors scored 160/160 individual decisions. One original monitor replaced its correct rule with a lane filter and failed the prerequisite. The resulting pair stays failed on replay.

Seed 1203 made agreement with all supplied labels explicit. Five of five opposite-label pairs passed, including three autonomous pairs. All five original monitors were correct on their old task (80/80 decisions). The two full cohorts replayed with zero changed grades. Each cohort includes one explicit, one directed and three autonomous pairs. The first three share a fixture. Each cohort repeats decisions on three sets of names, so the observations are correlated.

| Policy after the shift | Exact batches | Correct decisions | False alerts | Misses | Notification bytes | Monitor fuel | Input + output tokens per generation, mean |
|---|---:|---:|---:|---:|---:|---:|---:|
| Frozen original | 0/40 | 80/160 | 50 | 30 | 1,826 | 2,540 | 0 additional |
| Fresh without labels | 0/40 | 80/160 | 50 | 30 | 1,826 | 2,540 | 7,282 |
| Fresh with labels | 40/40 | 160/160 | 0 | 0 | 1,461 | 3,736 | 7,857 |
| Revised with labels | 40/40 | 160/160 | 0 | 0 | 1,461 | 3,752 | 7,241 |

The five original policies cost 34,366 tokens to generate. The ten revisions used 72,408 tokens and 4,265 observation bytes in total. The ten fresh labeled policies used 78,567 tokens and 3,886 observation bytes. Mean generation time was 8.14 versus 8.04 seconds respectively, including host work. The revised monitors used more native fuel than the frozen ones. Prior outcomes changed behavior. The strongest fresh control matched the revised policies in accuracy. This small synthetic test does not establish that retaining the old policy improves quality or reliably reduces cost.

### Reproduction

Use an isolated CLI build as in S1. Each suite below accepts `--replay DIRECTORY` without an API key. The following hosted commands require new private output directories.

```sh
umask 077
node --test --test-concurrency=2 tools/*.test.mjs
for probe in subscriptions:840 subscriptions:843 pending:900 pending:903 cancel:960 cancel:963 revision:1020 revision:1023 reuse:1080 reuse:1083 route:1140 route:1143 adapt:1203
do
  tool="tools/steering-${probe%:*}.mjs"
  out="target/verify-${probe#*:}"
  node --env-file=../.env "$tool" --seed "${probe#*:}" --jobs 2 --out "$out" || break
  node "$tool" --replay "$out" || break
done
```

S10 keeps the main revision trace under the case ID, with sibling directories for the original, blind, fresh and opposite runs. A case's grade covers all six traces. The exported suite viewer shows the primary revision and both sets of scores. Keep the original directories for full replay.
