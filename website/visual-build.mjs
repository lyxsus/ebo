import assert from 'node:assert/strict'
import { files } from './catalog.mjs'
import { execute } from './probe.mjs'
import { scenes, visualExample } from './visual-programs.mjs'

// All displayed observations are evaluated during the build. The independent
// small expectations guard the correspondence between a drawing and its data.
export async function evaluateScenes() {
  const data = {}
  for (const [key, scene] of Object.entries(scenes)) {
    data[key] = []
    for (let i = 0; i < scene.count; i++) {
      const r = await execute(visualExample(key, i, files))
      assert(!r.trap && !r.error, key + '/' + i + ': ' + (r.trap || r.error))
      const value = scene.read(r, r.json?.values)
      assert(value != null, key + '/' + i)
      data[key].push(value)
    }
  }
  const bits = (n) => n.toString(2).replaceAll('0', '').length
  data.record.forEach((n, i) => assert.equal(n, bits(i)))
  assert.deepEqual(data.books, [
    [[], 0],
    [['atlas'], 1],
    [['atlas', 'songs'], 2],
    [['atlas', 'songs'], 3],
  ])
  assert.deepEqual(data.join, [
    ['bo', 'cy'],
    ['bo', 'cy', 'di', 'eli'],
  ])
  data.proof.forEach((row, i) => {
    const n = bits(i & 3)
    assert.deepEqual(row, i & 4 ? [6 + Number(n > 0), 7 + n, n] : [5, 6, 0])
  })
  assert.deepEqual(data.infer, [
    [1, 0, 0],
    [1, 1, 1],
    [1, 1, 1],
    [0, 0, 0],
    [0, 0, 0],
    [1, 1, 1],
  ])
  data.shape.forEach(([ok], i) => assert.equal(ok, !!(i & 3) && bits(i & 3) <= (i < 4 ? 1 : 2)))
  data.solve.forEach((answers, i) => {
    const expect = []
    for (let x = 0; x <= 7; x++)
      for (let y = 0; y <= 5; y++) if (4 * x + 6 * y === 12 + i) expect.push([x, y])
    assert.deepEqual(answers, expect)
  })
  const base = [
    ['eli', 0],
    ['bo', -1],
  ]
  assert.deepEqual(data.rank, [
    base,
    [
      ['bo', 0],
      ['eli', 0],
    ],
    [['eli', 0]],
    base,
    [['eli', 0]],
    base,
  ])
  assert.deepEqual(data.axes, [17, 37, 17, 17])
  data.pool.forEach((s, i) => {
    const a = 1 + (i % 5),
      b = 1 + Math.floor(i / 5),
      [n, d = 1] = s.split('/').map(Number)
    assert.equal(n * (a + b), d * (2 * a + 8 * b))
  })
  assert.deepEqual(data.memory, [
    [2, 1, 1],
    [6, 3, 5],
    [16, 4, 15],
  ])
  data.code.forEach(([value, n, p], i) => {
    assert.equal(value, i === 4)
    assert(n > 0 && p > 0)
  })
  console.log(Object.values(data).flat().length + ' visual states evaluated and checked')
  return data
}
