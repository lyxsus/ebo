"""Verify graph projection identity/count invariants against adapter receipts."""
import argparse
import json
import subprocess

p = argparse.ArgumentParser()
p.add_argument("--ebo", required=True)
p.add_argument("--engine", required=True)
p.add_argument("--traces", required=True)
args = p.parse_args()

traces = json.load(open(args.traces))
n_graphs = n_observations = 0
for domain in ("document", "ux", "arc"):
    for row in traces.get(domain, []):
        t, history = row["task"], row["history"]
        proc = subprocess.run(
            [args.ebo, "apply", args.engine, "graphReceipt", json.dumps([t, history])],
            capture_output=True,
            text=True,
            check=True,
        )
        got = json.loads(proc.stdout)
        assert got == {
            "capabilities": len(t["actions"]),
            "decisions": 1,
            "hypotheses": len(t["hypotheses"]),
            "observations": len(history),
            "tasks": 1,
            "valid": True,
        }, (domain, t["scope"], got)
        n_graphs += 1
        n_observations += len(history)
print(f"{n_graphs} graphs, {n_observations} correctly linked observation receipts")
