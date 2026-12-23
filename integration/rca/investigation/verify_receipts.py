"""Independent adversarial controls for the bounded Ebo receipt boundary."""
import argparse
import json
import subprocess

p = argparse.ArgumentParser()
p.add_argument("--ebo", required=True)
p.add_argument("--engine", required=True)
args = p.parse_args()


def run(t, h):
    return subprocess.run(
        [args.ebo, "apply", args.engine, "investigate", json.dumps([t, h])],
        capture_output=True,
        text=True,
    )


task = {
    "scope": "independent-receipts",
    "revision": 73,
    "budget": 8,
    "maxActions": 2,
    "allowRisk": False,
    "actions": [
        {"id": "discover", "cost": 4, "requires": []},
        {"id": "read", "cost": 4, "requires": [0]},
    ],
    "hypotheses": [
        {"id": "a", "tier": 0, "answer": "A", "predictions": ["schema", "alpha"]},
        {"id": "b", "tier": 1, "answer": "B", "predictions": ["schema", "beta"]},
    ],
}
r = run(task, [])
assert r.returncode == 0, r.stderr
assert json.loads(r.stdout)["actionId"] == "discover"
receipt = {
    "id": "p",
    "scope": "independent-receipts",
    "revision": 73,
    "index": 0,
    "actionId": "discover",
    "value": "schema",
    "kind": "observation",
}
r = run(task, [receipt])
assert r.returncode == 0, r.stderr
assert json.loads(r.stdout)["actionId"] == "read"
rr = {
    "id": "q",
    "scope": "independent-receipts",
    "revision": 74,
    "index": 1,
    "actionId": "read",
    "value": "beta",
    "kind": "observation",
}
r = run(task, [receipt, rr])
assert r.returncode == 0, r.stderr
d = json.loads(r.stdout)
assert d["status"] == "consensus" and d["answer"] == "B" and d["spent"] == 8
for field, value in [
    ("scope", "other"),
    ("revision", 72),
    ("kind", "forecast"),
    ("actionId", "wrong"),
    ("index", 1),
    ("id", ""),
]:
    r = run(task, [{**receipt, field: value}])
    assert r.returncode != 0, (field, r.stdout)
    print("rejected", field)
r = run(task, [receipt, {**rr, "id": "p"}])
assert r.returncode != 0
print("rejected duplicate receipt ID")
r = run(task, [receipt, {**rr, "value": "gamma"}])
assert r.returncode == 0
d = json.loads(r.stdout)
assert d["status"] == "outside-model" and d["answer"] == ""
print("outside-model refusal")
r = run({**task, "budget": 7}, [])
assert r.returncode == 0
d = json.loads(r.stdout)
assert d["status"] == "unresolved" and d["spent"] == 0
print("safe insufficient-budget refusal")
r = run(task, [receipt, rr, {**rr, "id": "r", "revision": 75}])
assert r.returncode != 0
print("rejected post-terminal receipt")
