"""Independent EBOB framing, digest, contract and finite E183 replay checks."""

import argparse
import hashlib
import json
import subprocess
import tempfile
from itertools import product
from pathlib import Path

FIXTURE = Path(__file__).resolve().parents[1] / "crates/ebo-cli/tests/fixtures/e183"


def sha(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def read_archive(raw: bytes) -> dict[str, bytes]:
    assert raw[:8] == b"EBOB\x01\r\n\x1a"
    end = 16 + int.from_bytes(raw[8:16], "little")
    header = json.loads(raw[16:end])
    blobs = {}
    for item in header["blobs"]:
        data = raw[end : end + item["bytes"]]
        assert sha(data) == item["sha256"]
        assert sha(data) not in blobs
        blobs[sha(data)] = data
        end += len(data)
    assert end == len(raw)
    files = {entry["path"]: blobs[entry["sha256"]] for entry in header["files"]}
    assert set(files) == {
        "skill.json",
        "main.ebo",
        "skill.ebo",
        "kernel.json",
        "controller/tables.ebo",
        "controller/weights.safetensors",
    }
    assert all((FIXTURE / key).read_bytes() == value for key, value in files.items())
    return files


def expected(files: dict[str, bytes], bank: dict, stream: dict) -> list:
    spec = json.loads(files["skill.json"])
    oracle = json.loads(files["kernel.json"])
    assert sha(files["skill.ebo"]) == spec["origin"]["sha256"] == oracle["sourceSha256"]
    constants = {}
    for line in files["skill.ebo"].decode().splitlines():
        name, expr = line[:-1].split(" = ")
        if "(" not in name and name != "test":
            constants[name] = json.loads(expr)
    rows = {row["id"]: row["indices"] for row in bank["rows"]}
    ids = constants["identifiers"]
    probes = spec["bank"]["challenges"]
    for key in spec["bank"]["operations"]:
        row = rows[key["id"]]
        raw = b"ebo.gather.v1\0" + b"".join(v.to_bytes(8, "little") for v in [len(row), *row])
        assert sha(raw) == key["sha256"]
        assert int(sha(bytes(probe[i] for probe in probes for i in row))[:4], 16) == key["id"]

    def step(a, b, event):
        state = [constants["statesA"][a][event], constants["statesB"][b][event]]
        order = constants["ordersA"][a][event] + constants["ordersB"][b][event]
        return {"next": state, "actions": order}

    assert oracle["rows"] == [step(*case) for case in product(*map(range, constants["shape"]))]
    payload = stream["payload"]
    state = stream["state"]
    steps = []
    for e in stream["events"]:
        record = step(*state, e)
        for j in record["actions"]:
            payload = [payload[i] for i in rows[ids[j]]]
        state = record["next"]
        steps.append([state, payload])
    return steps


def compare(cli: Path, verifier: Path, root: Path) -> None:
    path = root / "controller.ebob"

    def run(*args):
        return json.loads(subprocess.check_output(args, cwd=root))

    report = run(cli, "learn", "skill", "pack", FIXTURE / "skill.json", path)
    raw = path.read_bytes()
    pin = sha(raw)
    assert report["sha256"] == pin
    files = read_archive(raw)
    assert run(verifier, path, "--expect", pin) == report
    bank = FIXTURE / "bank.json"
    demo = FIXTURE / "demo.json"
    steps = expected(files, json.loads(bank.read_bytes()), json.loads(demo.read_bytes()))
    actual = run(
        cli, "learn", "skill", "run", path, "--expect", pin, "--bank", bank, "--input", demo
    )
    offline = run(verifier, path, "--expect", pin, "--simulate", bank, demo)
    assert actual["steps"] == steps == offline["tableSteps"]
    assert not offline["executed"]
    assert (
        sha(json.dumps(steps, separators=(",", ":")).encode())
        == "09bda3ab866a770d227f24129a87f55c5c9f84e2687dda94b8a07dd8f04ed1e0"
    )
    run(cli, "learn", "skill", "unpack", path, "unpacked")
    run(cli, "learn", "skill", "pack", "unpacked/skill.json", "copy.ebob")
    assert raw == (root / "copy.ebob").read_bytes()
    print(
        f"{len(files)} files, {len(raw)} bytes, {actual['kernelCases']} transitions, "
        f"{len(steps)} steps, byte-identical repack"
    )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("cli", type=Path)
    parser.add_argument("verifier", type=Path)
    arguments = parser.parse_args()
    with tempfile.TemporaryDirectory() as tmp:
        compare(arguments.cli.resolve(), arguments.verifier.resolve(), Path(tmp))
