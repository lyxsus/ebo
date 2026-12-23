# Shared investigation substrate — G33 development qualification

This directory is a small, native Ebo implementation of a shared finite
investigation loop. It is not the full G33 research gate, a universal
investigator, a neural acquisition system, or an official ARC-AGI score.
The formal protocol is the separate G33 design record. The public smoke
fixtures and adapter cases here are **development**, not independent sealed
confirmation data.

## Contract

`engine.ebo::investigate(TaskSpec, history)` replays every committed
observation from the original immutable finite hypothesis catalog. It
filters predictions refuted by evidence, tracks an operational conjecture
tier, expands deferred hypotheses when warranted, derives the legal frontier,
plans, and returns an experiment proposal or a terminal disposition. A
controller never receives the actual hidden world or future observations.
The catalog is explicitly finite and supplied by the task, so discovering
unknown grammars or synthesizing genuinely new world hypotheses is not
implemented here. A tier expansion **revises which provided conjectures are
considered**, not the catalog itself. The planner always considers all
compatible conjectures, including deferred ones; a convenient low-tier
consensus is not sufficient to commit.

Wire records:

```text
TaskSpec = { scope, revision, budget, maxActions, allowRisk,
             actions: [{ id, cost, requires: [action index] }],
             hypotheses: [{ id, tier, answer, predictions: [observation string] }] }
Observation = { id, scope, revision, index, actionId,
                kind: "observation", value, source?: provenance }
```

The exact policy is the same function for all three adapters. With uniform
finite hypotheses, it recursively partitions the current compatible set by
possible outcomes of every unused affordable legal action. At each node:

```text
StopLoss = 100 × count(wrong commitments)       # risk-mode only
         = 0 if unanimous, else 100 × count(worlds)  # safe refusal mode
ActionLoss = actionCost × count(worlds) + sum(optimal child loss)
OptimalLoss = min(StopLoss, all legal ActionLoss)
```

Costs are integral hundredths of unit wrong-decision loss, not actual money.
The returned expected loss is a rational numerator and denominator, excluding
already-paid cost; denominator 100 × compatible worlds. When there are no
compatible worlds the task is explicitly outside the model, so this ratio is
not a defined expected loss. Unlocking actions can be selected even when
immediate information about the target is zero. STOP wins exact ties against
an experiment; equal-value experiments use supplied action order. Renaming
opaque IDs does not affect values. When several actions are genuinely tied,
permuting presentation can select a different equally optimal action.
`allowRisk:false` never emits a nonunanimous answer (unresolved/refusal
carries a full unit loss), while `allowRisk:true` explicitly permits a
minimum expected wrong-answer decision. This is finite exact planning, not
an optimality theorem for an arbitrary or stochastic real world.

The host dispatches only the returned action and supplies its actual result.
Ebo derives cost from the catalog (not from a caller-provided price), checks
scope and task revision, action identity and causal order, observation kind,
receipt ID uniqueness and horizon. It rejects receipt replay, stale or wrong
scope, predicted rather than observed inputs, wrong action, and unaffordable
attempts. This is structural replay validation, not cryptographic signing or
external authorization. The host remains responsible for authentic provenance,
actual action dispatch, effect deduplication and resource control. A declined
or uninterpretable observation is a closed-model mismatch in this narrow
wire contract; richer typed decline/error, capability revocation, concurrency,
real effect authority, probability learning, and runtime-native generic
adapter dispatch remain separate work. No external writes are permitted by the
prototype.

`graph.ebo::evidenceGraph` projects the same replay into inert, shape-checked
RDF `TaskSpec`, `Capability`, `Hypothesis`, `Observation`, and `Decision`
resources linked by task and capability IRIs. `graphReceipt` independently
checks graph identities and counts. Some response/prerequisite/source fields
are JSON literals; not every nested wire record is individually RDF-native.

## Offline reproduction

From the repo root with release CLI already built:

