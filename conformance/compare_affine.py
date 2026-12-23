"""Forward and reverse packed Q4 comparisons. MLX is an optional oracle only."""

import argparse
import json
import subprocess
from pathlib import Path
from tempfile import TemporaryDirectory

import torch
from safetensors.torch import save_file

SOURCE = """
{ toList } = std::tensor.
{ lora, quantizedWeight } = std::nn.
{ vjp } = std::diff.
m = src::"./projection.safetensors".
q = quantizedWeight(m::"proj.weight", m::"proj.scales", offsets: m::"proj.biases", groupSize: 64).
p = [m::x,m::a,m::b].
f(t) = lora(t[0],q,t[1],t[2],m::scale[0]).
pull = vjp(f,p,m::dy).
test = [toList(f(p)),toList(pull[0]),toList(pull[1]),toList(pull[2])].
"""


def run(binary, device, tensors, source):
    with TemporaryDirectory() as directory:
        path = Path(directory) / "project.ebo"
        path.write_text(source)
        save_file(
            {k: v.detach().contiguous() for k, v in tensors.items()},
            str(path.with_name("projection.safetensors")),
        )
        cmd = [
            binary,
            "run",
            "--device",
            device,
            "--checked",
            "--offline",
            "--json",
            "--select",
            "test",
            path,
        ]
        doc = json.loads(subprocess.check_output(cmd))
        return doc["values"]["test"], doc["device"][0]


def projection(binary, device, words, scales, offsets, x, a, b, scale, dy, reference):
    """Original U32 and BF16/F16/F32 tensors cross the boundary unchanged."""
    result, work = run(
        binary,
        device,
        {
            "x": x,
            "a": a,
            "b": b,
            "scale": torch.tensor([scale], dtype=torch.float32),
            "dy": dy,
            "proj.weight": words,
            "proj.scales": scales,
            "proj.biases": offsets,
        },
        SOURCE,
    )
    assert work["packedProducts"] == 3, work
    assert work["cpuProducts" if device == "metal" else "metalProducts"] == 0, work
    assert work[device + "Products"] > 0, work
    errors = []
    for values, want in zip(result, reference, strict=True):
        actual = torch.tensor(values, dtype=torch.float32)
        torch.testing.assert_close(actual, want, atol=1e-4, rtol=1e-4)
        errors.append(float((actual - want.detach()).abs().max()))
    return errors, work


def second_order(binary, device, words, s, b, w, x, a, r, dy, rng):
    """One loss combines dynamic inputs, immutable packed weights, adapters and chunk replay."""
    gain = torch.randn(128, generator=rng, requires_grad=True)
    point = (gain, a, r)
    direction = tuple(torch.randn(v.shape, generator=rng) * 0.1 for v in point)
    z = x * gain
    value = ((z @ w.T + 8 * ((z @ a) @ r) - dy) ** 2).mean()
    g = torch.autograd.grad(value, point, create_graph=True)
    h = torch.autograd.grad(g, point, direction)
    source = """
    ...std::prelude.
    ...std::nn::prelude.
    ...std::diff.
    ...std::math::{square}.
    m=src::"./projection.safetensors".
    base=quantizedWeight(m::words,m::scales,offsets:m::biases,groupSize:64).
    score(p,d)=lora(d::x*p::params[0],p::q,p::params[1],p::params[2],8).
    loss(p,d)=mean(square(score(p,d)-d::y)).
    f(t)=batchMean(loss,(params:t,q:base),(x:m::x,y:m::y),chunkSize:2).
    params=[m::gain,m::a,m::b].
    direction=[m::dg,m::da,m::db].
    vg=valueAndGrad(f,params).
    h=hvp(f,params,direction).
    v=vjp(gradient(f),params,direction).
    test=[vg[0],map(toList,vg[1]),map(toList,h),map(toList,v)].
    """
    (loss, grads, forward, reverse), work = run(
        binary,
        device,
        {
            "words": words,
            "scales": s,
            "biases": b,
            "x": x,
            "y": dy,
            "gain": gain,
            "a": a,
            "b": r,
            **dict(zip(["dg", "da", "db"], direction, strict=True)),
        },
        source,
    )
    torch.testing.assert_close(torch.tensor(loss), value, atol=1e-6, rtol=1e-5)
    worst = 0.0
    for result, expected in [(grads, g), (forward, h), (reverse, h)]:
        for row, ref in zip(result, expected, strict=True):
            actual = torch.tensor(row)
            torch.testing.assert_close(actual, ref, atol=2e-6, rtol=1e-4)
            worst = max(worst, float((actual - ref.detach()).abs().max()))
    assert work["chunks"] == 10 and work["packedProducts"] > 10, work
    assert work["packedUploads"] == (1 if device == "metal" else 0), work
    assert work["cpuProducts" if device == "metal" else "metalProducts"] == 0, work
    print(s.dtype, "chunked LoRA gradient and both second-order actions", worst, work, flush=True)


