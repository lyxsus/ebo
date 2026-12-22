"""Opt-in local oracle. Run with the TransDisco interpreter, no writes to its project."""

import argparse
import hashlib
import importlib
import json
import subprocess
import sys
from pathlib import Path
from tempfile import TemporaryDirectory

ROOT = Path(__file__).resolve().parents[1]
PIN = ROOT / "examples/compiler/footprint.json"
SOURCE = PIN.with_suffix(".ebo")
MODULES = (
    "prototypes/g30/__init__.py",
    "prototypes/g30/language.py",
    "prototypes/g30/domains.py",
    "prototypes/apprentice/algebra.py",
    "prototypes/apprentice/neural.py",
)


def compare(binary: Path, project: Path, baseline: Path | None = None) -> None:
    contract = json.loads(PIN.read_text())

    def pinned(relative: str) -> bytes:
        spec = f"{contract['sourceRevision']}:{relative}"
        return subprocess.check_output(["git", "show", spec], cwd=project)

    # The historical gitlink predates the current checkout name. Verify the
    # original object and its mode in the pinned tree independently of path.
    tree = subprocess.check_output(
        ["git", "ls-tree", "-z", contract["sourceRevision"]], cwd=project
    )
    expected = f"160000 commit {contract['eboBaseline']}".encode()
    links = [e.partition(b"\t")[2] for e in tree.split(b"\0") if e.partition(b"\t")[0] == expected]
    if len(links) != 1 or not links[0].isalnum():
        raise ValueError("missing or ambiguous pinned Ebo gitlink")
    if hashlib.sha256(SOURCE.read_bytes()).hexdigest() != contract["expressionSha256"]:
        raise ValueError("wrong expression bytes")
    for name in MODULES:
        if pinned(name) != (project / name).read_bytes():
            raise ValueError(f"unverified dependency {name}")

    sys.dont_write_bytecode = True
    sys.path.insert(0, str(project))
    domains = importlib.import_module("prototypes.g30.domains")
    for name in MODULES:
        module = name.removesuffix(".py").removesuffix("/__init__").replace("/", ".")
        module_file = sys.modules[module].__file__
        if not module_file or Path(module_file).resolve() != (project / name).resolve():
            raise ValueError(f"unexpected module path for {module}")

    cases = []
    for area in (1, 2, 14, 500, 624, 625, 626, 699, 700, 749, 750, 751, 99999):
        for cap in (1, 250, 300, 99999):
            raw = domains.calculate(f"{area} m2", f"{cap} m2")
            cases.append({"inputs": [area, cap], "output": str(domains.area(raw))})

    with TemporaryDirectory() as work:
        packet = Path(work) / "claims.json"

        def check(expected_code: int) -> dict:
            packet.write_text(json.dumps({"contract": contract, "cases": cases}))
            result = subprocess.run(
                [binary, "data", "exchange", "compare", PIN, packet, SOURCE],
                check=False,
                text=True,
                cwd=work,
                capture_output=True,
                timeout=30,
            )
            assert result.returncode == expected_code, (result.stderr, result.returncode)
            report = json.loads(result.stdout)
            assert report["transcriptSha256"] == hashlib.sha256(packet.read_bytes()).hexdigest()
            assert report["matches"] == (expected_code == 0)
            assert all(row["steps"][-1][0] == "select" for row in report["cases"])
            return report

        assert len(check(0)["cases"]) == len(cases)
        if baseline:
            graph = Path(work) / "program.ebo"
            # Only the historical receiver expects the original vocabulary.
            # Rewrite IRI prefixes on the pinned portable fixture, never on user RDF.
            emitted = subprocess.check_output(
                [binary, "data", "exchange", "emit", "portable", SOURCE]
            )
            prefix = b"<urn:" + links[0] + b":"
            legacy = emitted.replace(b"<urn:ebo:", prefix)
            if legacy.replace(prefix, b"<urn:ebo:") != emitted:
                raise ValueError("ambiguous historical expression vocabulary")
            graph.write_bytes(legacy)
            for case in cases:
                args = list(map(str, case["inputs"]))
                result = subprocess.check_output([baseline, "exchange", "invoke", *args, graph])
                assert json.loads(result)["result"] == case["output"]
            print(f"Baseline binary agreed on all {len(cases)} portable invocations.")

        # One deliberate discrepancy. Leave the real output and pins intact.
        changed = next(row for row in cases if row["inputs"] == [624, 250])
        changed["output"] = "250"
        bad = [row for row in check(1)["cases"] if not row["matches"]]
        assert len(bad) == 1 and bad[0]["inputs"] == [624, 250] and bad[0]["actual"] == "1248/5"
        print(
            f"{len(cases)} G30 forward cases agreed. One injected mismatch identified at [624, 250]."
        )


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("binary", type=Path)
    cli.add_argument("project", type=Path)
    cli.add_argument("--baseline", type=Path)
    options = cli.parse_args()
    compare(
        options.binary.resolve(),
        options.project.resolve(),
        options.baseline and options.baseline.resolve(),
    )
