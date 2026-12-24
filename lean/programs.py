#!/usr/bin/env python3
"""Write Ebo programs as Lean, compile them and compare the answers.

Build both first, from the repository root:

    cargo build --locked -p ebo-cli --bin ebo
    (cd lean && lake build)
    python3 lean/programs.py [FILE...]

Without a file it takes cases.ebo, whose results Lean must all prove, and every
program in examples/ that links offline. Each answer that Lean proves
must be the one that `ebo run` gives.
"""

import json
import os
import subprocess
import sys
import tempfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
EBO = ROOT / "target/debug/ebo"
CASES = Path("lean/cases.ebo")


def run(*command, cwd=ROOT):
    return subprocess.run(
        [str(c) for c in command],
        cwd=cwd,
        capture_output=True,
        text=True,
        check=False,
    )


def same(expected, answer):
    """Ebo prints a whole number beyond 64 bits as text."""
    if isinstance(expected, list) and isinstance(answer, list):
        return len(expected) == len(answer) and all(map(same, expected, answer))
    if isinstance(expected, dict) and isinstance(answer, dict):
        keys = expected.keys() == answer.keys()
        return keys and all(same(expected[k], answer[k]) for k in answer)
    if type(answer) is int and abs(answer) >= 2**63 - 1:
        return str(expected) == str(answer)
    return type(expected) is type(answer) and expected == answer


def compare(program, directory):
    """The number of proved and compared answers, or what went wrong."""
    written = run(EBO, "proof", "lean", program)
    if written.returncode:
        links = run(EBO, "check", program).returncode == 0
        return ("failed", written.stderr) if links else ("unlinked", written.stderr)
    file = directory / (str(program).replace(os.sep, "_") + ".lean")
    file.write_text(written.stdout)
    checked = run("lake", "env", "lean", "--json", file, cwd=ROOT / "lean")
    messages = [json.loads(line) for line in checked.stdout.splitlines()]
    if checked.returncode or len(messages) != 1:
        return "failed", checked.stdout + checked.stderr
    results = json.loads(messages[0]["data"])["results"]
    needed = [k for k, r in results.items() if "answer" not in r]
    if program == CASES and needed:
        return "failed", f"Lean has no answer for {needed}"
    answers = {k: r["answer"] for k, r in results.items() if "answer" in r}
    ran = run(EBO, "run", "--json", program)
    if ran.returncode:
        return "compiled", (len(results), len(answers), 0)
    report = json.loads(ran.stdout)
    compared = 0
    for name, answer in answers.items():
        found = report["observations"] if name.isdigit() else report["values"]
        if not name.isdigit() and name not in found:
            continue
        expected = found[int(name)] if name.isdigit() else found[name]
        # Ebo prints functions and names such as `Int` in forms of their own.
        if any(f'"kind": "{k}"' in json.dumps(answer) for k in ("function", "standard")):
            continue
        compared += 1
        if not same(expected, answer):
            return "failed", f"{name}: Ebo gives {expected}, Lean {answer}"
    return "compiled", (len(results), len(answers), compared)


def kept():
    """Whether the file that Example/Identities.lean is about is up to date."""
    file = ROOT / "lean/Ebo/Example/Open.lean"
    written = run(EBO, "proof", "lean", "integration/reflection/open.ebo")
    if written.stdout == file.read_text():
        return True
    print(f"{file} differs from what ebo proof lean writes", file=sys.stderr)
    return False


def main():
    programs = [Path(p) for p in sys.argv[1:]] or [CASES] + sorted(
        p.relative_to(ROOT)
        for p in (ROOT / "examples").rglob("*.ebo")
        if "invalid" not in p.parts
    )
    with tempfile.TemporaryDirectory() as name, ThreadPoolExecutor(os.cpu_count()) as pool:
        directory = Path(name)
        outcomes = list(pool.map(lambda p: compare(p, directory), programs))
    failed = not kept()
    totals = [0, 0, 0]
    for program, (state, detail) in zip(programs, outcomes):
        if state == "failed":
            failed = True
            print(f"{program}: {detail}", file=sys.stderr)
        elif state == "unlinked":
            print(f"{program} does not link offline")
        else:
            totals = [a + b for a, b in zip(totals, detail)]
    compiled = sum(state == "compiled" for state, _ in outcomes)
    results, answers, compared = totals
    print(f"{compiled} programs compile in Lean, with {results} results.")
    print(f"Lean proves {answers} of them. {compared} compared with Ebo.")
    sys.exit(failed)


if __name__ == "__main__":
    main()
