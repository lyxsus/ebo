"""Compare native execution and a separate proof checker with a scalar oracle."""

import argparse
import itertools
import json
import subprocess
from pathlib import Path
from tempfile import TemporaryDirectory


def cases():
    literals = [(str(n), n) for n in (0, 1, 7, 2**63 - 1)] + [("false", False), ("true", True)]
    for (x, a), (y, b) in itertools.product(literals, repeat=2):
        prelude = f"x={x}. y={y}. "
        yield prelude + "x == y.", type(a) is type(b) and a == b
        if type(a) is int and type(b) is int:
            yield prelude + "x + y.", a + b
            yield prelude + "x * y.", a * b
            yield prelude + "x + y * x.", a + b * a
            yield "z = x * y. " + prelude + "z + z == x * (y + y).", True
    yield "x = (001). y = (x == 1). y == false.", False
    yield "true.", True
    yield "x = 0. # unused\n 42.", 42
    yield "x = 2. doubled = x+x. (doubled * doubled) == 16.", True


def invoke(args, cwd, wire=None, *, reject=False):
    proc = subprocess.run(args, check=False, input=wire, capture_output=True, cwd=cwd, timeout=15)
    if reject:
        if proc.returncode != 2 or proc.stdout or not proc.stderr:
            raise AssertionError((args, proc.returncode, proc.stdout[:300], proc.stderr[:300]))
    elif proc.returncode:
        raise AssertionError((args, proc.stderr[:300]))
    return proc.stdout


def compare(cli, checker):
    programs = invalid = corrupt = 0
    with TemporaryDirectory() as cwd:
        source = Path(cwd) / "case.ebo"
        issue = [cli, "proof", "compile", source]
        verify = [checker, source, "-", "--run"]
        for text, answer in cases():
            source.write_text(text, encoding="utf-8")
            wire = invoke(issue, cwd)
            result = json.loads(invoke(verify, cwd, wire))
            native = json.loads(invoke([cli, "run", "--json", source], cwd))["observations"]
            expected = str(answer) if type(answer) is int and answer >= 2**63 else answer
            if result["verified"] is not True or len(native) != 1:
                raise AssertionError((text, result, native))
            for actual in (native[0], result["value"]):
                if type(actual) is not type(expected) or actual != expected:
                    raise AssertionError((text, expected, actual))
            if result["resultType"] != ("Bool" if type(answer) is bool else "Int"):
                raise AssertionError((text, result))
            programs += 1

        receipt = json.loads(invoke([cli, "proof", "verify-code", source, "-"], cwd, wire))
        if "value" in receipt or not receipt["verified"]:
            raise AssertionError(receipt)
        for field, replacement in [
            ("policy", "forged"),
            ("source", "stale"),
            ("format", "future"),
            ("rules", []),
            ("proof", []),
            ("result", 0),
            ("instructions", []),
        ]:
            bad = json.loads(wire)
            bad[field] = replacement
            invoke(verify, cwd, json.dumps(bad).encode(), reject=True)
            corrupt += 1

        for text in (
            "true + 1.",
            "a = x. x = a. a.",
            "x = true * false. 1.",
            "1 / 2.",
            "missing.",
            "9223372036854775808.",
            'x = import("./private.ebo"). 0.',
            'load("./private.ttl").',
        ):
            source.write_text(text, encoding="utf-8")
            invoke(issue, cwd, reject=True)
            invalid += 1
    print(
        f"Matched {programs} scalar programs. Rejected {invalid} sources and {corrupt} artifacts."
    )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("cli", type=Path)
    parser.add_argument("checker", type=Path)
    args = parser.parse_args()
    compare(args.cli.resolve(), args.checker.resolve())
