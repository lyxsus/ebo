"""Compare saved native traces against eager PyTorch. No native execution here."""

import argparse
import json
from pathlib import Path

import torch
from safetensors.torch import load_file
from tokenizers import Tokenizer
from transformers import AutoModelForCausalLM


@torch.inference_mode()
def verify(model, tokenizer, path, prompt):
    report = json.loads(path.with_suffix(".json").read_text())
    tensors = load_file(str(path))
    generated = report["generated"]
    ids = report["tokens"][: -len(generated)]
    if "text" in report:
        assert ids == tokenizer.encode(prompt, add_special_tokens=False).ids
        assert report["text"] == tokenizer.decode(report["tokens"])
    else:
        assert ids == json.loads(path.stem.split("-", 1)[1])
    out = model(torch.tensor([ids]), use_cache=False, output_hidden_states=True)
    states = out.hidden_states
    actual = tensors.pop("logits")
    ref = out.logits[0]
    pairs = [(tensors.pop(f"state.{i}").float(), x[0]) for i, x in enumerate(states)]
    assert not tensors and generated
    stats = {
        "case": path.stem,
        "states": len(states),
        "positions": len(ids),
        "max_hidden": max(float((a - b).abs().max()) for a, b in pairs),
        "max_logits": float((actual - ref).abs().max()),
        "top1_matches": int((actual.argmax(-1) == ref.argmax(-1)).sum()),
        "generated": generated,
    }
    print(json.dumps(stats), flush=True)
    for a, b in [*pairs, (actual, ref)]:
        torch.testing.assert_close(a, b, atol=0.002, rtol=1e-4)
    torch.testing.assert_close(actual.argmax(-1), ref.argmax(-1))
    for i, token in enumerate(generated):
        if i:
            ref = model(torch.tensor([ids]), use_cache=False).logits[0]
        assert token == int(ref[-1].argmax())
        ids.append(token)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("checkpoint", type=Path)
    parser.add_argument("traces", type=Path, nargs="+")
    parser.add_argument("--prompt", default="The capital of France is")
    args = parser.parse_args()
    torch.set_num_threads(4)
    model = AutoModelForCausalLM.from_pretrained(
        args.checkpoint, local_files_only=True, dtype=torch.float32, attn_implementation="eager"
    ).eval()
    tokenizer = Tokenizer.from_file(str(args.checkpoint / "tokenizer.json"))
    for path in args.traces:
        verify(model, tokenizer, path, args.prompt)
