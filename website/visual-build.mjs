import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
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
      const program = visualExample(key, i, files)
      const r = await execute(program)
      assert(!r.trap && !r.error, key + '/' + i + ': ' + (r.trap || r.error))
      const value = scene.read(r, r.json?.values, program)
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
  data.byte.forEach(([cells, packed], i) => {
    assert.deepEqual(cells, [i % 4, 1, 2, i >> 2])
    assert.equal(packed, ((i % 4) + 36 + 64 * (i >> 2)).toString(16))
  })
  const input = JSON.parse(files['controller.json'])
  const { rows } = JSON.parse(readFileSync('../crates/ebo-cli/tests/fixtures/e183/kernel.json'))
  assert.equal(input.events.length, data.trace.length)
  data.trace.forEach(([event, prior, next], i) => {
    assert.equal(event, input.events[i])
    assert.deepEqual(prior, i ? data.trace[i - 1][2] : [input.state, input.payload])
    assert.deepEqual(next[0], rows[prior[0][0] * 16 + prior[0][1] * 4 + event].next)
    assert.equal(next[1].length, 16)
  })
  assert.deepEqual(data.toggle, [
    ['on', 2, '09'],
    ['off', 1, '09'],
    ['off', 1, '09'],
    ['on', 1, '09'],
  ])
  data.route.forEach(([indices, result], i) => {
    const expected = [
      [2, 0, 3, 1],
      [0, 0, 2, 3],
      [3, 0, 0, 2],
    ][i]
    assert.deepEqual(indices, expected)
    assert.deepEqual(
      result,
      expected.map((j) => 10 * (j + 1)),
    )
  })
  data.budget.forEach(([choice, stats], i) => {
    const uses = 1 + (i % 8)
    assert.equal(choice, i > 8 ? 'direct' : 'sequential')
    assert.deepEqual(stats, [
      [4096 * uses, 32, true],
      [4096 + 1024 * uses, 544, i >= 8],
      [4096 + 1088 * uses, 592, false],
    ])
  })
  data.mask.forEach(([weights, outputs], i) => {
    assert.equal(weights.length, 4)
    assert.equal(outputs.length, 4)
    weights.forEach((row, j) => {
      const seen = i < 10 ? j + 1 : 4
      assert.equal(row.length, 4)
      row.forEach((value, col) => assert(Math.abs(value - (col < seen ? 1 / seen : 0)) < 1e-6))
      assert(Math.abs(outputs[j] - [2, 3, 4, (12 + (i % 10)) / 4][seen - 1]) < 1e-6)
    })
  })
  data.predict.forEach(([prefix, scores, chosen, complete], i) => {
    const start = Math.floor(i / 6)
    assert.deepEqual(prefix, [0, ...Array.from({ length: 1 + (i % 6) }, (_, j) => (start + j) % 4)])
    assert.equal(scores.length, 4)
    assert.equal(chosen, scores.indexOf(Math.max(...scores)))
    assert.equal(chosen, (prefix.at(-1) + 1) % 4)
    assert.deepEqual(complete, [...prefix, chosen])
  })
  // With uniform scores the same seeded draw falls into one of four
  // equal quarters. Reducing the support groups adjacent quarters together.
  const quarters = [3, 2, 2, 0, 1, 1, 2, 1]
  data.draw.forEach(([k, p, pick, replay, greedy], i) => {
    assert.equal(k, i & 8 ? 2 : 4)
    assert.equal(p, i & 16 ? 0.5 : 1)
    assert.equal(pick, Math.floor((quarters[i % 8] * k * p) / 4))
    assert.equal(replay, pick)
    assert.equal(greedy, 0)
  })
  console.log(Object.values(data).flat().length + ' visual states evaluated and checked')
  return data
}
// Every slider position comes from the same source that visitors download.
export async function evaluateOrders() {
  const path = 'programs/restock.ebo'
  const rows = []
  for (let reserved = 0; reserved <= 8; reserved++) {
    const source = files[path].replace('reserved: 3', 'reserved: ' + reserved)
    const report = await execute({ mode: 'checked', source, path, select: 'result' })
    const { order, totalCents, withinBudget } = report.json.values.result
    const coffee = order.find((line) => line.sku === 'coffee')
    assert.deepEqual(
      order.map((row) => row.units),
      [4 + reserved, 0, 4],
    )
    assert.equal(totalCents, (4 + reserved) * 950 + 1700)
    assert.equal(withinBudget, totalCents <= 9000)
    rows.push({ coffee, totalCents, withinBudget })
  }
  return rows
}
