"""M11. Check every directed one-assertion edit of a bounded review fixture."""

import argparse
import json
import shutil
import subprocess
from collections import Counter, defaultdict
from dataclasses import dataclass
from pathlib import Path
from tempfile import TemporaryDirectory

from conformance.check_review import EXAMPLES, FACTS, GRAPHS, LOGIC, X, sparql
from conformance.model import TYPE, Context

Q, BO, ELI = (X + s for s in ("q", "bo", "eli"))
AUTHOR, EMPLOYER, TOPIC = (X + s for s in ("author", "employer", "topic"))
BITS = (
    GRAPHS,
    LOGIC,
    (X + "b2", TOPIC, X + "graphs"),
    (X + "b2", TOPIC, X + "logic"),
    (BO, EMPLOYER, X + "lab"),
    (BO, TYPE, X + "Fellow"),
    (Q, AUTHOR, BO),
    (BO, EMPLOYER, X + "west"),
)
START = sum(1 << i for i, t in enumerate(BITS) if t in FACTS)
FIXED = set(FACTS) - set(BITS)
HEADER = f""":: = <{X}>.
policy = import("./queries/shortlist.ebo").
allowed = policy::eligible(q, 2).
features = pattern(?r, ?t) {{ ?w {{ author ?r; topic ?t }}. }}.
show(p, f) = rankCards(cards(p, q), f, [graphs, logic]).
"""


@dataclass
class Reference:
    admitted: set[str]
    groups: dict[str, set[str]]
    reason: str
    blocker: str | None
    conflicts: set[tuple[str, str]]
    scores: dict[str, int]
    features: dict[str, list[int]]


def reference(mask: int) -> Reference:
    facts = FIXED | {t for bit, t in enumerate(BITS) if mask & (1 << bit)}
    works = defaultdict(lambda: defaultdict(set))
    for person, paper, topic in sparql(Context(tuple(facts), "subclass")):
        works[person][paper].add(topic)
    authors = {o for s, p, o in facts if s == Q and p == AUTHOR}
    jobs = defaultdict(set)
    for s, p, o in facts:
        if p == EMPLOYER:
            jobs[s].add(o)
    blocked = set().union(*(jobs[a] for a in authors))
    admitted = {
        r for r in works if len(works[r]) >= 2 and r not in authors and not jobs[r] & blocked
    }
    # The fixed schema has one subclass edge. The order of checks here is
    # observable through the selected failure, even when membership agrees.
    blocker = None
    if (BO, TYPE, X + "Fellow") not in facts:
        reason = "missing_positive_evidence"
    elif len(works[BO]) < 2:
        reason = "insufficient_count"
    elif jobs[BO] & blocked or BO in authors:
        reason = "excluded"
        blocker = "colleague" if jobs[BO] & blocked else "authorOf"
    else:
        reason = "present"
    scores = {}
    features = {}
    for person in admitted:
        authored = {s for s, p, o in facts if p == AUTHOR and o == person}
        features[person] = [
            sum((w, TOPIC, X + topic) in facts for w in authored) for topic in ("graphs", "logic")
        ]
        scores[person] = features[person][0] - features[person][1]
    conflicts = {(a, org) for a in authors for org in jobs[a] & jobs[BO]}
    return Reference(admitted, dict(works[BO]), reason, blocker, conflicts, scores, features)


def patch(view: str, before: int, after: int) -> str:
    for op, changed in (("remove", before & ~after), ("add", after & ~before)):
        if changed:
            body = " ".join(
                f"<{s}> <{p}> <{o}>." for i, (s, p, o) in enumerate(BITS) if changed & (1 << i)
            )
            view = f"{op}({view}, graph {{ {body} }})"
    return view


def source(mask: int, missing: set[str]) -> str:
    complete = ", ".join(f"<{p}>" for p in sorted({AUTHOR, EMPLOYER} - missing))
    lines = [
        HEADER,
        (
            's = snapshot(load("./review.ttl"), infer: subclass, incremental: true, '
            f"complete: [{complete}])."
        ),
        f"base = {patch('s', START, mask)}.",
        "w = watch(base, allowed).",
        "f = watch(base, features).",
    ]
    if missing:
        return "\n".join([*lines, "report = [w, whyNot(w,r:bo), verifyWatch(w)]."])
    frames = ["[w, why(w,r:bo), show(w,f), verifyWatch(w), verifyWatch(f)]"]
    for bit in range(len(BITS)):
        lines.extend(
            (
                f"s{bit} = {patch('base', mask, mask ^ (1 << bit))}.",
                f"w{bit} = advance(w, s{bit}).",
                f"f{bit} = advance(f, s{bit}).",
            )
        )
        frames.append(
            f"[w{bit}, whyNot(w{bit},r:bo), show(w{bit},f{bit}), "
            f"verifyWatch(w{bit}), verifyWatch(f{bit})]"
        )
    return "\n".join([*lines, "report = [" + ",".join(frames) + "]."])


