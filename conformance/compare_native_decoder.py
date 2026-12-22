"""Opt-in local comparison of native Ebo and Hugging Face eager CPU inference."""

import argparse
import json
import subprocess
import tempfile
from pathlib import Path

import torch
from safetensors.torch import load_file
from tokenizers import Tokenizer
from transformers import AutoModelForCausalLM


def compare(binary, source, folder, prompt, steps):
    tokenizer = Tokenizer.from_file(str(folder / "tokenizer.json"))
    ids = tokenizer.encode(prompt, add_special_tokens=False).ids
    with tempfile.TemporaryDirectory() as tmp:
        path = Path(tmp) / "logits.safetensors"
        output = subprocess.check_output(
            [
                binary,
                "model",
                "generate",
                source,
                folder,
                "--prompt",
                prompt,
                "--steps",
                str(steps),
                "--logits",
                path,
            ]
        )
        native = json.loads(output)
        actual = load_file(str(path))["logits"]
    model = AutoModelForCausalLM.from_pretrained(
        folder, local_files_only=True, dtype=torch.float32, attn_implementation="eager"
    ).eval()
    expected = ids.copy()
    with torch.inference_mode():
        for i in range(steps):
            logits = model(torch.tensor([expected]), use_cache=False).logits[0]
            if i == 0:
                error = float((actual - logits).abs().max())
                print("shape", tuple(actual.shape), "max absolute error", error, flush=True)
                torch.testing.assert_close(actual, logits, atol=0.002, rtol=1e-4)
                torch.testing.assert_close(actual.argmax(-1), logits.argmax(-1))
            token = int(logits[-1].argmax())
            expected.append(token)
            eos = model.config.eos_token_id
            if token in (eos if isinstance(eos, list) else [eos]):
                break
    assert native["tokens"] == expected, (native["tokens"], expected)
    assert native["generated"] == expected[len(ids) :]
    assert native["text"] == tokenizer.decode(expected)
    print("Matched", native["generated"], native["text"])


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("source", type=Path)
    parser.add_argument("folder", type=Path)
    parser.add_argument("--prompt", default="The capital of France is")
    parser.add_argument("--steps", type=int, default=2)
    args = parser.parse_args()
    torch.set_num_threads(4)
    compare(args.binary, args.source, args.folder, args.prompt, args.steps)
