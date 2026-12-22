"""Compare two release builds and replay a scalar proof, including a negative control."""

import hashlib
import json
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SOURCE = "examples/logic/scalar.ebo"


def check(directory: Path) -> bytes:
    artifact = subprocess.check_output([directory / "ebo", "proof", "compile", SOURCE], cwd=ROOT)
    command = [directory / "ebo-verify", SOURCE, "-", "--run"]
    result = json.loads(subprocess.check_output(command, input=artifact, cwd=ROOT))
    if result.get("verified") is not True or result.get("value") is not True:
        raise SystemExit(f"Unexpected verification result: {result}")
    print(result)
    altered = json.loads(artifact)
    for instruction in altered["instructions"]:
        if instruction["op"] == {"LoadInt": 7}:
            instruction["op"]["LoadInt"] = 8
            break
    else:
        raise SystemExit("Missing expected scalar fixture instruction")
    rejected = subprocess.run(
        command, check=False, input=json.dumps(altered).encode(), capture_output=True, cwd=ROOT
    )
    if rejected.returncode != 2 or b"proof rejected" not in rejected.stderr:
        raise SystemExit(f"Expected proof rejection, got {rejected!r}")
    print(rejected.stderr.decode().strip())
    return artifact


if __name__ == "__main__":
    first, second = (Path(arg).resolve(strict=True) for arg in sys.argv[1:])
    if first == second:
        raise SystemExit("Supply two separate release directories")
    if check(first) != check(second):
        raise SystemExit("Compiled proof artifacts differ")
    for name in ("ebo", "ebo-verify"):
        hashes = []
        for directory in (first, second):
            with (directory / name).open("rb") as binary:
                hashes.append(hashlib.file_digest(binary, "sha256").hexdigest())
        print(name, *hashes)
        if hashes[0] != hashes[1]:
            raise SystemExit(f"Release binaries differ: {name}")