```sh
EBO=target/release/ebo
$EBO check integration/rca/investigation/engine.ebo
$EBO check integration/rca/investigation/graph.ebo
python3 integration/rca/investigation/adapters.py \
    --ebo "$EBO" --output /tmp/g33-synthetic.json
python3 integration/rca/investigation/verify_graphs.py \
    --ebo "$EBO" --engine integration/rca/investigation/graph.ebo \
    --traces /tmp/g33-synthetic.json
```

The synthetic adapters depend only on the Python standard library.
`verify_public.py` provides the separate exact public-fixture oracle;
`verify_receipts.py` contains independent admission checks. Use their
`--help` to run them on the same `engine.ebo` and CLI.

### Actual public ARC3 interactions

Provide local offline toolkit game directories, already downloaded using
the [official ARC-AGI toolkit](https://docs.arcprize.org/tools/ARC-AGI-Toolkit/local-vs-online).
The complete 25 public versioned game IDs are in `arc-public-games.json`
(three cohorts). The accompanying `arc-cohort-{0,1,2}.sha256` record the game artifact hashes
from the original local SDK cache (verify relative to a directory containing
`games/`, e.g. `shasum -a 256 -c /path/to/arc-cohort-0.sha256`).
The runner accepts one JSON list per game directory; to
recreate the cohort list files from this manifest:

```sh
python3 - <<'PY'
import json
from pathlib import Path
cohorts=json.loads(Path('integration/rca/investigation/arc-public-games.json').read_text())
for i, ids in enumerate(cohorts):
    Path(f'/tmp/g33-cohort-{i}.json').write_text(json.dumps(ids))
PY
python3.12 -m venv /tmp/g33-arc-venv
/tmp/g33-arc-venv/bin/python -m pip install \
    -r integration/rca/investigation/requirements-arc.txt
/tmp/g33-arc-venv/bin/python integration/rca/investigation/adapters.py \
    --ebo "$EBO" --arc-only \
    --games-root /path/to/public-games/cohort0 --games-list /tmp/g33-cohort-0.json \
    --games-root /path/to/public-games/cohort1 --games-list /tmp/g33-cohort-1.json \
    --games-root /path/to/public-games/cohort2 --games-list /tmp/g33-cohort-2.json \
    --output /tmp/g33-arc.json
```

Only toolkit observations are used. Seed 11 and 12, initial raster, up to
four simple public non-reset actions in canonical order. Each investigative
probe runs exactly one action from a fresh independently reset initial
state; hashes establish the same starting raster. Target: the first
canonical action that changes at least one visible pixel, or `none`. Every
binary action-effect profile is a hypothesis, generated before observing any
outcome. After Ebo stops, an independent scoring dispatch executes every
admitted action from another reset of the same game/seed, establishes the
actual answer and checks the previous observations. These extra scoring
probes are not available to the controller and are reported separately.
Games with no simple action are excluded with explicit reason. This is an
observable, reset-local causal query, **not a game solution**, hidden goal
inference, random seed generalization, policy superiority or benchmark
score. The repeated seeds may produce identical initial screens.

### Synthetic document and UX scopes

* Document: enumerate 32 combinations of source layout, threshold, access
  condition, inclusivity, and irrelevant retention. The host reads text
  from only the authorized source and uses a known deterministic field
  parser. The inferred rule is independently executed over 14 input
  combinations, not just compared as a cached text answer. The controller
  chooses source order and avoids irrelevant retention. Add no-budget and
  unsupported-format refusals. This is a typed Apprentice-like acquisition
  example, not neural OCR or actual Apprentice training.
* UX: enumerate eight private mock participant goals (format, audience,
  irrelevant device), answer only the chosen question, and verify the
  resulting intent. Also exercise decline and a fresh goal revision that
  rejects stale observations. No real user or UI request is made, no
  publication or external actions occur; this is not a human usability
  evaluation.

`summary.json` records the measured development results, policy and trace
hashes. Full traces are reproducible with the commands above and include
actual selected actions, evidence source/hash, candidate sets, exact
values and stop decision. The public fixture comparator provides a
separate implementation of backward induction; domain scorers execute
independent world/action functions after the controller stops. All source
catalogs remain supplied models, not learned generalizations; next research
stage requires independently authored adapters and genuinely unseen models.
