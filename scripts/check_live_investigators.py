"""Independently replay the four synthetic investigator owners from a JSONL trace."""

import json
import sys
from copy import deepcopy
from dataclasses import dataclass, field
from pathlib import Path

STAGES = ("decodeMessage", "classifyMessage", "handle")
CACHE = {"a": "miss", "b": "hit", "c": "miss", "d": "unknown"}
SOURCE = {"a": "present", "c": "absent"}
ANSWERS = {"hit": "stale-index", "present": "cold-cache", "absent": "missing-source"}


def expect(row, **fields):
    if not isinstance(row, dict):
        raise ValueError(f"Expected an object, got {row!r}")
    for key, value in fields.items():
        if key not in row or type(row[key]) is not type(value) or row[key] != value:
            raise ValueError(f"Expected {key}={value!r}, got {row.get(key, '<missing>')!r}")


@dataclass
class Owner:
    scope: str
    revision: int = 0
    pending: str = ""
    history: list = field(default_factory=list)
    findings: int = 0
    refusals: int = 0
    last: dict = None

    def commit(self, row):
        self.revision += 1
        receipt = f"urn:msg:{self.revision}"
        action = self.pending or "prediction-failure"
        if not self.pending:
            self.history.clear()
            value = "lookup-missed"
            self.pending = "cache"
        else:
            value = (CACHE if action == "cache" else SOURCE)[self.scope]
            # Message IDs are intentionally shared across scopes. The investigation
            # clock starts at the failure revision, one behind the probe's message.
            self.history.append(dict(
                id=receipt, scope=self.scope, revision=self.revision - 1,
                kind="observation", index=int(action == "source"), actionId=action, value=value,
            ))
            self.pending = "source" if value == "miss" else ""
        expect(row, revision=self.revision, id=receipt, action=action, value=value)
        answer = ANSWERS.get(value, "")
        status = "experiment"
        if answer:
            status = "consensus"
            self.findings += 1
            self.last = {"scope": self.scope, "answer": answer}
        elif not self.pending:
            status = "outside-model"
            self.refusals += 1
        output = row.get("output")
        expect(output, scope=self.scope, findings=self.findings, lastFinding=self.last)
        decision = output.get("decision")
        spent = (0, 1, 4)[len(self.history)]
        expect(decision, status=status, actionId=self.pending, answer=answer,
               spent=spent, remaining=4 - spent)
        expect(row, packet=f"urn:decision:{self.scope}:{self.revision}",
               status_iri=f"urn:status:{status}", previous=self.revision - 1,
               published=self.revision)
        steps = decision.get("steps")
        if not isinstance(steps, list) or len(steps) != len(self.history):
            raise ValueError("Unexpected number of investigation steps")
        for step, observation in zip(steps, self.history):
            expect(step, action=observation["actionId"], cost=(1, 3)[observation["index"]])
            expect(step.get("observation"), **observation)


