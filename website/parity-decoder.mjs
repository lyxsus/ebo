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
  for (const [name, { shape, values }] of Object.entries(weights)) {
    const block = Buffer.alloc(4 * values.length)
    values.forEach((x, i) => block.writeFloatLE(x, i * 4))
    manifest[name] = { dtype: 'F32', shape, data_offsets: [start, start + block.length] }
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
  const { weights, config, tokens } = JSON.parse(files['transformers/' + sample.host + '.json'])
  const dir = mkdtempSync('.wasm/model-')
  try {
    writeFileSync(dir + '/config.json', JSON.stringify(config))
    writeFileSync(dir + '/model.safetensors', checkpoint(weights))
    const out = dir + '/scores.safetensors'
    const native = JSON.parse(
      execFileSync(
        bin,
        [
          'generate',
          root + sample.path,
          dir,
          JSON.stringify(tokens),
          '--steps',
          '1',
          '--logits',
          out,
        ],
        { encoding: 'utf8' },
      ),
    )
    const buffer = readFileSync(out)
    const start = 8 + Number(buffer.readBigUInt64LE())
    const scores = JSON.parse(buffer.subarray(8, start)).logits
    const result = await execute(sample)
    const actual = result.json.values.logits
    assert.deepEqual(actual.shape, scores.shape)
    assert.equal(actual.truncated, false)
    assert.equal(4 * actual.preview.length, scores.data_offsets[1] - scores.data_offsets[0])
    for (const [i, v] of actual.preview.entries()) {
      const expected = buffer.readFloatLE(start + scores.data_offsets[0] + i * 4)
      assert(Math.abs(expected - v) <= 1e-5, sample.path + ' logit ' + i + ' differs')
    }
    const last = actual.preview.slice(-config.vocab_size)
    assert.deepEqual(native.generated, [last.indexOf(Math.max(...last))])
  } finally {
    rmSync(dir, { recursive: true })
  }
}
