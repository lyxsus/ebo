#!/usr/bin/env python3
"""Run the Rust checkers and their Lean models on the same certificates.

Build both first, from the repository root:

    cargo build --locked -p ebo-cli --bins
    cargo build --locked -p ebo-runtime --example kernel_cases
    (cd lean && lake build)
    python3 lean/check.py
"""

import copy
import json
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
BIN = ROOT / "target/debug"
LEAN = ROOT / "lean/.lake/build/bin/ebo-lean-check"
OPEN = "integration/reflection/open.ebo"
PROGRAMS = [
    ("examples/review.ebo",),
    ("examples/programs/dispatch.ebo",),
    ("examples/logic/rules.ebo", "support"),
    ("examples/programs/outage.ebo",),
]


def run(*command):
    return subprocess.run(
        [str(c) for c in command],
        cwd=ROOT,
        capture_output=True,
        text=True,
        check=False,
    )


def output(*command):
    result = run(*command)
    if result.returncode:
        sys.exit(f"{' '.join(map(str, command))}\n{result.stderr}")
    return result.stdout


def altered(proof):
    """Variants of one certificate, each with one wrong step."""
    for i, step in enumerate(proof):
        if "apply" in step:
            for change in ("rule", "inputs"):
                bad = copy.deepcopy(proof)
                if change == "rule":
                    bad[i]["apply"]["rule"] += 1
                elif step["apply"]["inputs"]:
                    bad[i]["apply"]["inputs"][0] = i
                else:
                    continue
                yield bad
    yield proof[:-1]
    yield proof + proof[-1:]


def certificates(path):
    """Kernel questions from real programs, as issued and after changes."""
    for program, *name in PROGRAMS:
        cert = json.loads(output(BIN / "ebo", "proof", "issue", program, *name))
        yield output_of(path, cert, BIN / "ebo", "proof", "export", program, path, *name)
        for bad in altered(cert["proofs"][0]):
            wire = {**cert, "proofs": [bad, *cert["proofs"][1:]]}
            yield rejected(path, wire, BIN / "ebo", "proof", "export", program, path, *name)


def identities(path):
    """Polynomial identities, as issued and after changes."""
    for left, right in [("factored", "distributed"), ("shifted", "expanded")]:
        prove = (BIN / "ebo-reflect", OPEN, left, "--prove", right)
        cert = json.loads(output(*prove))
        export = (*prove, "--export", path)
        yield output_of(path, cert, *export)
        samples = cert["proof"]["evaluations"]
        for i, sample in enumerate(samples):
            for change in (
                samples[:i] + samples[i + 1 :],
                samples[:i] + [{**sample, "lhs": sample["lhs"] + 1}] + samples[i + 1 :],
                samples[:i] + [samples[i - 1]] + samples[i + 1 :],
            ):
                wire = {**cert, "proof": {**cert["proof"], "evaluations": change}}
                yield rejected(path, wire, *export)
        for axis in range(len(cert["proof"]["degrees"])):
            wire = copy.deepcopy(cert)
            wire["proof"]["degrees"][axis] -= 1
            yield rejected(path, wire, *export)
        # The same grid, for a claim that is false.
        if left == "shifted":
            wire = {**cert, "right": "coincidence"}
            false = (*prove[:-1], "coincidence", "--export", path)
            yield rejected(path, wire, *false)


def output_of(path, cert, *command):
    path.write_text(json.dumps(cert))
    return output(*command)


def rejected(path, cert, *command):
    path.write_text(json.dumps(cert))
    result = run(*command)
    if not result.returncode or not result.stdout:
        sys.exit(f"expected a rejected case from {command}\n{result.stderr}")
    return result.stdout


def main():
    with tempfile.TemporaryDirectory() as folder:
        folder = Path(folder)
        cert = folder / "certificate.json"
        for name, cases in [
            ("generated certificates", [output(BIN / "examples/kernel_cases")]),
            ("certificates of Ebo programs", certificates(cert)),
            ("polynomial identities", identities(cert)),
        ]:
            file = folder / "cases"
            file.write_text("".join(cases))
            print(f"{name}: {output(LEAN, file).strip()}", flush=True)


main()
