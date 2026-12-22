// Give the CLI the same untrained classroom tensors via SafeTensors. The WASM
// host binds the JSON arrays directly, so the two loaders exercise different paths.
import { execFileSync } from 'node:child_process'
import { mkdtempSync, writeFileSync, readFileSync, rmSync } from 'node:fs'
import assert from 'node:assert/strict'
import { execute } from './probe.mjs'
import { files } from './catalog.mjs'

function checkpoint(weights) {
  const manifest = {},
    blocks = []
  let start = 0
  for (const [name, { shape, values, dtype = 'F32' }] of Object.entries(weights)) {
    const block = Buffer.alloc(4 * values.length)
    values.forEach((x, i) =>
      dtype === 'U32' ? block.writeUInt32LE(x, i * 4) : block.writeFloatLE(x, i * 4),
    )
    manifest[name] = { dtype, shape, data_offsets: [start, start + block.length] }
    start += block.length
    blocks.push(block)
  }
  const raw = JSON.stringify(manifest)
  const header = Buffer.from(raw.padEnd(Math.ceil(raw.length / 8) * 8))
  const size = Buffer.alloc(8)
  size.writeBigUInt64LE(BigInt(header.length))
  return Buffer.concat([size, header, ...blocks])
}
export async function compareDecoder(bin, root, sample) {
  const int8 = sample.host.endsWith('-int8')
  const affine = sample.host === 'qwen3-affine'
  const cached = int8 || affine || sample.host.endsWith('-cached')
  const { weights, config, tokens } = JSON.parse(
    files['transformers/' + (affine ? sample.host : sample.host.split('-')[0]) + '.json'],
  )
  const dir = mkdtempSync('.wasm/model-')
  try {
    writeFileSync(dir + '/config.json', JSON.stringify(config))
    const model = dir + '/model.safetensors'
    const source = int8 ? dir + '/source.safetensors' : model
    writeFileSync(source, checkpoint(weights))
    if (int8) execFileSync(bin, ['model', 'quantize', source, model])
    const out = dir + '/scores.safetensors'
    const native = JSON.parse(
      execFileSync(
        bin,
        [
          'model',
          'generate',
          root + sample.path,
          dir,
          JSON.stringify(tokens),
          '--steps',
          '1',
          '--plan',
          '--logits',
          out,
          ...(cached ? ['--kv-cache'] : []),
        ],
        { encoding: 'utf8' },
      ),
    )
    if (sample.host === 'gpt2') {
      assert.equal(native.plan.fusion, true)
      assert.equal(native.plan.operations['masked-softmax'], config.n_layer)
      const separate = JSON.parse(
        execFileSync(
          bin,
          [
            'model',
            'generate',
            root + sample.path,
            dir,
            JSON.stringify(tokens),
            '--steps',
            '1',
            '--plan',
            '--no-fusion',
          ],
          { encoding: 'utf8' },
        ),
      )
      assert.equal(separate.plan.fusion, false)
      assert.equal(separate.plan.operations['masked-softmax'], undefined)
      assert.deepEqual(native.generated, separate.generated)
    }
    const buffer = readFileSync(out)
    const start = 8 + Number(buffer.readBigUInt64LE())
    const scores = JSON.parse(buffer.subarray(8, start)).logits
    const result = await execute(sample)
    const actual = result.json.values.logits
    assert.deepEqual(scores.shape, [tokens.length, config.vocab_size])
    assert.deepEqual(actual.shape, cached ? [1, config.vocab_size] : scores.shape)
    assert.equal(actual.truncated, false)
    const offset =
      scores.data_offsets[0] + (cached ? (tokens.length - 1) * config.vocab_size * 4 : 0)
    assert.equal(4 * actual.preview.length, scores.data_offsets[1] - offset)
    for (const [i, v] of actual.preview.entries()) {
      const expected = buffer.readFloatLE(start + offset + i * 4)
      assert(Math.abs(expected - v) <= 1e-5, sample.path + ' logit ' + i + ' differs')
    }
    const last = actual.preview.slice(-config.vocab_size)
    assert.deepEqual(native.generated, [last.indexOf(Math.max(...last))])
  } finally {
    rmSync(dir, { recursive: true })
  }
}
