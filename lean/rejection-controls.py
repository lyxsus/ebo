#!/usr/bin/env python3
"""Positive and adversarial controls for rejected-row proof projection."""
from copy import deepcopy
import json
from pathlib import Path
import tempfile

from programs import CASES, EBO, cases, run, same


a, b, c = ("urn:x:" + name for name in ("a", "b", "c"))
x, y = "?x", "?y"
pairs = [[a, b], [a, c], [b, c]]


def rows(columns, keys, count, rejected=()):
    return {
        "kind": "rows", "columns": columns, "keys": keys,
        "witness_count": count, "rejected": list(rejected),
    }


def insufficient(key, value, witnesses):
    groups = [{"value": value, "witnesses": witnesses}] if witnesses else []
    return {"key": key, "reason": {
        "kind": "insufficient_count", "columns": [x, y], "column": y,
        "required": 2, "count": len(groups), "groups": groups,
    }}


def exclusion(key, witnesses):
    return {"key": key, "reason": {
        "kind": "excluded", "columns": [x, y], "witnesses": witnesses,
    }}


def require(accepted, condition):
    if not accepted:
        raise AssertionError(condition)


def main():
    with tempfile.TemporaryDirectory(prefix="ebo-rejection-control-") as temporary:
        fixture = CASES / "patterns_rejected.ebo"
        native = []
        for program in cases(Path(temporary), [fixture]):
            result = run(EBO, "run", "--json", program.path)
            require(result.returncode == 0, result.stderr)
            native.append(json.loads(result.stdout)["observations"])

    group = rows([x], [[a]], 1, [insufficient([b], c, [[b, c]])])
    doubled = rows([x], [[a]], 1, [insufficient([b], c, [[b, c], [b, c]])])
    excluded = rows([x, y], [], 0, [exclusion(key, [key]) for key in pairs])
    fallback = rows([x], [[a]], 1, [
        insufficient([b], c, [[b, c]]), insufficient([c], None, []),
    ])
    missing = rows([x], [], 0, [
        {"key": [key], "reason": {"kind": "missing_positive_evidence"}} for key in (a, b, c)
    ])
    blank_a, blank_b = "_:proof_first", "_:proof_second"
    blank_group = rows([x], [[blank_a]], 1, [insufficient([blank_b], b, [[blank_b, b]])])
    literal = rows([x], [[b]], 1, [insufficient([a], '"_:literal"', [[a, '"_:literal"']])])
    expected = [
        [doubled],
        [group, rows([], [[]], 1), rows([x], [[a], [b]], 4)],
        [rows([x, y], [], 0, [exclusion(key, [key, key]) for key in pairs]),
         rows([x], [], 0, [exclusion([a], [[a, b]]), exclusion([b], [[b, c]])])],
        [excluded, rows([x, y], pairs, 3), excluded],
        [fallback, fallback, missing, missing],
        [blank_group],
        [literal],
    ]
    require(len(native) == len(expected), "fixture coverage changed")
    results = 0
    for i, (observations, predictions) in enumerate(zip(native, expected)):
        require(len(observations) == len(predictions), f"case {i}: result count")
        for j, (observation, prediction) in enumerate(zip(observations, predictions)):
            require(same(observation, prediction), f"case {i} result {j}: rejected evidence mismatch")
            results += 1

    def rejected_change(label, mutation):
        observation = deepcopy(native[0][0])
        mutation(observation["rejected"][0]["reason"])
        require(not same(observation, doubled), f"accepted {label}")

    def first_body(reason):
        return reason["groups"][0]["witnesses"][0][0]

    rejected_change("wrong threshold", lambda reason: reason.update(required=3))
    rejected_change("wrong distinct value", lambda reason: reason["groups"][0].update(value=a))
    rejected_change("lost witness", lambda reason: reason["groups"][0]["witnesses"].pop())
    rejected_change("wrong binding", lambda reason: first_body(reason)["bindings"].update({y: b}))
    rejected_change("invalid trace root", lambda reason: first_body(reason)["derivations"][0].update(roots=[999]))
    def wrong_root(reason):
        trace = first_body(reason)["derivations"][0]
        false_root = deepcopy(trace["steps"][0])
        false_root["id"] = 999
        false_root["triple"] = [a, "urn:x:p", c]
        trace["steps"].append(false_root)
        trace["roots"] = [999]

    rejected_change("path not supported by designated root", wrong_root)
    rejected_change("unsupported path", lambda reason: first_body(reason)["paths"][0][0].__setitem__(1, "urn:wrong"))
    rejected_change(
        "missing asserted provenance",
        lambda reason: first_body(reason)["derivations"][0]["steps"][0].pop("origins"),
    )
    without_rejection = deepcopy(native[0][0])
    without_rejection["rejected"].clear()
    require(not same(without_rejection, doubled), "accepted missing rejection")
    without_exclusion_witness = deepcopy(native[2][0])
    without_exclusion_witness["rejected"][0]["reason"]["witnesses"].clear()
    require(not same(without_exclusion_witness, expected[2][0]), "accepted missing exclusion witness")
    wrong_identity = deepcopy(blank_group)
    wrong_identity["rejected"][0]["reason"]["groups"][0]["witnesses"][0][0] = blank_a
    require(not same(native[5][0], wrong_identity), "accepted conflicting blank identity")
    wrong_literal = deepcopy(literal)
    group_value = wrong_literal["rejected"][0]["reason"]["groups"][0]
    group_value["value"] = '"_:different"'
    group_value["witnesses"][0][1] = '"_:different"'
    require(not same(native[6][0], wrong_literal), "accepted altered literal as a renamed blank")
    print(f"Rejected evidence: {results} native observations and 12 adversarial controls passed.")


if __name__ == "__main__":
    main()
