"""Drive a packed Qwen3 with two observed prefixes and a label for one LoRA update.

The optional real checkpoint uses synthetic prompts. No held-out task data
or network is used. MLX runs separately, after all Ebo workers have exited.
"""

import argparse
import base64
import hashlib
import json
import shutil
import tempfile
import time
from pathlib import Path

import numpy as np
import torch
from safetensors.torch import load_file, save_file

from .compare_affine_decoder import PROGRAM, fixture
from .compare_resident import serve, supply

LABEL = 1
RATE = 0.00001
ORDER = ("qa", "qb", "va", "vb")

FIELDS = [
    "num_attention_heads",
    "num_key_value_heads",
    "head_dim",
    "rms_norm_eps",
    "num_hidden_layers",
    "rope_theta",
]


def source(root, letters, prompts, scale, adapters):
    config = json.loads((root / "config.json").read_text())
    fields = ", ".join(f"{k}:{config[k]}" for k in FIELDS)
    save_file(adapters, str(root / "adapter.safetensors"))
    shutil.copyfile(PROGRAM, root / "qwen.ebo")
    shutil.copyfile(PROGRAM.with_name("adapter-feedback.ebo"), root / "online.ebo")
    text = f"""
    ...std::prelude.
    ...std::nn::prelude.
    ...std::types::{{Int64}}.
    net=src::qwen::decoder(src::"./model.safetensors",({fields})).
    ab=src::"./adapter.safetensors".
    trained=[ab::qa,ab::qb,ab::va,ab::vb].
    table=net::readout({json.dumps(letters)}).
    first=toList(observe("tokens",Int64[{len(prompts[0])}])).
    initial=toList(net::scores(first,table,(enabled:false))).
    second=toList(observe("next",Int64[{len(prompts[1])}],initial)).
    answer=src::online::feedback(net,table,second,trained,{scale},{RATE}).
    """
    path = root / "read.ebo"
    path.write_text(text)
    return path, config["num_hidden_layers"] * 7


def values(field):
    assert field["dtype"] == "Float32"
    return np.frombuffer(base64.b64decode(field["base64"], validate=True), dtype="<f4").reshape(
        field["shape"]
    )


def replay(binary, path, n, device, prompts, repeats):
    # Just enough memory for a whole group-64 Qwen3-4B, including a GPU copy.
    mib = 3584
    output = []
    with serve(binary, path, ["tokens", "next", "label"], device, cache_mib=mib) as request:
        for attempt in range(repeats):
            session = f"pass-{attempt}"
            started = time.perf_counter()
            state = request("start", session)
            assert state["pending"]["channel"] == "tokens"
            mid = supply(request, state, prompts[0])
            assert mid["pending"]["channel"] == "next"
            before = mid["work"]
            assert before["packedProducts"] == n
            assert before["packedUploads"] == (n if device == "metal" and not attempt else 0)
            assert request("inspect", session) == mid
            trained = supply(request, mid, prompts[1])
            assert trained["pending"]["channel"] == "label"
            assert trained["work"]["packedProducts"] == n * 2
            end = supply(request, trained, LABEL)
            assert end["state"] == "done"
            work = end["work"]
            # Seven forward + four reverse contractions to differentiate the
            # last block, then seven more to evaluate the new weights.
            assert work["packedProducts"] == n * 2 + 18, work
            assert work["packedUploads"] == before["packedUploads"]
            handles = work["handles"]
            assert handles["created"] == handles["resident"] == n + 1, handles
            assert handles["reservedBytes"] <= handles["limitBytes"] == mib << 20
            assert work["cpuProducts" if device == "metal" else "metalProducts"] == 0
            feedback = end["result"]["record"]
            scores = np.array(
                [
                    mid["pending"]["payload"],
                    trained["pending"]["payload"],
                    values(feedback["scores"]),
                ]
            )
            assert scores.shape == (3, 8)
            result = (
                scores,
                feedback["loss"],
                *[values(x) for field in ["gradients", "params"] for x in feedback[field]],
            )
            if attempt:
                for actual, expected in zip(result, output[0], strict=True):
                    np.testing.assert_array_equal(actual, expected)
            output.append(result)
            print(
                device,
                "pass",
                attempt,
                "observations",
                3,
                "live tape peak",
                work["peakTapeCells"],
                "seconds",
                round(time.perf_counter() - started, 3),
                "uploads",
                work["packedUploads"],
                "handles",
                handles,
                flush=True,
            )
            request("close", session)
    return output[0]


