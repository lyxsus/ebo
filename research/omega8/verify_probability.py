"""Check the native probability ABI against independent integer arithmetic."""
import json
from pathlib import Path
import random
import subprocess


ROOT = Path(__file__).resolve().parents[2]
SOURCE = Path(__file__).with_name("probability.ebo")
EBO = ROOT / "target/release/ebo"


def apply(name, *args, accept=True):
    result = subprocess.run(
        [EBO, "apply", SOURCE, name, json.dumps(args)],
        capture_output=True,
        text=True,
        check=False,
    )
    if not accept:
        assert result.returncode and "invalid factor" in result.stderr, result
        return None
    result.check_returncode()
    return json.loads(result.stdout)


def decision_oracle(row):
    mass = [p * q for p, q in zip(row["prior"], row["likelihood"])]
    total = sum(mass)
    risks = [sum(m * x for m, x in zip(mass, action))
             for action in row["loss"]]
    return dict(mass=mass, total=total, risks=risks,
                choice=risks.index(min(risks)) if total else -1,
                valid=bool(total))


def factor(axes, entries):
    return dict(axes=axes, cells=[dict(key=k, weight=w) for k, w in entries])


def main():
    rng = random.Random(808)
    rows = [
        dict(prior=[2, 1], likelihood=[0, 0], loss=[[0, 3], [2, 0]]),
        dict(prior=[1], likelihood=[1], loss=[[-1], [-1]]),
    ]
    for _ in range(48):
        n = rng.randint(1, 5)
        rows.append(dict(
            prior=[rng.randint(1, 8) for _ in range(n)],
            likelihood=[rng.randint(0, 9) for _ in range(n)],
            loss=[[rng.randint(-4, 12) for _ in range(n)]
                  for _ in range(rng.randint(1, 4))],
        ))
    assert apply("decide", rows) == [decision_oracle(row) for row in rows]
    bad_rows = [
        dict(prior=[2], likelihood=[1], loss=[[]]),
        dict(prior=[2], likelihood=[], loss=[[1]]),
        dict(prior=[2], likelihood=[1], loss=[]),
        dict(prior=[0], likelihood=[1], loss=[[1]]),
        dict(prior=[2], likelihood=[-1], loss=[[1]]),
    ]
    invalid = dict(mass=[], total=0, risks=[], choice=-1, valid=False)
    assert apply("decide", bad_rows) == [invalid] * len(bad_rows)

    left = factor(["obs", "latent"], [(["a", 1], 3), (["b", 1], 5)])
    right = factor(["output", "obs"], [(["on", "a"], 2), (["off", "a"], 7)])
    joint = factor(["obs", "latent", "output"],
                   [(["a", 1, "on"], 6), (["a", 1, "off"], 21)])
    assert apply("alignProduct", left, right) == joint
    assert apply("marginalize", joint, ["latent", "obs"], "sum") == factor(
        ["latent", "obs"], [([1, "a"], 27)])
    assert apply("marginalize", joint, [], "max") == factor([], [([], 21)])
    assert apply("normalize", joint) == dict(joint, total=27, valid=True)
    empty = factor(["latent"], [])
    assert apply("normalize", empty) == dict(empty, total=0, valid=False)
    assert apply("marginalize", empty, [], "max") == factor([], [([], 0)])
    apply("marginalize", joint, ["unknown"], "sum", accept=False)
    apply("marginalize", joint, [], "log", accept=False)
    apply("normalize", factor(["x", "x"], []), accept=False)
    apply("normalize", factor(["x"], [([1], 2), ([1], 3)]), accept=False)
    apply("normalize", factor(["x"], [([1], -2)]), accept=False)
    print("50 exact decision comparisons, 5 invalid rows, 11 native factor checks passed")


if __name__ == "__main__":
    main()
