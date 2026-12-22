"""Independent scalar Float64 oracle and finite reviewer policy for Atlas.

Use plain arithmetic with explicit partial derivatives. There is no AD,
matrix library, Ebo model decoding or use of the optimized output as truth.
"""

import argparse
import json
import math
import shutil
import subprocess
import tempfile
from pathlib import Path

SOURCE = Path(__file__).resolve().parents[1] / "integration/atlas/main.ebo"
BASE = "https://atlas.example/"
HISTORY = [(2, 0, 1), (2, 1, 1), (1, 1, -1), (1, 2, -1)]
WORKS = {
    "bo": {"b1": {"graphs", "logic"}, "b2": {"logic"}},
    "cy": {"c1": {"graphs", "logic"}},
    "di": {"d1": {"graphs"}, "d2": {"logic"}},
    "eli": {"e1": {"logic"}, "e2": {"graphs"}},
}
EMPLOYER = {"bo": "west", "cy": "east", "di": "lab", "eli": "north", "ada": "lab"}
TOLERANCE = 1e-12


def forward(weights, x, y):
    a, b, c, d, u, v = weights
    h = a * x + c * y
    k = b * x + d * y
    p, q = 1 / (1 + math.exp(-h)), 1 / (1 + math.exp(-k))
    left, right = p * h, q * k
    dh, dk = u * p * (1 + h * (1 - p)), v * q * (1 + k * (1 - q))
    return u * left + v * right, [dh * x, dk * x, dh * y, dk * y, left, right]


def batch(weights):
    residuals = []
    for x, y, label in HISTORY:
        prediction, partials = forward(weights, x, y)
        residuals.append((prediction - label, partials))
    n = len(residuals)
    loss = math.fsum(err**2 for err, _ in residuals) / n
    grad = [2 * math.fsum(err * terms[j] for err, terms in residuals) / n for j in range(6)]
    return loss, grad


def train():
    weights = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0]
    for _ in range(3):
        loss, grad = batch(weights)
        yield weights, loss, grad
        weights = [v - 0.25 * d for v, d in zip(weights, grad, strict=True)]


def fixture(edit, workload, weights):
    """Every case is an independent edit of the original asserted facts."""
    pairs = set()
    witnesses = 0
    profiles = {}
    for name, papers in WORKS.items():
        topics = set()
        for work, fields in papers.items():
            shared = (fields - edit.get(work, set())) & {"graphs", "logic"}
            if shared:
                pairs.add((BASE + name, BASE + work))
                witnesses += len(shared)
                topics.update(shared)
        if (
            sum(person == BASE + name for person, _ in pairs) < 2
            or EMPLOYER[name] == EMPLOYER["ada"]
        ):
            continue
        observed = 1 if name == "bo" else workload
        count = observed if observed is not None else max(row[1] for row in HISTORY)
        score = forward(weights, len(topics), count)[0]
        profiles[BASE + name] = (len(topics), count, observed is not None, score)
    return pairs, witnesses, profiles


def flatten(tree):
    if isinstance(tree, list):
        layers = [layer[0] for layer in tree]
    else:
        layers = [tree[name]["weights"] for name in ("first", "second")]
    return [number for layer in layers for number in layer["preview"]]


def compare(binary):
    # Start without a module cache. Never resolve a newer dependency here.
    with tempfile.TemporaryDirectory() as folder:
        app = Path(folder) / "atlas"
        shutil.copytree(SOURCE.parent, app, ignore=shutil.ignore_patterns(".ebo"))
        source = app / SOURCE.name
        lock = app / "package.lock.ebo"
        previous = lock.read_bytes()
        subprocess.run(
            [binary, "package", "fetch", "--offline", "--locked", source],
            cwd=folder,
            check=True,
            stdout=subprocess.PIPE,
        )
        assert lock.read_bytes() == previous
        compare_project(binary, source)


