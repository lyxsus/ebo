"""CPU inference for the dense tensor subset of Ebo. See docs/transformers.md."""

import argparse
import json
import math
import operator
from contextlib import ExitStack
from pathlib import Path

import torch
from lark import Token
from safetensors import safe_open
from torch.nn import functional as F

from grammar import parse


class Checkpoint(ExitStack):
    """Read local files lazily, retaining only requested FP32 parameters per expression."""

    def __init__(self, root):
        super().__init__()
        self.config = json.loads((root / "config.json").read_text())
        index = root / "model.safetensors.index.json"
        self.mapping = json.loads(index.read_text())["weight_map"] if index.exists() else None
        self.root = root
        self.files = {}

    def __getitem__(self, key):
        name = self.mapping[key] if self.mapping is not None else "model.safetensors"
        if Path(name).name != name or not name.endswith(".safetensors"):
            raise ValueError(f"Invalid checkpoint shard {name}")
        if name not in self.files:
            self.files[name] = self.enter_context(safe_open(self.root / name, framework="pt"))
        return self.files[name].get_tensor(key).float()


def causal_mask(x):
    mask = torch.ones(x.shape[-2:], dtype=torch.bool).triu(1)
    return x.masked_fill(mask, -torch.inf)


def gelu_new(x):
    return 0.5 * x * (1 + torch.tanh(math.sqrt(2 / math.pi) * (x + 0.044715 * x.pow(3.0))))


def reshape(x, dims):
    if any(int(d) != d for d in dims):
        raise ValueError("Nonintegral dimension")
    return x.reshape([int(d) for d in dims])


def repeat_axis(x, count, axis):
    if int(count) != count:
        raise ValueError("Nonintegral repetition count")
    return x.repeat_interleave(int(count), dim=axis)


OPS = {
    "meanLast": lambda x: x.mean(-1, keepdim=True),
    "rsqrt": torch.rsqrt,
    "silu": F.silu,
    "sin": torch.sin,
    "cos": torch.cos,
    "toFloat32": lambda x: x.float(),
    "concatLast": lambda x, y: torch.cat((x, y), dim=-1),
    "repeatAxis": repeat_axis,
    "format": lambda *xs: "".join(map(str, xs)),
    "count": len,
    "arange": torch.arange,
    "gather": lambda x, ids: x.index_select(0, ids),
    "reshape": reshape,
    "transpose": torch.transpose,
    "chunk": lambda x, n: x.chunk(n, dim=-1),
    "addmm": torch.addmm,
    "sqrt": math.sqrt,
    "geluNew": gelu_new,
    "layerNorm": lambda x, w, b, e: F.layer_norm(x, w.shape, w, b, e),
    "causalMask": causal_mask,
    "softmax": lambda x: x.softmax(-1),
}
BINARY = {
    "contract": operator.matmul,
    "plus": operator.add,
    "minus": operator.sub,
    "multiply": operator.mul,
    "divide": operator.truediv,
    "power": operator.pow,
}


def identifier(node):
    if isinstance(node, Token) or node.data != "ref":
        raise ValueError("Expected a simple name")
    return str(node.children[0])


class Program:
    def __init__(self, source):
        self.defs = {}
        for stmt in parse(source).children:
            if stmt.data != "definition" or len(stmt.children) != 2:
                raise ValueError("Only untyped definitions are supported")
            head, body = stmt.children
            args = None
            if head.data == "call":
                head, *params = head.children
                args = list(map(identifier, params))
                if len(set(args)) != len(args):
                    raise ValueError("Repeated argument")
            name = identifier(head)
            if name in self.defs:
                raise ValueError(f"Duplicate definition {name}")
            self.defs[name] = (args, body)

    @torch.inference_mode()
    def run(self, tokens, weights, config, trace=None, select="logits"):
        def iterate(x, count, fn):
            for i in range(count):
                if trace is not None:
                    trace.append(x)
                x = fn(x, i)
            return x

        values = dict(
            OPS,
            tokens=torch.tensor(tokens, dtype=torch.long),
            weights=weights,
            config=config,
            iterate=iterate,
        )

        def resolve(name, local):
            if name in local:
                return local[name]
            if name in values:
                return values[name]
            args, body = self.defs[name]
            if args is None:
                result = evaluate(body, {})
            else:

                def result(*inputs):
                    return evaluate(body, dict(zip(args, inputs, strict=True)))

            values[name] = result
            return result

        def evaluate(node, local):
            if isinstance(node, Token):
                if node.type not in ("NUMBER", "STRING"):
                    raise ValueError(f"Unsupported literal {node}")
                return json.loads(node)
            op = node.data
            parts = node.children
            if op == "ref":
                return resolve(identifier(node), local)
            if op == "lookup":
                return evaluate(parts[0], local)[evaluate(parts[1], local)]
            args = [evaluate(p, local) for p in parts]
            if op == "negative":
                return -args[0]
            if op == "grouped":
                return args[0]
            if op == "list_expr":
                return args
            if op == "index":
                return args[0][args[1] if len(args) == 2 else tuple(args[1:])]
            if op == "call":
                return args[0](*args[1:])
            if op in BINARY:
                return BINARY[op](*args)
            raise ValueError(f"Unsupported tensor expression {op}")

        result = resolve(select, {})
        if trace is not None:
            trace.append(resolve("hidden", {}))
        return result


def main():
    from tokenizers import Tokenizer

    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("program", type=Path)
    cli.add_argument("checkpoint", type=Path)
    cli.add_argument("prompt")
    cli.add_argument("--steps", type=int, default=1)
    cli.add_argument("--threads", type=int, default=4)
    args = cli.parse_args()
    torch.set_num_threads(args.threads)
    program = Program(args.program.read_text())
    tokenizer = Tokenizer.from_file(str(args.checkpoint / "tokenizer.json"))
    ids = tokenizer.encode(args.prompt, add_special_tokens=False).ids
    if not ids or args.steps < 1:
        cli.error("Supply a nonempty prompt and positive step count")
    with Checkpoint(args.checkpoint) as weights:
        for _ in range(args.steps):
            logits = program.run(ids, weights, weights.config)
            ids.append(int(logits[-1].argmax()))
            if ids[-1] == weights.config.get("eos_token_id"):
                break
    print(tokenizer.decode(ids))


if __name__ == "__main__":
    main()
