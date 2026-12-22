"""Cross-check Ebo's binary reader, writer and E183 packed carriers with SafeTensors."""

import argparse
import json
import subprocess
from pathlib import Path
from tempfile import TemporaryDirectory

import numpy as np
from safetensors.numpy import load_file, save_file


def compare(binary: Path, directory: Path) -> None:
    def cli(*args: str) -> str:
        return subprocess.check_output([binary, *args], cwd=directory, text=True)

    types = [
        "uint8",
        "uint16",
        "uint32",
        "uint64",
        "int8",
        "int16",
        "int32",
        "int64",
        "float16",
        "float32",
        "float64",
        "bool",
    ]
    tensors = {t: np.arange(24).astype(t).reshape(2, 3, 4) for t in types}
    tensors.update(
        {
            "empty": np.zeros((0, 5), dtype=np.uint16),
            "scalar": np.array(-13, dtype=np.int8),
            "payloads": np.array([0x7FCABCDE, 0x80000000, 0xFF800000], dtype=np.uint32).view(
                "float32"
            ),
            "layer.bias": np.array([2**64 - 1], dtype="uint64"),
        }
    )
    original = directory / "source.safetensors"
    save_file(tensors, original, metadata={"origin": "python"})
    cli("model", "tensor", "roundtrip", original.name, "copy.safetensors")
    assert original.read_bytes() == (directory / "copy.safetensors").read_bytes()
    lines = ['a = import("source.safetensors").']
    for i, name in enumerate(tensors):
        lines.append(f't{i} = a::("{name}").')
    (directory / "forward.ebo").write_text("\n".join(lines), encoding="utf-8")
    names = [f"t{i}" for i in range(len(tensors))]
    cli("model", "tensor", "export", "forward.ebo", "out.safetensors", *names)
    reread = load_file(directory / "out.safetensors")
    for name, expected in zip(names, tensors.values(), strict=True):
        actual = reread[name]
        assert actual.shape == expected.shape and actual.dtype == expected.dtype
        assert actual.tobytes() == expected.tobytes()
    # Derive the expected raw carriers without consulting Ebo's packed decoder.
    root = Path(__file__).resolve().parents[1]
    reference = (root / "crates/ebo-cli/tests/fixtures/e183/skill.ebo").read_text()
    constants = {}
    for line in reference.splitlines():
        name, expr = line[:-1].split(" = ")
        if "(" not in name and name != "test":
            constants[name] = json.loads(expr)
    cli(
        "model", "tensor",
        "export",
        str(root / "examples/binary/controller.ebo"),
        "skill.safetensors",
        "states",
        "orders",
        "identifiers",
    )
    stored = load_file(directory / "skill.safetensors")
    for name, bits in [("states", 2), ("orders", 3)]:
        table = np.array([constants[name + side] for side in "AB"])
        packed = sum(int(v) << (i * bits) for i, v in enumerate(table.flat))
        assert stored[name].dtype == np.uint8
        assert stored[name].tobytes() == packed.to_bytes(table.size * bits // 8, "little")
    assert stored["identifiers"].tolist() == constants["identifiers"]
    print(f"{len(tensors)} native tensors matched bit for bit, 3 E183 carriers checked")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    with TemporaryDirectory() as temp:
        compare(parser.parse_args().binary.resolve(), Path(temp))
