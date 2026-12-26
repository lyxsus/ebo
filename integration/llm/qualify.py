#!/usr/bin/env python3
"""Offline qualification; no model execution, network, build, or publication."""
import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess
from tempfile import TemporaryDirectory
import time

ROOT = Path(__file__).resolve().parents[2]


def registry(directory):
    # Local registry layout: transitive consumers never escape package roots.
    for package in ("http", "json-schema", "llm"):
        destination = directory / f"ebo-{package}" / "0.1.0"
        destination.mkdir(parents=True)
        for source in (ROOT / "packages" / package).glob("*.ebo"):
            if source.is_file() and source.name != "package.lock.ebo":
                shutil.copy2(source, destination / source.name)


def qualify(ebo):
    with TemporaryDirectory(prefix="ebo-llm-offline-") as folder:
        directory = Path(folder)
        registry(directory)
        env = {**os.environ, "EBO_REGISTRY": str(directory)}

        def call(*args, refusal=None):
            start = time.monotonic()
            process = subprocess.run(
                [str(ebo), *args], cwd=ROOT, env=env, capture_output=True, text=True, timeout=60
            )
            elapsed = time.monotonic() - start
            if refusal is None:
                assert process.returncode == 0, process.stderr
            else:
                assert process.returncode != 0 and refusal in process.stderr, process.stderr
            return process, elapsed

        for entry in ("packages/json-schema/lib.ebo", "packages/llm/lib.ebo", "integration/llm/main.ebo", "integration/openapi/tests.ebo"):
            call("check", "--locked", "--offline", entry)
        result, tests_elapsed = call("test", "integration/llm/main.ebo")
        assert "21/21 passed" in result.stdout
        result, _ = call("test", "integration/openapi/tests.ebo")
        assert "13/13 passed" in result.stdout
        call("check", "integration/openapi/main.ebo")
        refusals = {
            "malformedBody": "EOF while parsing an object",
            "duplicateJson": "JSON object repeats the key",
            "malformedToolArgs": "JSON object repeats the key",
            "wrongReceipt": "unmatched or oversized model receipt",
            "unsupportedOption": "unknown request option",
        }
        for entry, expected in refusals.items():
            call("apply", "integration/llm/main.ebo", entry, "[0]", refusal=expected)
        result, roundtrip_elapsed = call("apply", "integration/llm/main.ebo", "roundtrips", "[64]")
        assert json.loads(result.stdout) == 64
        return {
            "fixtureTests": 21,
            "openApiTests": 13,
            "hardRefusals": len(refusals),
            "offlineRoundtrips": 64,
            "fixtureWallSeconds": round(tests_elapsed, 3),
            "roundtripWallSeconds": round(roundtrip_elapsed, 3),
        }


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--ebo", type=Path, default=ROOT / "target/debug/ebo")
    args = parser.parse_args()
    print(json.dumps(qualify(args.ebo.resolve()), indent=2, sort_keys=True))
