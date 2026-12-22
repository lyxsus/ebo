"""Compare a complete cached, group-64 Qwen3 Ebo decoder to an independent full pass."""

import argparse
import hashlib
import json
import subprocess
import tempfile
import time
from pathlib import Path

import numpy as np
from safetensors.numpy import load_file

PROGRAM = Path(__file__).resolve().parents[1] / "examples/transformers/qwen3-affine.ebo"


def fixture(root):
    import torch
    from safetensors.torch import save_file

    torch.set_num_threads(1)
    rng = torch.Generator().manual_seed(627)
    config = {
        "vocab_size": 89,
        "hidden_size": 64,
        "num_attention_heads": 4,
        "num_key_value_heads": 2,
        "head_dim": 16,
        "rms_norm_eps": 1e-6,
        "rope_theta": 10000,
        "num_hidden_layers": 2,
        "tie_word_embeddings": True,
        "max_position_embeddings": 64,
        "quantization": {"bits": 4, "group_size": 64, "mode": "affine"},
    }
    raw = {}
    matrices = {}

    def matrix(key, n, k):
        s = (torch.randn(n, k // 64, generator=rng) * 0.015).to(torch.bfloat16)
        b = (-7 * s + torch.randn(n, k // 64, generator=rng) * 0.002).to(torch.bfloat16)
        codes = torch.randint(0, 16, (n, k), generator=rng)
        words = (codes.reshape(n, -1, 8) << (4 * torch.arange(8))).sum(-1).to(torch.uint32)
        raw[key + ".weight"] = words
        raw[key + ".scales"] = s
        raw[key + ".biases"] = b
        matrices[key] = codes * s.float().repeat_interleave(64, 1) + b.float().repeat_interleave(
            64, 1
        )

    def scale(key, width):
        raw[key + ".weight"] = (1 + torch.randn(width, generator=rng) / 16).to(torch.bfloat16)

    matrix("model.embed_tokens", 89, 64)
    scale("model.norm", 64)
    for i in range(2):
        prefix = f"model.layers.{i}."
        for norm in ["input_layernorm", "post_attention_layernorm"]:
            scale(prefix + norm, 64)
        for axis in "qk":
            scale(prefix + "self_attn." + axis + "_norm", 16)
        for axis in "qkvo":
            matrix(prefix + "self_attn." + axis + "_proj", 64 if axis in "qo" else 32, 64)
        matrix(prefix + "mlp.up_proj", 128, 64)
        matrix(prefix + "mlp.gate_proj", 128, 64)
        matrix(prefix + "mlp.down_proj", 64, 128)
    save_file(raw, str(root / "model.safetensors"))
    (root / "config.json").write_text(json.dumps(config))

    def norm(key, x):
        return torch.nn.functional.rms_norm(
            x, (x.shape[-1],), raw[key + ".weight"].float(), config["rms_norm_eps"]
        )

    def reference(tokens, adapter=None, *, tensors=False):
        emb = matrices["model.embed_tokens"]
        x = emb[tokens]
        n = len(tokens)
        inv = 1 / (10000 ** (torch.arange(0, 16, 2) / 16))
        angles = (torch.arange(n)[:, None] * inv).repeat(1, 2)
        for i in range(2):
            prefix = f"model.layers.{i}."
            h = norm(prefix + "input_layernorm", x)

            def heads(axis, h=h, prefix=prefix):
                key = prefix + "self_attn." + axis
                projected = h @ matrices[key + "_proj"].T
                if adapter is not None and axis in "qv" and prefix == "model.layers.1.":
                    scale, weights = adapter
                    projected = projected + scale * (
                        (h @ weights[axis + "a"]) @ weights[axis + "b"]
                    )
                v = projected.view(n, -1, 16).transpose(0, 1)
                if axis == "v":
                    return v
                z = norm(key + "_norm", v)
                return z * angles.cos() + torch.cat((-z[..., 8:], z[..., :8]), -1) * angles.sin()

            q, k, v = map(heads, "qkv")
            update = torch.nn.functional.scaled_dot_product_attention(
                q, k.repeat_interleave(2, 0), v.repeat_interleave(2, 0), is_causal=True
            )
            x = x + update.transpose(0, 1).reshape(n, -1) @ matrices[prefix + "self_attn.o_proj"].T
            h = norm(prefix + "post_attention_layernorm", x)
            gate = torch.nn.functional.silu(h @ matrices[prefix + "mlp.gate_proj"].T)
            x = (
                x
                + (gate * (h @ matrices[prefix + "mlp.up_proj"].T))
                @ matrices[prefix + "mlp.down_proj"].T
            )
        logits = norm("model.norm", x) @ emb.T
        return logits if tensors else logits.numpy()

    return reference


def mlx_reference(root):
    import mlx.core as mx
    from mlx_lm.utils import load_model

    model, config = load_model(root, lazy=True, trust_remote_code=False)
    assert config["model_type"] == "qwen3"
    # Match Ebo FP32 arithmetic. No change to integer codes.
    model.set_dtype(mx.float32)
    return lambda ids: np.array(model(mx.array([ids]))[0])


def run(binary, root, device, prompt, steps, output, chunk=None):
    source = ["--prompt", prompt] if isinstance(prompt, str) else [json.dumps(prompt)]
    command = [
        binary,
        "model",
        "generate",
        PROGRAM,
        root,
        *source,
        "--steps",
        str(steps),
        "--device",
        device,
        "--kv-cache",
        "--plan",
        "--logits",
        output,
    ]
    if chunk:
        command += ["--prefill-chunk", str(chunk)]
    started = time.perf_counter()
    result = json.loads(subprocess.check_output(command))
    print(device, "decode seconds", round(time.perf_counter() - started, 3), result, flush=True)
    layers = json.loads((root / "config.json").read_text())["num_hidden_layers"]
    expected = 7 * layers + 1
    work = result["plan"]["operations"]
    assert len(result["generated"]) == steps
    n = len(result["tokens"]) - steps
    passes = steps
    if chunk:
        prefill = (n + chunk - 1) // chunk
        assert result["plan"]["prefill"] == {"chunk": chunk, "passes": prefill}
        passes += prefill - 1
    assert work["packedProducts"] == passes * expected
    assert work["packedHandles.created"] == expected
    assert work["packedHandles.reused"] == passes * (expected + 1) - expected
    assert work["packedUploads"] == (expected if device == "metal" else 0)
    return result, load_file(output)["logits"]


def check(reference, result, logits, atol):
    prefix = result["tokens"][: -len(result["generated"])]
    for i, token in enumerate(result["generated"]):
        want = reference(prefix)
        if i == 0:
            assert want.shape == logits.shape
            print(
                "checked prefill",
                want.shape,
                "max abs error",
                float(np.abs(logits - want).max()),
                flush=True,
            )
            np.testing.assert_array_equal(logits.argmax(-1), want.argmax(-1))
            np.testing.assert_allclose(logits, want, atol=atol, rtol=1e-4)
        assert token == int(want[-1].argmax()), (token, want[-1].argmax())
        prefix.append(token)
    print("matched IDs", result["generated"], flush=True)


def main():
    p = argparse.ArgumentParser()
    p.add_argument("binary", type=Path)
    p.add_argument("--device", choices=["cpu", "metal", "both"], default="cpu")
    p.add_argument("--mlx", type=Path, help="optional local MLX Qwen3 checkpoint")
    p.add_argument("--sha256", help="expected model.safetensors digest for --mlx")
    p.add_argument("--prefill-chunk", type=int, help="explicit prompt chunk size")
    p.add_argument("--prompt", help="optional prompt for archived Qwen3")
    args = p.parse_args()
    if args.prompt and not args.mlx:
        p.error("--prompt requires --mlx")
    if args.prefill_chunk is not None and args.prefill_chunk < 1:
        p.error("--prefill-chunk must be positive")
    devices = ["cpu", "metal"] if args.device == "both" else [args.device]
    with tempfile.TemporaryDirectory() as tmp:
        scratch = Path(tmp)
        root = args.mlx or scratch
        if args.mlx:
            with (root / "model.safetensors").open("rb") as f:
                if not args.sha256 or hashlib.file_digest(f, "sha256").hexdigest() != args.sha256:
                    raise ValueError("Expected --sha256 matching the local checkpoint")
            prompt = args.prompt or "The capital of France is"
            steps = 2
        else:
            tiny = fixture(root)
            prompt = [7, 7, 15, 38, 42]
            steps = 3
        # Avoid keeping two full-size models resident concurrently.
        outputs = [
            run(
                args.binary.resolve(),
                root,
                device,
                prompt,
                steps,
                scratch / f"{device}.safetensors",
                args.prefill_chunk,
            )
            for device in devices
        ]
        if not args.mlx and not args.prefill_chunk:
            for device, (expected, full) in zip(devices, outputs, strict=True):
                split, actual = run(
                    args.binary.resolve(),
                    root,
                    device,
                    prompt,
                    steps,
                    scratch / f"{device}.split",
                    2,
                )
                np.testing.assert_allclose(actual, full, atol=2e-6, rtol=1e-5)
                assert split["generated"] == expected["generated"]
            # Declared packing metadata must not be silently ignored.
            config = json.loads((root / "config.json").read_text())
            for field, bad in [("bits", 8), ("group_size", 128), ("mode", "mxfp4")]:
                altered = dict(config, quantization={**config["quantization"], field: bad})
                (root / "config.json").write_text(json.dumps(altered))
                probe = subprocess.run(
                    [
                        args.binary,
                        "model",
                        "generate",
                        PROGRAM,
                        root,
                        json.dumps(prompt),
                        "--steps",
                        "1",
                        "--kv-cache",
                    ],
                    check=False,
                    capture_output=True,
                    text=True,
                )
                assert probe.returncode and "affine 4-bit" in probe.stderr, probe
            (root / "config.json").write_text(json.dumps(config))
        reference = mlx_reference(root) if args.mlx else tiny
        for result, logits in outputs:
            check(reference, result, logits, 2e-3 if args.mlx else 2e-5)


if __name__ == "__main__":
    main()