def replay(rows):
    owners = {key: Owner(key) for key in "abcd"}
    times = {stage: [] for stage in STAGES}
    gaps = dict.fromkeys(owners, 0)
    last_step = {}
    events = iter(rows)
    callbacks = 0
    acknowledged = dict.fromkeys(owners, 0)
    max_bytes = 0
    peak = 0

    def acknowledge(key):
        expected = acknowledged[key] + 1
        expect(next(events, None), kind="ack", owner=key, revision=expected)
        if expected != owners[key].revision:
            raise ValueError("Acknowledgement without a pending decision")
        acknowledged[key] = expected

    for turn in range(12):
        eligible = "ab" + ("c" if turn == 0 or turn >= 4 else "") + (
            "d" if turn == 0 or 6 <= turn <= 8 else ""
        )
        # Never charge service during suspension to a resumed owner.
        last_step = {k: v for k, v in last_step.items() if k in eligible}
        for stage in STAGES:
            for key in eligible:
                try:
                    if owners[key].revision != acknowledged[key]:
                        raise ValueError("Stage ran without consumer credit")
                    event = next(events, None)
                    expect(event, kind="step", round=turn, stage=stage, owner=key)
                    elapsed = event.get("elapsed_ns")
                    if type(elapsed) is not int or elapsed < 0:
                        raise ValueError("Expected nonnegative integer elapsed_ns")
                    times[stage].append(elapsed)
                    if key in last_step:
                        gaps[key] = max(gaps[key], callbacks - last_step[key] - 1)
                    last_step[key] = callbacks
                    callbacks += 1
                    if stage == "handle":
                        commit = next(events, None)
                        expect(commit, kind="commit", round=turn, owner=key)
                        owners[key].commit(commit)
                        size = commit.get("bytes")
                        if type(size) is not int or not 0 < size <= 4096:
                            raise ValueError("Result batch exceeded the native budget")
                        max_bytes = max(max_bytes, size)
                        peak = max(peak, owners[key].revision - acknowledged[key])
                        if turn and (turn, key) != (8, "d"):
                            acknowledge(key)
                except ValueError as error:
                    raise ValueError(f"Round {turn}, {stage}, owner {key}: {error}") from error
        if turn == 0:
            acknowledge("a")
            acknowledge("b")
            expect(next(events, None), kind="isolation", foreign_attempts=12,
                   swapped_replies=2, aborted_edits=2)
        elif turn == 3:
            acknowledge("c")
        elif turn == 5:
            acknowledge("d")
            expect(next(events, None), kind="retry", owner="d", revision=1, stale_rejected=True)
        elif turn == 8:
            expect(next(events, None), kind="cancel", owner="d", committed=owners["d"].revision,
                   acknowledged=acknowledged["d"], late_rejected=True)
    for key, owner in owners.items():
        expect(next(events, None), kind="serial", owner=key, revisions=owner.revision)
    if next(events, None) is not None:
        raise ValueError("Unexpected trailing service or commit")
    return {
        "steps": callbacks, "commits": sum(o.revision for o in owners.values()),
        "acks": sum(acknowledged.values()), "max_batch_bytes": max_bytes, "peak_per_owner": peak,
        "max_intervening_callbacks": max(gaps.values()),
        "owners": {
            key: dict(commits=o.revision, acknowledged=acknowledged[key],
                      findings=o.findings, refusals=o.refusals,
                      max_intervening_callbacks=gaps[key])
            for key, o in owners.items()
        },
        "stage_ns": {
            stage: dict(count=len(ns), total=sum(ns), max=max(ns)) for stage, ns in times.items()
        },
    }


def negative_controls(rows):
    # Change just one property of a successful trace per control.
    index = next(i for i, e in enumerate(rows) if e["kind"] == "commit" and e["action"] == "source")

    def corrupt(name):
        altered = deepcopy(rows)
        decision = altered[index]["output"]["decision"]
        steps = decision["steps"]
        if name == "scope_leak":
            steps[0]["observation"]["scope"] = "b"
        elif name == "missing_service":
            del altered[0]
        elif name == "duplicate_commit":
            altered.insert(index, altered[index])
        elif name == "wrong_goal":
            decision["answer"] = "stale-index"
        elif name == "reused_receipt":
            steps[1]["observation"]["id"] = steps[0]["observation"]["id"]
        elif name == "reordered_service":
            altered[0], altered[1] = altered[1], altered[0]
        elif name == "invalid_time":
            altered[0]["elapsed_ns"] = -1
        elif name == "foreign_ack":
            next(e for e in altered if e["kind"] == "ack")["owner"] = "c"
        elif name == "wrong_packet":
            altered[index]["packet"] = "urn:decision:d:3"
        elif name == "over_budget":
            altered[index]["bytes"] = 4097
        elif name == "late_settlement":
            next(e for e in altered if e["kind"] == "cancel")["acknowledged"] = 4
        elif name == "stale_worker":
            next(e for e in altered if e["kind"] == "retry")["stale_rejected"] = False
        elif name == "truncated":
            altered.pop()
        return altered

    names = ["scope_leak", "missing_service", "duplicate_commit", "wrong_goal",
             "reused_receipt", "reordered_service", "invalid_time", "foreign_ack",
             "wrong_packet", "over_budget", "late_settlement", "stale_worker", "truncated"]
    for name in names:
        try:
            replay(corrupt(name))
        except ValueError:
            continue
        raise ValueError(f"Verifier accepted control {name}")
    return names


def check(path):
    rows = []
    with path.open(encoding="utf-8") as stream:
        for line_no, line in enumerate(stream, 1):
            event = json.loads(line)
            if not isinstance(event, dict) or not isinstance(event.get("kind"), str):
                raise ValueError(f"Missing event kind at line {line_no}")
            rows.append(event)
    result = replay(rows)
    result["negative_controls_rejected"] = negative_controls(rows)
    return result


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit("Usage: python3 -B scripts/check_live_investigators.py TRACE.jsonl")
    try:
        print(json.dumps(check(Path(sys.argv[1])), sort_keys=True))
    except (ValueError, OSError) as exc:
        raise SystemExit(f"Trace rejected: {exc}") from exc