def compare_questions(binary, source, weights):
    """Check the coarsest sufficient reply among constant, zero-test and value."""
    domain = range(3)
    scores = [forward(weights, 2, workload)[0] for workload in domain]
    observations = {
        "noLeader": [False for _ in scores],  # Bo always remains eligible.
        "strictlyAhead": [score > scores[1] for score in scores],
        "tied": [score == scores[1] for score in scores],
    }
    options = [
        (None, [None for _ in domain]),
        ("workloadIsZero", [n == 0 for n in domain]),
        ("workload", list(domain)),
    ]

    def session(op, *args):
        raw = subprocess.check_output(
            [binary, "app", "session", op, "--locked", "--offline", *args], cwd=source.parent.parent
        )
        return json.loads(raw)

    channels = {}
    for goal, expected in observations.items():
        for channel, codes in options:
            classes = set(zip(codes, expected, strict=True))
            if len(classes) == len(set(codes)):
                break
        channels[goal] = channel
        start = session("start", source, "pending::" + goal, "oracle", goal)
        request = start["pending"]
        if channel is None:
            assert request is None and start["result"] is expected[0]
            continue
        assert request["channel"] == channel
        for value, decision in sorted(classes):
            reply = source.parent.parent / "reply"
            reply.write_text(json.dumps({"id": request["id"], "value": value}))
            end = f"{goal}-{value}"
            result = session("resume", source, goal, reply, end, "--permit", channel)
            assert result["result"] is decision
            assert result == session("replay", source, end)
    return channels


def compare_project(binary, source):
    def run(*args):
        run = subprocess.run(
            [binary, "run", "--json", "--checked", "--locked", "--offline", *args, source],
            text=True,
            capture_output=True,
            check=False,
        )
        if run.returncode:
            raise RuntimeError(run.stderr)
        return json.loads(run.stdout)["values"]

    errors = []

    def check(actual, expected):
        for a, b in zip(actual, expected, strict=True):
            error = abs(a - b)
            if not error <= TOLERANCE:
                raise AssertionError((a, b, error))
            errors.append(error)

    app = run()
    check(app["inputs"]["preview"], [x for row in HISTORY for x in row[:2]])
    check(app["labels"]["preview"], [row[-1] for row in HISTORY])
    cases = list(train())
    check(app["losses"], [x[1] for x in cases])
    controls = run("--select", "controls::numeric")["controls::numeric"]
    assert controls["packed"]
    check(flatten(controls["firstWeights"]), cases[1][0])
    for key in ("gradient", "listGradient"):
        check(flatten(controls[key]), cases[1][2])
    weights = cases[2][0]
    for tree in (controls["listWeights"], app["weights"], app["resumedWeights"]):
        check(flatten(tree), weights)
    for step, tensor in [
        (1, controls["firstScores"]),
        (2, app["predictions"]),
        (2, app["reloaded"]),
    ]:
        check(tensor["preview"], [forward(cases[step][0], 2, y)[0] for y in (1, 2)])

    edits = [
        ({}, None),
        ({"b1": {"logic"}}, None),
        ({}, None),
        ({}, 0),
        ({}, 1),
        ({"b2": {"logic"}}, None),
        ({"b1": {"graphs", "logic"}}, None),
    ]
    timeline = run("--select", "timeline")["timeline"]
    direct = run("--select", "timeline", "--reference")["timeline"]
    for frame, other, (edit, load) in zip(timeline, direct, edits, strict=True):
        assert {k: v for k, v in frame.items() if k != "execution"} == {
            k: v for k, v in other.items() if k != "execution"
        }
        pairs, n, profiles = fixture(edit, load, weights)
        assert set(map(tuple, frame["pairs"]["keys"])) == pairs
        assert frame["pairs"]["witness_count"] == n
        items = frame["cards"]["items"]
        order = sorted(profiles, key=lambda who: (-profiles[who][-1], who))
        assert [i["key"] for i in items] == [[BASE + "q", k] for k in order]
        assert frame["leaders"] == [k for k in order if profiles[k][-1] == profiles[order[0]][-1]]
        detail = {row["key"]: row for row in frame["details"]["values"]}
        for row, k in zip(items, order, strict=True):
            breadth, workload, seen, score = profiles[k]
            check([row["score"]], [score])
            assert (detail[k]["breadth"], detail[k]["workload"], detail[k]["observed"]) == (
                breadth,
                workload,
                seen,
            )
    strict = [forward(weights, 2, x)[0] > forward(weights, 2, 1)[0] for x in range(3)]
    assert app["strictWins"] == strict == [True, False, False]

    def calls(frames):
        return sum(f["execution"]["calls"] for f in frames)

    assert calls(timeline) == 4 and calls(direct) == 7
    print(
        json.dumps(
            {
                "revisions": len(edits),
                "values": len(errors),
                "max_abs_error": max(errors),
                "atol": TOLERANCE,
                "calls": calls(timeline),
                "direct_calls": calls(direct),
                "strict": strict,
                "requests": compare_questions(binary, source, weights),
                "losses": app["losses"],
            }
        )
    )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    compare(parser.parse_args().binary.resolve())