def run(binary: Path, path: Path, mask: int, missing: set[str]):
    path.write_text(source(mask, missing), encoding="utf-8")
    args = ["--live-ranker", EXAMPLES / "ui/ranker.json", "--checked"] if not missing else []
    out = subprocess.run(
        [binary, "run", "--json", "--select", "report", *args, path],
        text=True,
        capture_output=True,
        check=False,
        timeout=60,
    )
    # Eli is always otherwise eligible. Incomplete closure prevents publishing
    # the roster even when the selected explanation for Bo is decisive.
    assert out.returncode == int(bool(missing)), (mask, missing, out.stderr)
    assert not missing or "[P004]" in out.stderr
    return json.loads(out.stdout)["values"]["report"]


def check_proof(why, ref, missing):
    assert why["selected"] == [BO]
    expected = ref.reason
    if missing and expected == "present":
        expected = "incomplete"
    assert why["present"] == (expected == "present")
    if expected == "present":
        assert why["reason"] is None
        (steps,) = why["witnesses"]
        assert [s["pattern"] for s in steps if s["kind"] == "absent"] == ["colleague", "authorOf"]
        (count,) = [s for s in steps if s["kind"] == "atLeast"]
    else:
        count = why["reason"]
        assert count["kind"] == expected, (ref, count["kind"])
        if expected == "excluded":
            assert count["pattern"] == ref.blocker and count["witnesses"]
            if ref.blocker == "colleague":
                pairs = [
                    (step["bindings"]["?a"], step["bindings"]["?org"])
                    for proof in count["witnesses"]
                    for step in proof
                ]
                assert set(pairs) == ref.conflicts and len(pairs) == len(ref.conflicts)
            else:
                assert len(count["witnesses"]) == 1
                assert count["witnesses"][0][0]["bindings"]["?r"] == BO
        elif expected == "incomplete":
            assert set(count["missing"]) == missing
        if expected != "insufficient_count":
            return expected
    assert count["required"] == 2 and count["count"] == len(ref.groups)
    actual = {}
    for group in count["groups"]:
        actual[group["value"]] = {
            s["bindings"]["?t"]
            for proof in group["witnesses"]
            for s in proof
            if "?t" in s["bindings"]
        }
        assert len(group["witnesses"]) == len(actual[group["value"]])
    assert actual == ref.groups
    return expected


def selected_refusal(r: Reference):
    if r.reason == "insufficient_count":
        return r.reason, r.groups
    if r.blocker == "colleague":
        return r.blocker, r.conflicts
    return r.blocker or r.reason


def members(keys):
    return {r for (r,) in keys}


def check_history(binary: Path, refs: list[Reference]):
    def ui(*args):
        return json.loads(subprocess.check_output([binary, "app", "ui", *args], timeout=60))

    file = EXAMPLES / "ui/live.ebo"
    model = EXAMPLES / "ui/ranker.json"
    replay = ui("replay", file, "history", "--live-ranker", model, Q, BO)["frames"]
    assert len(replay) == 6
    states = [START, START & ~2, START & ~3, START, START | 16, START]
    previous = {}
    for i, (f, mask) in enumerate(zip(replay, states, strict=True)):
        ref = refs[mask]
        contents = f["display"]
        render = contents["render"]
        assert f["verified"]
        assert f["rankerInput"]["snapshot"] == render["base"]
        assert f["rankerInput"]["axes"] == [sorted(ref.admitted), [X + "graphs", X + "logic"]]
        assert f["rankerInput"]["values"] == [ref.features[r] for r in sorted(ref.admitted)]
        evaluated = sum(previous.get(r) != v for r, v in ref.features.items())
        assert f["rankWork"] == {"evaluated": evaluated, "reused": len(ref.features) - evaluated}
        previous = ref.features
        assert f["maintenance"]["evaluated"] == (1 if i else 5)
        assert f["maintenance"]["reused"] == (4 if i else 0)
        assert f["features"]["reusedDelta"] == bool(i)
        for name in ("focus", "selected"):
            assert contents["state"][name] == ([Q, BO] if i < 2 else None)
        assert [(row["key"], row["score"]) for row in render["items"]] == [
            ([Q, r], ref.scores[r]) for r in sorted(ref.admitted, key=lambda r: (-ref.scores[r], r))
        ]
    args = ["trace", EXAMPLES / "review.ttl", file, "allowed", EXAMPLES / "ui/live-trace.json"]
    grants = [x for k in ("first", "second", "third", "fourth") for x in ("--permit", k)]
    scored = ui(*args, "--features", "features", "--live-ranker", model, *grants)
    plain = ui(*args, *grants)
    assert scored["head"] == plain["head"] and scored["sequence"] == 5
    assert len(scored["steps"]) == 26 and len(scored["revisions"]) == 6
    for a, b in zip(scored["steps"], plain["steps"], strict=True):
        assert a["event"] == b["event"] and a["verified"] and b["verified"]
        seq = a["sequence"]
        ref = refs[states[min(seq, 4)]]
        assert a["display"]["state"] == b["display"]["state"]
        assert a["display"]["render"]["base"] == scored["revisions"][seq]["revision"]
        assert {
            row["key"][1]: row["score"] for row in a["display"]["render"]["items"]
        } == ref.scores
    deliveries = [
        s["event"]["result"] for s in scored["steps"] if s["event"]["status"] == "delivered"
    ]
    assert [d["status"] for d in deliveries] == ["refused"] * 3 + ["committed"] * 2
    assert deliveries[3] == deliveries[4]
    assert all(
        why in d["reason"]
        for why, d in zip(("still eligible", "found 1", "colleague"), deliveries[:3], strict=True)
    )


