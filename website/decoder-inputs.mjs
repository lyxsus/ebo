// Small, deterministic teaching inputs for the two unmodified checkpoint programs.
// Only the parameter names and shapes follow the supplied layouts. No pretrained data.
export function teachingInputs(name) {
  const weights = {}
  const add = (key, shape, constant) => {
    const n = shape.reduce((a, b) => a * b, 1)
    const offset = Object.keys(weights).length
    const values = Array.from(
      { length: n },
      (_, i) => constant ?? (((i * i + 7 * i + 3 * offset * i + offset) % 17) - 8) / 16,
    )
    weights[key] = { shape, values }
  }
  const config = { vocab_size: 4, max_position_embeddings: 8 }
  if (name === 'gpt2') {
    Object.assign(config, { n_embd: 4, n_layer: 1, n_head: 2, layer_norm_epsilon: 0.00001 })
    add('wte.weight', [4, 4])
    add('wpe.weight', [8, 4])
    for (const layer of ['h.0.ln_1', 'h.0.ln_2', 'ln_f']) {
      add(layer + '.weight', [4], 1)
      add(layer + '.bias', [4], 0)
    }
    for (const [key, m, n] of [
      ['attn.c_attn', 4, 12],
      ['attn.c_proj', 4, 4],
      ['mlp.c_fc', 4, 8],
      ['mlp.c_proj', 8, 4],
    ]) {
      add('h.0.' + key + '.weight', [m, n])
      add('h.0.' + key + '.bias', [n], 0)
    }
  } else if (name === 'qwen3') {
    Object.assign(config, {
      num_attention_heads: 2,
      num_key_value_heads: 1,
      num_hidden_layers: 1,
      head_dim: 2,
      rms_norm_eps: 0.00001,
      rope_theta: 10000,
    })
    add('model.embed_tokens.weight', [4, 4])
    add('model.norm.weight', [4], 1)
    add('lm_head.weight', [4, 4])
    const layer = (key, shape, c) => add('model.layers.0.' + key + '.weight', shape, c)
    for (const part of ['input_layernorm', 'post_attention_layernorm']) layer(part, [4], 1)
    for (const part of ['q', 'k']) layer('self_attn.' + part + '_norm', [2], 1)
    for (const part of ['q', 'k', 'v', 'o'])
      layer('self_attn.' + part + '_proj', [part === 'q' || part === 'o' ? 4 : 2, 4])
    for (const part of ['up', 'gate']) layer('mlp.' + part + '_proj', [8, 4])
    layer('mlp.down_proj', [4, 8])
  } else if (name === 'qwen3-affine') {
    // One 64-wide group per input row. Supply the archive layout directly.
    // Signed offsets and scales are exact binary fractions, including in WASM.
    Object.assign(config, {
      num_attention_heads: 4,
      num_key_value_heads: 2,
      num_hidden_layers: 1,
      head_dim: 16,
      rms_norm_eps: 0.00001,
      rope_theta: 10000,
      hidden_size: 64,
      intermediate_size: 64,
    })
    let seed = 29
    function word() {
      seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0
      return seed
    }
    function packed(layer, out) {
      weights[layer + '.weight'] = {
        shape: [out, 8],
        dtype: 'U32',
        values: Array.from({ length: out * 8 }, word),
      }
      add(layer + '.scales', [out, 1], 1 / 64)
      add(layer + '.biases', [out, 1], -7.5 / 64)
    }
    packed('model.embed_tokens', 4)
    packed('lm_head', 4)
    add('model.norm.weight', [64], 1)
    const block = 'model.layers.0.'
    for (const part of ['input_layernorm', 'post_attention_layernorm'])
      add(block + part + '.weight', [64], 1)
    for (const part of ['q', 'k']) add(block + 'self_attn.' + part + '_norm.weight', [16], 1)
    for (const part of ['q', 'k', 'v', 'o'])
      packed(block + 'self_attn.' + part + '_proj', ['q', 'o'].includes(part) ? 64 : 32)
    for (const part of ['up', 'gate', 'down']) packed(block + 'mlp.' + part + '_proj', 64)
  } else throw Error('Unknown teaching model ' + name)
  return { tokens: [0, 1, 2], config, weights }
}