def synthetic(binary, device):
    rng = torch.Generator().manual_seed(119)
    codes = torch.randint(0, 16, (9, 128), generator=rng)
    words = (codes.reshape(9, 16, 8) << (4 * torch.arange(8))).sum(-1).to(torch.uint32)
    for dtype in [torch.bfloat16, torch.float16, torch.float32]:
        s = (torch.randn(9, 2, generator=rng) / 32).to(dtype)
        b = (torch.randn(9, 2, generator=rng) / 16).to(dtype)
        w = codes * s.float().repeat_interleave(64, 1) + b.float().repeat_interleave(64, 1)
        inputs = [
            (torch.randn(*shape, generator=rng) * 0.02).requires_grad_()
            for shape in [(3, 128), (128, 4), (4, 9)]
        ]
        x, a, r = inputs
        dy = torch.randn(3, 9, generator=rng)
        y = x @ w.T + 8 * ((x @ a) @ r)
        ref = (y, *torch.autograd.grad(y, inputs, dy))
        errors, _ = projection(binary, device, words, s, b, x, a, r, 8, dy, ref)
        print(dtype, "max absolute errors [y, dx, dA, dB]", errors, flush=True)
        second_order(
            binary, device, words, s, b, w, x, a, r, dy, torch.Generator().manual_seed(721)
        )


def packing(binary, device):
    """Optional comparison with the installed MLX encoder on fixed inputs."""
    import mlx.core as mx
    import numpy as np

    rng = torch.Generator().manual_seed(128)
    x = torch.randn(512, 128, generator=rng)
    # These exact half bins provoke a real CPU/Metal rounding difference.
    x[0, :64] = torch.tensor([-7, 8, -6.5, 2.5, 3.5, -3.5, 0, 0.5]).repeat(8)
    x[1] = torch.linspace(-7.5, 7.5, 64).repeat(2)
    x[2, :64] = torch.linspace(-1e-8, 1e-8, 64)
    x[3] = torch.linspace(0.5, 1.5, 128)
    x[4] = torch.linspace(-0.3, 0.2, 128)
    x[5] = torch.linspace(1.01, 1.02, 128)
    x[6] = torch.linspace(-1000, 1000, 128)
    x[7] = torch.linspace(-1e-5, 1e-5, 128)
    x[8:11] = torch.tensor([0.0, 2.0, -2.0])[:, None]
    x[11] = torch.linspace(-6.5, 8.5, 64).repeat(2)
    source = """
    m=import("./projection.safetensors").
    q=quantize(m::x,Int4,groupSize:64,rounding:"POLICY").
    test=[toList(q::codes),toList(q::scales),toList(q::offsets)].
    """
    for dtype, kind in [
        (torch.float32, mx.float32),
        (torch.bfloat16, mx.bfloat16),
        (torch.float16, mx.float16),
    ]:
        data = x.to(dtype)
        for target, policy in [(mx.cpu, "nearestEven"), (mx.gpu, "nearestAway")]:
            got, _ = run(binary, device, {"x": data}, source.replace("POLICY", policy))
            with mx.stream(target):
                weights = mx.array(data.float().numpy(), dtype=kind)
                q, s, b = mx.quantize(weights, bits=4, group_size=64, mode="affine")
                np.testing.assert_array_equal(got[0], np.array(q))
                for actual, expected in zip(got[1:], [s, b], strict=True):
                    np.testing.assert_array_equal(actual, np.array(expected.astype(mx.float32)))
            print(dtype, target, policy, q.size, "words and metadata passed", flush=True)


# Keep the pre-migration control independent of the live application.
TILED = """
m = import("./projection.safetensors").
broadcastGroups(x) = reshape(x,[count(x),count(x[0]),1]).
affine(c,s,b) = reshape(c*broadcastGroups(s)+broadcastGroups(b),[count(c),count(c[0])*64]).
project(p,w,scale) = lora(p[0],w,p[1],p[2],scale).
pull(p,w,scale,dy) = vjp(q => project(q,w,scale),p,dy).
projection(p,w,scale,dy) = [toList(project(p,w,scale)),map(x => toList(x),pull(p,w,scale,dy))].
test = projection([m::x,m::a,m::b],affine(m::codes,m::scales,m::offsets),m::scale[0],m::dy).
"""