def tiny(root):
    ref = fixture(root)
    rng = torch.Generator().manual_seed(301)
    a = {
        k: torch.randn(*shape, generator=rng) * 0.08
        for k, shape in [("qa", (64, 2)), ("qb", (2, 64)), ("va", (64, 2)), ("vb", (2, 32))]
    }
    prompts = [[1, 2, 5, 7], [2, 7, 5, 3, 1]]
    letters = [1, 2, 4, 7, 19, 20, 22, 55]
    scale = 3

    def expected():
        baseline = ref(prompts[0])[-1, letters]
        tuned = ref(prompts[1], (scale, a))[-1, letters]
        assert np.max(np.abs(tuned - ref(prompts[1])[-1, letters])) > 1e-3
        tracked = {k: a[k].clone().requires_grad_() for k in ORDER}
        logits = ref(prompts[1], (scale, tracked), tensors=True)[-1, letters]
        loss = torch.nn.functional.cross_entropy(logits, torch.tensor(LABEL))
        grads = torch.autograd.grad(loss, tuple(tracked.values()))
        updated = {k: a[k] - RATE * g for k, g in zip(ORDER, grads, strict=True)}
        after = ref(prompts[1], (scale, updated))[-1, letters]
        return (
            np.stack([baseline, tuned, after]),
            float(loss.detach()),
            *[g.numpy() for g in grads],
            *[updated[k].numpy() for k in ORDER],
        )

    return prompts, letters, scale, a, expected


