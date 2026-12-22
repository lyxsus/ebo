"""M15. Check Ebo device execution against graph joins and analytic derivatives.

The comparison uses the Python M8 oracle, without the Rust CPU implementation,
kernels, incremental state or any SDK for accelerators. Strict Metal mode checks
every dispatch and refuses a CPU substitution.
"""

import argparse
import json
import math
import subprocess
from collections import Counter
from copy import deepcopy
from itertools import chain, product
from pathlib import Path
from random import Random
from tempfile import TemporaryDirectory

from conformance.check_review import EXAMPLES, FACTS, X
from conformance.compare_neural import FIXTURES, check, direct, rounded

MODEL = json.loads((FIXTURES / "scorer.json").read_text())
ROUTE = MODEL["expected"]["returnPath"]["id"]


def run(binary, *args):
    result = subprocess.run([binary, *args], capture_output=True, timeout=45, check=False)
    assert not result.stderr and result.returncode == 0, (args, result.stderr[-1200:])
    return json.loads(result.stdout)


def frame_program(folder, m, rows, incoming, labels):
    h = m["expected"]
    axes = (
        "[" + ", ".join("[" + ", ".join(f"<{k}>" for k in axis) + "]" for axis in h["axes"]) + "]"
    )
    data = f"""
:: = <{X}>.
nn:: = <https://example.org/neural/>.
frame7: nn::Frame {{
    nn::version 1; nn::snapshot s7; nn::query q; nn::model scorerV2;
    nn::revision weights3; nn::space topicCountsV2; nn::draw draw1;
    nn::axes {axes}; nn::dimensions {json.dumps(h["dimensions"])};
    nn::mask {json.dumps(h["mask"])}; nn::dtype nn::{h["dtype"]};
    nn::values {json.dumps(rows)}; nn::returnPath backward7
}}.
backward7: nn::GradientRoute {{ nn::forwardFrame frame7; nn::space topicCountsV2 }}.
"""
    (folder / "frame.ebo").write_text(data)
    source = folder / "frame-step.ebo"
    source.write_text(f"""
f = frame(load("./frame.ebo")).
pred = scoreFrame(f).
scores = values(pred).
back = framePullback(f, keyed(keys(pred), {incoming})).
dw = values(parameterGradients(back)).
dx = values(featureGradients(back)).
step = trainFrame(f, keyed(keys(pred), {labels}), 1/32).
updated = values(updatedScores(step)).
losses = [lossBefore(step),lossAfter(step)].
""")
    return source


def expected(m, rows, dy, targets):
    """Derive both gradients separately, then apply one pure parameter update."""
    y, dx, dw = direct(m, rows, dy)
    errors = [v - t for v, t in zip(y, targets, strict=True)]
    _, d_features, d_params = direct(m, rows, errors)
    rate = 1 / 32
    params = [
        rounded(p - rate * g, m["precision"])
        for p, g in zip([*m["weights"], m["bias"]], d_params, strict=True)
    ]
    next_model = dict(m, weights=params[:-1], bias=params[-1])
    after, _, _ = direct(next_model, rows, dy)

    def loss(predictions):
        return 0.5 * math.fsum(
            (s - t) ** 2
            for s, t, keep in zip(predictions, targets, m["expected"]["mask"], strict=True)
            if keep
        )

    return {
        "scores": y,
        "dx": list(chain.from_iterable(dx)),
        "dw": dw,
        "featureGradients": list(chain.from_iterable(d_features)),
        "parameterGradients": d_params,
        "params": params,
        "updated": after,
        "losses": [loss(y), loss(after)],
    }


def verify(data, model, rows, dy, labels):
    values = data["values"]
    result = values["step"]
    assert result["rate"] == 1 / 32 and result["revision"].startswith("urn:ebo:update:")
    assert result["scores"] == [r[0] for r in values["updated"]]
    assert values["losses"] == [result["lossBefore"], result["lossAfter"]]
    observed = {k: list(chain.from_iterable(values[k])) for k in ("scores", "dx", "dw", "updated")}
    observed.update(
        params=[*result["weights"], result["bias"]],
        featureGradients=result["featureGradients"],
        parameterGradients=result["parameterGradients"],
        losses=values["losses"],
    )
    return max(
        check(observed[k], v, model["precision"])
        for k, v in expected(model, rows, dy, labels).items()
    )


