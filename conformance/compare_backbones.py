"""Optional full-file probe for the local Apprentice MLX registry, without downloading models.

Use the parent environment. Ebo only reads model.safetensors through a
private temporary project. MLX serves as a separate numerical oracle.
"""

import argparse
import base64
import hashlib
import shutil
import tempfile
import time
from pathlib import Path

import numpy as np
import torch
from safetensors import safe_open

from .compare_resident import serve, supply


def checkpoint(name, revision, digest, folder):
    from transdisco.evidence import ROOT

    root = ROOT / "artifacts/occ" / revision / "ready"
    if not root.is_dir():
        root = (
            Path.home()
            / ".cache/huggingface/hub"
            / ("models--" + name.replace("/", "--"))
            / "snapshots"
            / revision
        )
    path = folder / "model.safetensors"
    shutil.copyfile(root / "model.safetensors", path)
    with path.open("rb") as f:
        if hashlib.file_digest(f, "sha256").hexdigest() != digest:
            raise ValueError(f"changed model for {name}")
    return path


def encode(values):
    return {
        "dtype": "Float32",
        "shape": list(values.shape),
        "base64": base64.b64encode(values.astype("<f4").tobytes()).decode("ascii"),
    }


def compare(actual, expected):
    assert actual["dtype"] == "Float32" and actual["shape"] == list(expected.shape)
    values = np.frombuffer(base64.b64decode(actual["base64"], validate=True), dtype="<f4").reshape(
        expected.shape
    )
    np.testing.assert_allclose(values, expected, atol=1e-4, rtol=1e-4)
    return float(np.abs(values - expected).max())


def fixture(file, seed):
    import mlx.core as mx

    rng = np.random.default_rng(seed)
    keys = file.keys()
    layers = [
        k.removesuffix("q_proj.weight")
        for k in keys
        if k.endswith(".q_proj.weight") and k.replace("q_proj.weight", "v_proj.weight") in keys
    ]
    layer = max(layers, key=lambda name: int(name.split(".layers.")[1].split(".")[0]))
    width = file.get_slice(layer + "q_proj.weight").get_shape()[1] * 8
    x = rng.standard_normal((2, width), dtype=np.float32)
    program = f"""
    ...std::prelude.
    ...std::nn::prelude.
    ...std::diff.
    m=src::"./model.safetensors".
    x=observe("input",Float32[2,{width}]).
    """
    refs = []
    for channel in ["q", "v"]:
        prefix = layer + channel + "_proj"
        w = file.get_tensor(prefix + ".weight")
        s = file.get_tensor(prefix + ".scales")
        b = file.get_tensor(prefix + ".biases")
        assert w.dtype == torch.uint32 and s.dtype == b.dtype == torch.bfloat16
        assert s.shape == b.shape == (len(w), width // 64)
        assert w.shape[1] * 8 == width
        dy = rng.standard_normal((2, len(w)), dtype=np.float32)

        def f(t, w=w, s=s, b=b):
            return mx.quantized_matmul(
                t,
                mx.array(w.numpy()),
                mx.array(s.float().numpy()),
                mx.array(b.float().numpy()),
                group_size=64,
                bits=4,
                mode="affine",
                transpose=True,
            )

        y, adjoint = mx.vjp(f, [mx.array(x)], [mx.array(dy)])
        refs.append((channel, encode(dy), np.array(y[0]), np.array(adjoint[0])))
        program += f"""
        {channel}=quantizedWeight(m::"{prefix}.weight",m::"{prefix}.scales",
            biases:m::"{prefix}.biases",groupSize:64).
        project{channel}(u)=linear(u,{channel}).
        dy{channel}=observe("{channel}",Float32[2,{len(w)}],project{channel}(x)).
        """
    program += "answer=[vjp(projectq,x,dyq),vjp(projectv,x,dyv)].\n"
    return program, layer, encode(x), refs


def check(binary, model, source, device, fixtures):
    with serve(binary, source, ["input", "q", "v"], device) as request:
        for i, (_, layer, x, refs) in enumerate(fixtures):
            start = time.perf_counter()
            name = f"probe-{i}"
            state = request("start", name)
            assert state["pending"]["channel"] == "input"
            state = supply(request, state, x)
            forwards = []
            for key, dy, y, _ in refs:
                assert state["pending"]["channel"] == key
                forwards.append(compare(state["pending"]["payload"], y))
                state = supply(request, state, dy)
            assert state["state"] == "done"
            adjoints = [
                compare(data, ref[3]) for data, ref in zip(state["result"], refs, strict=True)
            ]
            work = state["work"]
            assert work["packedProducts"] == work[device + "Products"] == 6, work
            assert work["handles"]["created"] == 2 and work["handles"]["reused"] == 2 * i, work
            assert work["packedUploads"] == (2 if device == "metal" and i == 0 else 0), work
            request("close", name)
            print(
                model,
                layer,
                device,
                i,
                "Q,V rows",
                [v[2].shape[1] for v in refs],
                "max abs y",
                forwards,
                "dx",
                adjoints,
                "uploads",
                work["packedUploads"],
                "seconds",
                round(time.perf_counter() - start, 3),
                flush=True,
            )


def main():
    from prototypes.apprentice.core_transfer.__main__ import MODELS

    parser = argparse.ArgumentParser()
    parser.add_argument("binary", type=Path)
    parser.add_argument("--models", nargs="+", choices=list(MODELS), default=list(MODELS))
    parser.add_argument("--device", choices=["cpu", "metal", "both"], default="both")
    args = parser.parse_args()
    torch.set_num_threads(1)
    devices = ["cpu", "metal"] if args.device == "both" else [args.device]
    for model in args.models:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            path = checkpoint(*MODELS[model], root)
            with safe_open(path, framework="pt") as file:
                fixtures = [fixture(file, seed) for seed in [19, 20]]
            source = root / "main.ebo"
            source.write_text(fixtures[0][0])
            for device in devices:
                check(args.binary.resolve(), model, source, device, fixtures)


if __name__ == "__main__":
    main()
