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
(m, k, n), left, right = json.load(sys.stdin)
with jax.default_device(device):
    x = jnp.asarray(left, dtype=jnp.int32).reshape(m, k)
    y = jnp.asarray(right, dtype=jnp.int32).reshape(k, n)
    lowered = jax.jit(jnp.matmul).lower(x, y)
    result = lowered.compile()(x, y).block_until_ready()
    if result.devices() != {device}:
        raise RuntimeError("unexpected execution device")
    print(json.dumps(dict(device=str(device), values=result.ravel().tolist(),
                          stablehlo=str(lowered.compiler_ir("stablehlo")))))