def cases(folder):
    # Compute each count as the cardinality of an intersection of paper sets.
    def counts(triples):
        def works(p, o):
            return {w for w, pred, obj in triples if pred == X + p and obj == o}

        authors, topics = MODEL["expected"]["axes"]
        return [[len(works("author", a) & works("topic", t)) for t in topics] for a in authors]

    source = FIXTURES / "device.ebo"
    incoming, labels = [1, 2, 3, 4], [2, 1, 1, 1]
    yield source, MODEL, counts(FACTS), incoming, labels, True
    # Exercise empty factors, entirely disjoint private axes, coauthors,
    # repeated assertions and multiple sparse workgroups.
    for size in (0, 1, 17, 191):
        triples = []
        for i in range(size):
            authors, topics = MODEL["expected"]["axes"]
            work = X + f"paper{i}"
            triples.append((work, X + "author", authors[i % 4]))
            if i % 3 == 0:
                triples.append((work, X + "author", authors[(i + 1) % 4]))
            if i > 0:
                triples.append((work, X + "topic", topics[(i // 4) % 2]))
            if i % 5 == 1:
                triples.extend([(work, X + "topic", topics[0])] * 2)
        (folder / "data.ttl").write_text("".join(f"<{s}> <{p}> <{o}> .\n" for s, p, o in triples))
        program = folder / "sparse.ebo"
        program.write_text(source.read_text().replace("../review.ttl", "./data.ttl"))
        yield program, MODEL, counts(triples), incoming, labels, True

    rand = Random(1501)
    for dtype, activation, scope, mask, shape in product(
        ("Int32", "Float32"),
        ("identity", "tanh"),
        ("shared", "perRow"),
        (False, True),
        ((4, 2), (9, 5)),
    ):
        m = deepcopy(MODEL)
        nrows, width = shape
        h = m["expected"]
        h.update(
            dtype=dtype,
            dimensions=list(shape),
            axes=[
                [X + f"person{i}" for i in range(nrows)],
                [X + f"topic{i}" for i in range(width)],
            ],
            mask=[not mask or i % 3 != 1 for i in range(nrows)],
        )
        m.update(
            activation=activation,
            choiceScope=scope,
            multipliers=[-0.5] if scope == "shared" else [((i % 5) - 2) / 2 for i in range(nrows)],
            weights=[rand.randint(-6, 6) / 16 for _ in range(width)],
            bias=1 / 8,
        )

        def cell(dtype=dtype):
            x = rand.randint(-3, 3)
            return x if dtype == "Int32" else x / 4

        rows = [[cell() for _ in range(width)] for _ in range(nrows)]
        rows[-1] = rows[0][:]
        dy = [rand.randint(-2, 3) for _ in rows]
        labels = [rand.randint(-1, 2) for _ in rows]
        yield frame_program(folder, m, rows, dy, labels), m, rows, dy, labels, False


def compare(binary, device, folder):
    dispatches = Counter()
    numeric = 0.0
    backend = 0.0
    count = 0

    def receipts(data):
        nonlocal backend
        assert data["device"]
        for item in data["device"]:
            assert item["requested"] == device
            assert item["reference"] == "cpu-full"
            assert item["actual"] in {"cpu", "metal"}
            if device != "auto":
                assert item["actual"] == device
            assert bool(item["fallback"]) == (device == "auto" and item["actual"] == "cpu")
            backend = max(backend, item["maxAbsError"])
            dispatches[item["device"]] += 1

    path = folder / "model.json"
    for program, model, rows, dy, labels, graph in cases(folder):
        path.write_text(json.dumps(model))
        data = run(
            binary,
            "run",
            "--checked",
            "--json",
            "--model",
            path,
            "--allow-backward",
            ROUTE,
            "--device",
            device,
            program,
        )
        assert json.loads(path.read_text()) == model
        receipts(data)
        assert all(r["exactCounts"] == graph for r in data["device"])
        assert all(bool(r["graphRevision"]) == graph for r in data["device"])
        passes = ["forward", "reverse", "parameters", "rescore"]
        assert data["device"][-1]["passes"] == (["counts", *passes] if graph else passes)
        numeric = max(numeric, verify(data, model, rows, dy, labels))
        count += 1

    fit = run(
        binary,
        "run",
        "--checked",
        "--json",
        "--model",
        FIXTURES / "scorer.json",
        "--allow-backward",
        ROUTE,
        "--device",
        device,
        FIXTURES / "fit.ebo",
    )
    receipts(fit)
    current = deepcopy(MODEL)
    # The review batch has exact dyadic intermediates for these steps.
    rows = [[1, 2], [1, 1], [1, 1], [1, 1]]
    for name in ("first", "second", "third"):
        observation = expected(current, rows, [1, 2, 3, 4], [2, 1, 1, 1])
        step = fit["values"][name]
        assert [*step["weights"], step["bias"]] == observation["params"]
        assert [step["lossBefore"], step["lossAfter"]] == observation["losses"]
        assert step["scores"] == observation["updated"]
        current.update(weights=observation["params"][:-1], bias=observation["params"][-1])
    assert len({fit["values"][k]["revision"] for k in ("first", "second", "third")}) == 3
    program = EXAMPLES / "compiler/pipeline.ebo"
    pipeline = run(
        binary,
        "run",
        "--checked",
        "--json",
        "--live-ranker",
        EXAMPLES / "ui/ranker.json",
        "--device",
        device,
        program,
    )
    receipts(pipeline)
    view = pipeline["values"]
    assert view["checked"] == [True, True, True]
    assert [x["present"] for x in pipeline["observations"]] == [True, False]
    for i, (key, expected_answer) in enumerate(
        zip(("initial", "changed", "short"), ("accepted", "accepted", "count ?w 1/2"), strict=True)
    ):
        assert view["decisions"][i] == [expected_answer] * 3
        ranked = {item["key"][1]: item["score"] for item in view["history"][i]["items"]}
        assert ranked == {X + "eli": 0.0, **({X + "bo": i - 1.0} if i < 2 else {})}
        job = run(
            binary,
            "app",
            "cluster",
            "run",
            program,
            "deployment",
            key,
            EXAMPLES / "compiler/workers.json",
            folder / key,
            "--verify",
            "--reverse",
        )
        assert job["referenceVerified"] and job["result"]["answer"] == expected_answer
        assert job["transport"]["commands"] > 0
    args = [
        "app",
        "ui",
        "replay",
        program,
        "history",
        "--live-ranker",
        EXAMPLES / "ui/ranker.json",
    ]
    keys = [X + "q", X + "bo"]
    live = run(binary, *args, "--device", device, *keys)
    receipts(live)
    assert [r["dimensions"][0] for r in live["device"]] == [2, 1, 1, 1]
    assert all(r["exactScores"] for r in live["device"])
    assert len(live["frames"]) == 6 and all(f["verified"] for f in live["frames"])
    for frame, expected_batch in zip(live["frames"], [0, 1, None, 2, None, 3], strict=True):
        batch = frame.pop("deviceBatch", None)
        assert batch == expected_batch
        if batch is not None:
            receipt = live["device"][batch]
            assert receipt["snapshot"] == frame["display"]["render"]["base"]
            assert receipt["dimensions"][0] == frame["rankWork"]["evaluated"]
    assert live["frames"] == run(binary, *args, *keys)["frames"]
    print(
        f"{count} forward, reverse and SGD cases, 6 live revisions, 3 worker comparisons, {dict(dispatches)}"
    )
    print(f"Maximum absolute error vs analytic reference {numeric:.6g}, vs Rust CPU {backend:.6g}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--device", choices=("cpu", "auto", "metal"), default="cpu")
    args = parser.parse_args()
    with TemporaryDirectory() as folder:
        compare(args.binary.resolve(), args.device, Path(folder))


if __name__ == "__main__":
    main()
