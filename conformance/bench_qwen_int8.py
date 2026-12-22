"""Reindex the two local Qwen3-1.7B shards after Ebo quantizes the first."""

import json
import shutil
import subprocess
import sys
from pathlib import Path

from safetensors import safe_open

source, dest = map(Path, sys.argv[1:])
dest.mkdir()
shutil.copyfile(source / "config.json", dest / "config.json")
first, second = sorted(source.glob("model-*.safetensors"))
with safe_open(second, framework="numpy") as f:
    assert f.keys() == ["lm_head.weight"]
subprocess.run(["target/release/ebo", "model", "quantize", first, dest / first.name], check=True)
(dest / second.name).symlink_to(second.resolve())
index = {}
for shard in (first, second):
    with safe_open(dest / shard.name, framework="numpy") as f:
        for key in list(f.keys()):
            assert key not in index
            index[key] = shard.name
assert sum(k.endswith(".scale") for k in index) == 196
(dest / "model.safetensors.index.json").write_text(json.dumps({"weight_map": index}))
