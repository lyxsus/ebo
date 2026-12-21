"""Compare local Ebo programs with an independent eager Transformers forward pass."""

import argparse
import json
from pathlib import Path

import torch
from transformers import AutoModelForCausalLM

from tensor_run import Checkpoint, Program


def verify(program, root, cases):
    model = AutoModelForCausalLM.from_pretrained(
        root, local_files_only=True, dtype=torch.float32, attn_implementation="eager"
    ).eval()
    references = []
    with torch.inference_mode():
        for ids in cases:
            out = model(torch.tensor([ids]), use_cache=False, output_hidden_states=True)
            references.append(([x[0] for x in out.hidden_states], out.logits[0]))
    del model
    with Checkpoint(root) as weights:
        for ids, (expected, ref) in zip(cases, references, strict=True):
            trace = []
            logits = program.run(ids, weights, weights.config, trace)
            pairs = list(zip(trace, expected, strict=True))
            errors = [float((a - b).abs().max()) for a, b in pairs]
            print(
                json.dumps(
                    {
                        "tokens": ids,
                        "hidden_states": len(trace),
                        "max_hidden": max(errors),
                        "max_logits": float((logits - ref).abs().max()),
                        "top1": logits.argmax(-1).tolist(),
                        "matches": int((logits.argmax(-1) == ref.argmax(-1)).sum()),
                    }
                ),
                flush=True,
            )
            for a, b in [*pairs, (logits, ref)]:
                torch.testing.assert_close(a, b, atol=1e-4, rtol=1e-5)
            torch.testing.assert_close(logits.argmax(-1), ref.argmax(-1))


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("program", type=Path)
    cli.add_argument("checkpoint", type=Path)
    args = cli.parse_args()
    torch.set_num_threads(4)
    verify(
        Program(args.program.read_text()),
        args.checkpoint,
        [[42], [15496, 11, 995, 0], [1, 31, 31, 0, 2026, 13, 8, 345, 19]],
    )
