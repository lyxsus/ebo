"""Compare M9 interactive outputs to independent graph and event models."""

import argparse
import json
import shutil
import subprocess
from collections import defaultdict
from pathlib import Path
from tempfile import TemporaryDirectory

from conformance.check_review import BO, EXAMPLES, FACTS, FELLOW, GRAPHS, LOGIC, X, sparql
from conformance.model import Context

UI = EXAMPLES / "ui"
Q = X + "q"
ELI = X + "eli"


def compare(binary: Path, folder: Path) -> None:
    def read(*args):
        return json.loads(subprocess.check_output([binary, *args], cwd=folder, timeout=60))

    def projection(facts):
        works = defaultdict(set)
        for reviewer, work, topic in sparql(Context(tuple(facts), "subclass")):
            works[reviewer, work].add(topic)
        return dict(works)

    def eligible(facts, works):
        authors = {o for s, p, o in facts if s == Q and p == X + "author"}
        blocked = {o for s, p, o in facts if p == X + "employer" and s in authors}
        people = {s for s, _ in works}
        return sorted(
            r
            for r in people
            if r not in authors
            and sum(s == r for s, _ in works) >= 2
            and not any((r, X + "employer", b) in facts for b in blocked)
        )

    # Walk a six-bit cube, changing exactly one fact at a time. Return to the
    # original graph after reaching the last corner. No fixed expected frames.
    bits = [
        LOGIC,
        GRAPHS,
        (X + "b2", X + "topic", X + "logic"),
        (Q, X + "optedIn", ELI),
        FELLOW,
        (Q, X + "topic", X + "logic"),
    ]
    shutil.copytree(EXAMPLES / "queries", folder / "queries")
    shutil.copyfile(EXAMPLES / "review.ttl", folder / "review.ttl")
    src = [
        ":: = <" + X + ">.",
        'lib=import("./queries/library.ebo").',
        'policy=import("./queries/shortlist.ebo").',
        's0=snapshot(load("./review.ttl"),infer:subclass,complete:[author,employer],incremental:true).',
        "w0=watch(s0,lib::works(q),by:?r).",
        "allowed=policy::eligible(q,2).",
    ]
    states = []
    previous = 0
    for i, mask in enumerate([k ^ (k >> 1) for k in range(64)] + [0]):
        if i:
            change = previous ^ mask
            assert change.bit_count() == 1
            edge = " ".join(f"<{iri}>" for iri in bits[change.bit_length() - 1])
            op = "remove" if change & mask else "add"
            src.extend(
                [f"s{i}={op}(s{i - 1},graph {{ {edge}. }}).", f"w{i}=advance(w{i - 1},s{i})."]
            )
        previous = mask
        facts = set(FACTS) - {t for j, t in enumerate(bits) if mask >> j & 1}
        works = projection(facts)
        states.append((works, eligible(facts, works)))
    src.append("live=[" + ",".join(f"w{i}" for i in range(len(states))) + "].")
    src.append(
        "reviewers=[" + ",".join(f"cards(s{i},allowed,q)" for i in range(len(states))) + "]."
    )
    file = folder / "history.ebo"
    file.write_text("\n".join(src))
    for name, selected in [("live", BO), ("reviewers", (Q, ELI))]:
        history = read("app", "ui", "replay", file, name, *selected)["frames"]
        prior = {}
        handles = {}
        active = True
        for (works, pool), frame in zip(states, history, strict=True):
            expected = works if name == "live" else {(Q, r): None for r in pool}
            display = frame["display"]
            items = display["render"]["items"]
            assert frame["verified"]
            assert [tuple(v["key"]) for v in items] == sorted(expected)
            diff = frame["changes"]
            assert set(map(tuple, diff["added"])) == expected.keys() - prior.keys()
            assert set(map(tuple, diff["removed"])) == prior.keys() - expected.keys()
            both = expected.keys() & prior.keys()
            now = {tuple(h["key"]): h["handle"] for h in display["handles"]}
            assert set(now) == set(expected) and len(set(now.values())) == len(now)
            assert all(now[k] == handles[k] for k in both)
            if name == "live":
                assert {tuple(v["key"]): v["witnesses"] for v in items} == {
                    k: len(v) for k, v in works.items()
                }
                assert set(map(tuple, diff["evidenceChanged"])) == {
                    k for k in both if expected[k] != prior[k]
                }
            active = active and selected in expected
            assert (
                display["state"]["focus"]
                == display["state"]["selected"]
                == (list(selected) if active else None)
            )
            handles = now
            prior = expected
    print("130 watch and policy frames matched fresh SPARQL and set operations on 65 revisions.")

    model = UI / "ranker.json"
    ranked = read("app", "ui", "replay", UI / "assignment.ebo", "history", "--model", model, Q, ELI)[
        "frames"
    ]
    a, b = [f["display"]["render"] for f in ranked]
    assert [(v["key"], v["score"]) for v in a["items"]] == [([Q, ELI], 0), ([Q, X + "bo"], -1)]
    assert [v["key"] for v in b["items"]] == [[Q, ELI]]
    assert b["items"][0]["score"] is None and "stale" in b["ranking"]
    assert all(f["display"]["state"]["selected"] == [Q, ELI] for f in ranked)
    result = read("run", "--checked", "--json", UI / "review.ebo")["values"]["decision"]
    assert (
        result["stale"]
        and not result["eligible"]
        and not result["accepted"]
        and "found 1" in result["reason"]
    )

    data = read("app", "ui", "inspect", UI / "cards.ebo", X + "first", X + "second")["frames"]
    assert data[0]["display"]["handles"] == data[1]["display"]["handles"]
    assert data[1]["changes"]["moved"] == data[1]["changes"]["rescored"] == [[Q, X + "bo"]]
    assert not data[1]["changes"]["evidenceChanged"]
    hypothesis = read("app", "ui", "inspect", UI / "hypotheses.ebo")
    assert hypothesis["assertionsAdded"] == 0 and hypothesis["hypotheses"][0]["assertedIn"] == []
    print("Ranking, stale selection, card identity and inert hypotheses agreed.")

    def trace(*permits):
        return read(
            "app", "ui",
            "trace",
            EXAMPLES / "review.ttl",
            UI / "assignment.ebo",
            "allowed",
            UI / "trace.json",
            *[arg for i in permits for arg in ("--permit", i)],
        )

    denied = trace()
    assert denied["sequence"] == 1 and X + "assigned" not in denied["assertions"]
    history = trace("one", "two", "stale")
    assert trace("one", "two", "stale") == history
    steps = history["steps"]
    assert len(steps) == 26 and all(s["verified"] for s in steps)
    assert [s["sequence"] for s in steps] == [0] * 11 + [1] * 5 + [2] * 8 + [3] * 2
    events = [s["event"] for s in steps]
    assert events[4]["reason"] == "cancelled"
    assert "approval" in events[7]["result"]["reason"]
    assert "stale, ineligible" in events[12]["result"]["reason"]
    assert events[16]["result"] == events[19]["result"] == events[22]["result"]
    assert events[18]["status"] == "cancellationRequested"
    assert events[14]["intent"]["add"] == events[21]["intent"]["add"]
    assert (
        events[16]["result"]["receipt"]["revision"] != events[24]["result"]["receipt"]["revision"]
    )
    assert steps[22]["display"]["state"]["pending"] == {"two": [Q, ELI]}
    assert not steps[-1]["display"]["state"]["pending"]
    assert history["assertions"].count(X + "assigned") == 1
    print(
        "26 scripted steps replayed identically. Two approved intents yielded two receipts and one RDF fact."
    )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    path = parser.parse_args().binary.resolve()
    with TemporaryDirectory() as d:
        compare(path, Path(d))
