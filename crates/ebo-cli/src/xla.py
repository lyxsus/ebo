"""Optional JAX transport for Ebo's bounded binary contraction."""
import json
import sys

import jax
import jax.numpy as jnp

target = sys.argv[1]
backend = {"xla-cpu": "cpu", "cuda": "gpu", "tpu": "tpu"}[target]
device = jax.devices(backend)[0]
if device.platform != backend:
    raise RuntimeError("requested platform unavailable")
if target == "cuda" and "cuda" not in device.client.platform_version.lower():
    raise RuntimeError("CUDA required")
session = sys.argv[2:] == ["session"]
product = jax.jit(jnp.matmul)
for line in sys.stdin:
    (m, k, n), left, right = json.loads(line)
    with jax.default_device(device):
        x = jnp.asarray(left, dtype=jnp.int32).reshape(m, k)
        y = jnp.asarray(right, dtype=jnp.int32).reshape(k, n)
        result = product(x, y).block_until_ready()
        if result.devices() != {device}:
            raise RuntimeError("unexpected execution device")
        hlo = "" if session else str(product.lower(x, y).compiler_ir("stablehlo"))
        print(json.dumps(dict(device=str(device), values=result.ravel().tolist(),
                              stablehlo=hlo)), flush=True)
