"""Isolate one real Qwen projection on the same decoder path with a small working set."""

import json
import subprocess
import sys
from pathlib import Path

from safetensors import safe_open
from safetensors.torch import save_file

source, dest = map(Path, sys.argv[1:])
dest.mkdir()
key = "model.layers.0.self_attn.q_proj.weight"
with safe_open(min(source.glob("model-*.safetensors")), framework="pt") as f:
    w = f.get_tensor(key).clone()
    x = f.get_slice("model.embed_tokens.weight")[785:786].clone()
assert w.shape == (2048, 2048)
(dest / "config.json").write_text(json.dumps({"vocab_size": 2048}))
program = dest / "reuse.ebo"
program.write_text("""x=gather(weights::("x"),tokens).
w=weights::("w").
step(x,i)=x @ transpose(w,0,1).
logits=iterate(x,32,step).
""")
for storage in ("bf16", "fp32"):
    file = dest / "model.safetensors"
    save_file({"w": w if storage == "bf16" else w.float(), "x": x}, file)
    for device in ("cpu", "metal"):
        with (dest / f"{storage}-{device}.jsonl").open("x") as out:
            subprocess.run(
                ["target/release/examples/decoder_bench", program, dest, "[0,0,0,0]", device, "3"],
                stdout=out,
                check=True,
            )