def tiled(binary, x, words, scales, biases, a, b, scale, dy):
    """Host nibble expansion and a dense Ebo VJP on balanced output tiles."""
    rows, width = words.shape[0], words.shape[1] * 8
    # Every tile must retain at least rank rows, including the final one.
    max_rows = 1048576 // width
    if max_rows < 1:
        raise ValueError("Projection exceeds Ebo tile width")
    tiles = (rows + max_rows - 1) // max_rows
    if rows // tiles < a.shape[1]:
        raise ValueError("Projection rank exceeds a balanced Ebo tile")
    dx = torch.zeros_like(x, dtype=torch.float32)
    da = torch.zeros_like(a, dtype=torch.float32)
    outputs = []
    db = []
    for i in range(tiles):
        span = slice(i * rows // tiles, (i + 1) * rows // tiles)
        block = words[span].long()
        codes = ((block[..., None] >> torch.arange(0, 32, 4)) & 15).reshape(len(block), -1, 64)
        data = {
            "x": x,
            "codes": codes,
            "scales": scales[span],
            "offsets": biases[span],
            "a": a,
            "b": b[:, span],
            "dy": dy[:, span],
        }
        data["scale"] = torch.tensor([scale], dtype=torch.float32)
        result, work = run(
            binary, "cpu", {k: v.detach().float().clone() for k, v in data.items()}, TILED
        )
        assert work["packedProducts"] == 0, work
        values, grads = result
        gx, ga, gb = [torch.tensor(g, dtype=torch.float32) for g in grads]
        dx += gx
        da += ga
        db.append(gb)
        outputs.append(torch.tensor(values, dtype=torch.float32))
    return torch.cat(outputs, 1), dx, da, torch.cat(db, 1)


def archived(binary, device, folder, bridge):
    """Read-only optional APM320 contract. Requires the adjacent project's environment."""
    from safetensors import safe_open
    from safetensors.torch import load_file
    from transdisco.evidence import ROOT, sha256, verify_run

    if not bridge:
        import mlx.core as mx
        import numpy as np

    _, _, cfg = verify_run(folder.resolve(), "APM320")
    name, revision, digest = cfg["checkpoint"]
    path = ROOT / "artifacts/occ" / revision / "ready"
    if not path.exists():
        path = (
            Path.home()
            / ".cache/huggingface/hub"
            / ("models--" + name.replace("/", "--"))
            / "snapshots"
            / revision
        )
    model = path / "model.safetensors"
    if sha256(model) != digest:
        raise ValueError("Base model bytes changed")
    adapter = load_file(folder / "trained.safetensors")
    rng = torch.Generator().manual_seed(19)
    keys = sorted(k.removesuffix(".lora_a") for k in adapter if k.endswith(".lora_a"))
    assert keys, "missing adapters"
    with safe_open(model, framework="pt") as archive:
        for key in keys:
            a = adapter[key + ".lora_a"].float()
            b = adapter[key + ".lora_b"].float()
            words = archive.get_tensor(key + ".weight")
            scales = archive.get_tensor(key + ".scales")
            offsets = archive.get_tensor(key + ".biases")
            x = torch.randn((2, len(a)), generator=rng)
            dy = torch.randn((2, b.size(1)), generator=rng)

            def mlx_pass(x, a, b, words=words, scales=scales, offsets=offsets):
                base = mx.quantized_matmul(
                    x,
                    mx.array(words.numpy()),
                    mx.array(scales.float().numpy()),
                    mx.array(offsets.float().numpy()),
                    transpose=True,
                    group_size=64,
                    bits=4,
                )
                return base + cfg["scale"] * ((x @ a) @ b)

            if bridge:
                ref = tiled(binary, x, words, scales, offsets, a, b, cfg["scale"], dy)
            else:
                outputs, grads = mx.vjp(
                    mlx_pass, [mx.array(v.numpy()) for v in (x, a, b)], [mx.array(dy.numpy())]
                )
                ref = [torch.tensor(np.array(v)) for v in [*outputs, *grads]]
            errors, work = projection(
                binary, device, words, scales, offsets, x, a, b, cfg["scale"], dy, ref
            )
            print(folder.name, key, tuple(words.shape), scales.dtype, errors, work, flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("binary", type=Path)
    parser.add_argument("--device", choices=("cpu", "metal"), default="cpu")
    parser.add_argument("--mlx", action="store_true")
    parser.add_argument("--archives", nargs="+", type=Path, default=[])
    parser.add_argument(
        "--bridge",
        action="store_true",
        help="compare archives to Apprentice's tiled CPU bridge instead of MLX",
    )
    args = parser.parse_args()
    if args.bridge and (not args.archives or args.mlx):
        parser.error("--bridge requires --archives and cannot be combined with --mlx")
    if args.archives:
        print("projection reference", "tiled Ebo" if args.bridge else "MLX", flush=True)
    torch.set_num_threads(1)
    synthetic(args.binary.resolve(), args.device)
    if args.mlx:
        packing(args.binary.resolve(), args.device)
    for folder in args.archives:
        archived(args.binary.resolve(), args.device, folder, args.bridge)
