"""Run the README examples with the installed CLI from the repository root."""

import json
import math
import subprocess
import sys
import tomllib
from pathlib import Path


def check(label, actual, expected):
    if actual != expected:
        raise SystemExit(f"{label}: expected {expected!r}, got {actual!r}")
    print(f"{label}: {actual}")


def main(bin_dir):
    cli = (bin_dir / "ebo").resolve(strict=True)

    def invoke(*args):
        return subprocess.check_output(
            [cli, *args], encoding="utf-8", timeout=60
        ).strip()

    def run(example, *args):
        return json.loads(invoke("run", "--json", *args, f"examples/{example}.ebo"))

    with open("Cargo.toml", "rb") as manifest:
        version = tomllib.load(manifest)["workspace"]["package"]["version"]
    check("Installed CLI", invoke("--version"), f"ebo {version}")
    hello = run("quickstart/hello", "--checked", "--select", "result")
    check("Greeting", hello["values"]["result"], "Hello, world!")

    review = run("review")
    check("Reviewer and paper pairs", len(review["keys"]), 7)
    base = "https://example.org/review/"
    check("Selected pair", review["selected"], [base + "bo", base + "b1"])
    topics = sorted(w["terms"]["?t"] for w in review["witnesses"])
    check("Supporting topics", topics, [base + "graphs", base + "logic"])

    graph = run("logic/rebuild", "--select", "answer")
    check("Rebuilt graph", graph["values"]["answer"], 16)

    fit = run("training/fit", "--checked", "--device", "cpu", "--select", "test")
    check("Training device", fit["device"][0]["selected"], "cpu")
    initial, final, step, identical = fit["values"]["test"]
    print(f"Validation loss: {initial} -> {final}")
    if not (
        math.isclose(initial, math.log(2))
        and math.isclose(final, 0.10371947, abs_tol=1e-6)
    ):
        raise SystemExit("Unexpected validation loss on the four-example CPU fixture")
    check("Resumed step", step, 8)
    check("Byte-identical checkpoints", identical is True, True)


if __name__ == "__main__":
    main(Path(sys.argv[1]))