def real(root, model, run):
    from tokenizers import Tokenizer
    from transdisco.evidence import verify_run

    _, _, params = verify_run(run.resolve(), "APM320")
    _, _, digest = params["checkpoint"]
    for filename in ["model.safetensors", "config.json"]:
        shutil.copyfile(model / filename, root / filename)
    with (root / "model.safetensors").open("rb") as f:
        if hashlib.file_digest(f, "sha256").hexdigest() != digest:
            raise ValueError("Adapter and checkpoint identity mismatch")
    config = json.loads((root / "config.json").read_text())
    assert config["model_type"] == "qwen3" and config["quantization"]["group_size"] == 64
    assert config["quantization"]["bits"] == 4
    layer = config["num_hidden_layers"] - 1
    raw = load_file(run / "trained.safetensors")
    a = {
        axis + part: raw[f"model.layers.{layer}.self_attn.{axis}_proj.lora_{part}"].float()
        for axis in "qv"
        for part in "ab"
    }
    scale = params["scale"]
    sentences = ["Choose a letter:", "Choose another letter:"]
    tok = Tokenizer.from_file(str(model / "tokenizer.json"))
    prompts = [tok.encode(t, add_special_tokens=False).ids for t in sentences]
    actions = [tok.encode(t, add_special_tokens=False).ids for t in "ABCDEFGH"]
    assert all(len(x) == 1 for x in actions)
    letters = [x[0] for x in actions]

    def expected():
        import mlx.core as mx
        from mlx import nn
        from mlx_lm.utils import load_model, load_tokenizer

        oracle, _ = load_model(model, lazy=True, trust_remote_code=False)
        oracle.set_dtype(mx.float32)
        oracle.freeze()
        tokenizer = load_tokenizer(model, {"trust_remote_code": False, "local_files_only": True})
        assert prompts + actions == [
            tokenizer.encode(s, add_special_tokens=False) for s in [*sentences, *"ABCDEFGH"]
        ]
        table = oracle.model.embed_tokens(mx.array(letters))

        def get(ids):
            hidden = oracle.model(mx.array([ids]))[0, -1]
            return np.array(hidden @ table.T)

        class Adapter(nn.Module):
            def __init__(self, base, key):
                super().__init__()
                self.base = base
                self.left = mx.array(a[key + "a"].numpy())
                self.right = mx.array(a[key + "b"].numpy())

            def __call__(self, x):
                return self.base(x) + scale * ((x @ self.left) @ self.right)

        baseline = get(prompts[0])
        control = get(prompts[1])
        attn = oracle.layers[-1].self_attn
        attn.q_proj = Adapter(attn.q_proj, "q")
        attn.v_proj = Adapter(attn.v_proj, "v")
        tuned = get(prompts[1])
        print("eight-action adapter effect", float(np.abs(tuned - control).max()), flush=True)
        assert np.max(np.abs(tuned - control)) > 1e-4

        # MLX's short-sequence SDPA vector kernel returns no logsumexp
        # for the pullback. Freeze the prefix and expand just the last
        # attention into differentiable array operations. Check both ends
        # of the step against the stock Qwen3 forward path.
        prefix = oracle.model.embed_tokens(mx.array([prompts[1]]))
        for block in oracle.layers[:-1]:
            prefix = block(prefix, mask="causal")
        last = oracle.layers[-1]
        z = last.input_layernorm(prefix)
        mx.eval(prefix, z)

        def explicit_scores():
            b, length, _ = z.shape
            h, kv = attn.n_heads, attn.n_kv_heads
            q = attn.q_norm(attn.q_proj(z).reshape(b, length, h, -1))
            k = attn.k_norm(attn.k_proj(z).reshape(b, length, kv, -1))
            v = attn.v_proj(z).reshape(b, length, kv, -1)
            q = attn.rope(q.transpose(0, 2, 1, 3))
            k = mx.repeat(attn.rope(k.transpose(0, 2, 1, 3)), h // kv, axis=1)
            v = mx.repeat(v.transpose(0, 2, 1, 3), h // kv, axis=1)
            logits = (q @ k.swapaxes(-1, -2)) * attn.scale
            index = mx.arange(length)
            masked = mx.where(index[:, None] >= index[None, :], logits, -float("inf"))
            heads = mx.softmax(masked, axis=-1, precise=True) @ v
            hidden = prefix + attn.o_proj(heads.transpose(0, 2, 1, 3).reshape(b, length, -1))
            out = hidden + last.mlp(last.post_attention_layernorm(hidden))
            return oracle.model.norm(out)[0, -1] @ table.T

        np.testing.assert_allclose(np.array(explicit_scores()), tuned, atol=1e-4, rtol=1e-4)

        def objective():
            scores = explicit_scores()
            return mx.logsumexp(scores) - scores[LABEL]

        loss, pull = nn.value_and_grad(attn, objective)()
        grads = []
        updated = []
        for key in ("q_proj", "v_proj"):
            branch = getattr(attn, key)
            for field in ["left", "right"]:
                g = pull[key][field]
                new = getattr(branch, field) - RATE * g
                setattr(branch, field, new)
                grads.append(np.array(g))
                updated.append(np.array(new))
        after = get(prompts[1])
        np.testing.assert_allclose(np.array(explicit_scores()), after, atol=1e-4, rtol=1e-4)
        return np.stack([baseline, tuned, after]), float(loss.item()), *grads, *updated

    return prompts, letters, scale, a, expected


def main():
    p = argparse.ArgumentParser()
    p.add_argument("binary", type=Path)
    p.add_argument("--device", choices=["cpu", "metal", "both"], default="cpu")
    p.add_argument("--mlx", type=Path)
    p.add_argument("--adapter", type=Path)
    p.add_argument("--repeat", type=int, default=2)
    args = p.parse_args()
    if bool(args.mlx) != bool(args.adapter) or args.repeat < 1:
        p.error("Use --mlx and --adapter together. Repeat must be positive.")
    with tempfile.TemporaryDirectory() as folder:
        root = Path(folder)
        prompts, letters, scale, a, expected = (
            real(root, args.mlx, args.adapter) if args.mlx else tiny(root)
        )
        path, n = source(root, letters, prompts, scale, a)
        devices = ["cpu", "metal"] if args.device == "both" else [args.device]
        outputs = {
            dev: replay(args.binary.resolve(), path, n, dev, prompts, args.repeat)
            for dev in devices
        }
        reference = expected()
        for dev, result in outputs.items():
            scores, loss, *parameters = result
            target, expected_loss, *want = reference
            errors = np.abs(scores - target).max(-1)
            worst = [float(np.abs(x - y).max()) for x, y in zip(parameters, want, strict=True)]
            print(
                dev,
                "max error per observation",
                errors,
                "action IDs",
                scores.argmax(-1),
                "loss",
                loss,
                "loss error",
                abs(loss - expected_loss),
                "gradient",
                max(worst[:4]),
                "params",
                max(worst[4:]),
                "entries",
                sum(x.size for x in parameters[:4]),
                flush=True,
            )
            np.testing.assert_allclose(scores, target, atol=2e-3 if args.mlx else 1e-5, rtol=1e-4)
            np.testing.assert_array_equal(scores.argmax(-1), target.argmax(-1))
            np.testing.assert_allclose(
                loss, expected_loss, atol=1e-4 if args.mlx else 1e-5, rtol=1e-4
            )
            for i, (x, y) in enumerate(zip(parameters, want, strict=True)):
                np.testing.assert_allclose(
                    x,
                    y,
                    atol=(3e-4 if args.mlx else 1e-5) if i < 4 else 1e-7,
                    rtol=1e-4 if i < 4 else 1e-6,
                )


if __name__ == "__main__":
    main()