def compare(binary: Path, folder: Path):
    for name in ("review.ttl", "ebo.json", "queries/library.ebo", "queries/shortlist.ebo"):
        (folder / name).parent.mkdir(exist_ok=True)
        shutil.copyfile(EXAMPLES / name, folder / name)
    path = folder / "live.ebo"
    refs = [reference(i) for i in range(1 << len(BITS))]
    check_history(binary, refs)
    totals = Counter()
    for mask, before in enumerate(refs):
        frames = run(binary, path, mask, set())
        assert len(frames) == len(BITS) + 1
        for index, (watch, why, cards, verified, features_ok) in enumerate(frames):
            after = refs[mask ^ (1 << (index - 1))] if index else before
            assert verified and features_ok
            plan = watch["maintenance"]
            assert plan["strategy"] == "partitioned" and plan["partition"] == ["?r"]
            assert plan["inputs"] == 4 and plan["fallback"] is None
            assert members(watch["keys"]) == after.admitted
            assert not watch["incomplete"] and not watch["unproven"]
            kind = check_proof(why, after, set())
            assert [(c["key"], c["score"]) for c in cards["items"]] == [
                ([Q, r], after.scores[r])
                for r in sorted(after.scores, key=lambda r: (-after.scores[r], r))
            ]
            if not index:
                totals[kind] += 1
                continue
            assert members(watch["added"]) == after.admitted - before.admitted
            assert members(watch["removed"]) == before.admitted - after.admitted
            common = after.admitted & before.admitted
            changed = {BO} if BO in common and before.groups != after.groups else set()
            assert members(watch["evidenceChanged"]) == changed
            if before.admitted == after.admitted and BO not in common:
                refusal = selected_refusal(before) != selected_refusal(after)
                assert (BO in members(watch["reasonChanged"])) == refusal, (
                    mask,
                    index,
                    selected_refusal(before),
                    selected_refusal(after),
                    watch["reasonChanged"],
                )
                totals["changed rejection"] += refusal
                totals["changed failure category"] += before.reason != after.reason
            totals["changed evidence"] += len(changed)
            totals["changed roster"] += before.admitted != after.admitted
            totals["moves"] += 1
        for missing in ({AUTHOR}, {EMPLOYER}, {AUTHOR, EMPLOYER}):
            watch, why, verified = run(binary, path, mask, missing)
            assert verified and watch["incomplete"] and watch["keys"] == []
            totals[check_proof(why, before, missing)] += 1
    assert totals["moves"] == 2048 and totals["changed evidence"] == 48
    assert totals["changed roster"] == 156 and totals["incomplete"] == 54
    assert totals["changed failure category"] == 348
    assert totals["changed rejection"] == 576
    print(
        f"{len(refs)} SPARQL graphs, {len(refs) * 4} completeness cases, {totals['moves']} directed edits"
    )
    print(dict(totals))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    if not __debug__:
        parser.error("assertions must be enabled")
    with TemporaryDirectory() as directory:
        compare(parser.parse_args().binary.resolve(), Path(directory))
