"""Offline single-sequence decoder benchmark. Run each engine/device in its own process."""

import argparse
import json
import os
import time
from pathlib import Path

now = time.perf_counter
os.environ.update(HF_HUB_OFFLINE="1", TOKENIZERS_PARALLELISM="false")
IDS = {
    "gpt2": [464, 3139, 286, 4881, 318, 262, 3139, 286],
    "qwen3": [785, 6722, 315, 9625, 374, 12095, 13, 785],
}


def time_cases(args, forward, fresh, elapsed, mode):
    ids = IDS[args.model]
    for cached in [True] if "int8" in mode or mode == "-eager" else [True, False]:
        label = (
            f"{args.model}-{args.engine}-{args.device}-" + ("cache" if cached else "full") + mode
        )
        path = args.out / (label + ".jsonl")
        with path.open("x") as f:
            for rep in range(1 + args.reps):
                rows = []
                cache = None
                for i in range(4):
                    end = len(ids) - 3 + i
                    current = ids[end - 1 : end] if cached and i else ids[:end]
                    start = now()
                    if cached and not i:
                        cache = fresh()
                    prediction, cache = forward(current, cache, cached)
                    rows.append({"ms": (now() - start) * 1000, "id": prediction})
                print(json.dumps({"rep": rep, "load": elapsed, "steps": rows}), file=f, flush=True)
        print(label, rows, flush=True)


def mlx_run(args):
    import mlx.core as mx
    from mlx import nn
    from mlx_lm.models.cache import make_prompt_cache
    from mlx_lm.utils import load_model

    mx.set_default_device(mx.cpu if args.device == "cpu" else mx.gpu)
    mx.set_cache_limit(256 * 1024**2)
    start = now()
    model, _ = load_model(args.folder, lazy=True)
    model.set_dtype(mx.float32)
    model.eval()
    mx.eval(model.parameters())
    mx.synchronize()
    elapsed = now() - start

    def forward(tokens, cache, cached):
        logits = model(mx.array([tokens]), cache=cache)
        best = mx.argmax(logits[0, -1])
        mx.eval(best)
        mx.synchronize()
        return int(best.item()), cache

    time_cases(args, forward, lambda: make_prompt_cache(model), elapsed, "")
    # Same model, replace only the attention implementation for this process.
    from importlib import import_module

    module = import_module("mlx_lm.models." + args.model)

    def eager(q, k, v, cache, scale, mask):
        copies = q.shape[1] // k.shape[1]
        if copies > 1:
            k = mx.repeat(k, copies, axis=1)
            v = mx.repeat(v, copies, axis=1)
        scores = (q * scale) @ k.swapaxes(-1, -2)
        if isinstance(mask, str):
            assert mask == "causal"
            mask = (
                mx.arange(k.shape[-2])
                <= mx.arange(q.shape[-2])[:, None] + k.shape[-2] - q.shape[-2]
            )
        if mask is not None:
            scores = mx.where(mask, scores, -mx.inf) if mask.dtype == mx.bool_ else scores + mask
        return mx.softmax(scores, axis=-1) @ v

    original = module.scaled_dot_product_attention
    try:
        module.scaled_dot_product_attention = eager
        time_cases(args, forward, lambda: make_prompt_cache(model), elapsed, "-eager")
    finally:
        module.scaled_dot_product_attention = original
    start = now()
    nn.quantize(
        model, bits=8, group_size=64, class_predicate=lambda path, m: isinstance(m, nn.Linear)
    )
    mx.eval(model.parameters())
    mx.synchronize()
    time_cases(args, forward, lambda: make_prompt_cache(model), elapsed + now() - start, "-int8")


def torch_run(args):
    import torch
    from transformers import AutoModelForCausalLM
    from transformers.pytorch_utils import Conv1D

    torch.set_num_threads(4)
    device = "cpu" if args.device == "cpu" else "mps"
    sync = torch.mps.synchronize if device == "mps" else lambda: None
    start = now()
    model = (
        AutoModelForCausalLM.from_pretrained(
            args.folder, local_files_only=True, dtype=torch.float32, attn_implementation="sdpa"
        )
        .eval()
        .to(device)
    )
    sync()
    elapsed = now() - start

    def forward(tokens, cache, cached):
        result = model(
            torch.tensor([tokens], device=device), use_cache=cached, past_key_values=cache
        )
        best = result.logits[0, -1].argmax()
        sync()
        return int(best.item()), result.past_key_values if cached else None

    with torch.inference_mode():
        time_cases(args, forward, lambda: None, elapsed, "")
        model.set_attn_implementation("eager")
        time_cases(args, forward, lambda: None, elapsed, "-eager")
        model.set_attn_implementation("sdpa")

        class ByteLinear(torch.nn.Module):
            def __init__(self, layer):
                super().__init__()
                w = layer.weight.T.contiguous() if isinstance(layer, Conv1D) else layer.weight
                self.s = w.abs().amax(dim=1) / 127
                self.s[self.s == 0] = 1
                self.w = (w / self.s[:, None]).round().clamp(-127, 127).to(torch.int8)
                self.bias = layer.bias

            def forward(self, x):
                y = torch._weight_int8pack_mm(x.reshape(-1, x.shape[-1]), self.w, self.s)
                if self.bias is not None:
                    y = y + self.bias
                return y.reshape(*x.shape[:-1], -1)

        start = now()
        count = 0
        for name in [
            name
            for name, m in model.named_modules()
            if isinstance(m, (Conv1D, torch.nn.Linear)) and name != "lm_head"
        ]:
            model.set_submodule(name, ByteLinear(model.get_submodule(name)))
            count += 1
        assert count == {"gpt2": 48, "qwen3": 196}[args.model]
        sync()
        time_cases(args, forward, lambda: None, elapsed + now() - start, "-int8")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("out", type=Path)
    parser.add_argument("model", choices=IDS)
    parser.add_argument("folder", type=Path)
    parser.add_argument("engine", choices=["torch", "mlx"])
    parser.add_argument("device", choices=["cpu", "metal"])
    parser.add_argument("--reps", type=int, default=3)
    a = parser.parse_args()
    (torch_run if a.engine == "torch" else mlx_run)(a)
