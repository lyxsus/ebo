import assert from 'node:assert/strict'
import { test } from 'node:test'
import { session } from './steering-kit.mjs'
import { base, probe } from './steering-route.mjs'
const p = probe(9, 1140)
const submit = (generation, id, source) => ({ op: 'turn', generation, id, source })
const change = { op: 'correct', id: 3, generation: 5, base: 0, ...p.change }
test('S9 correction requires the active path, generation and owner', () => {
  const prefix = base(p)
  for (const path of [
    [0, 1, 2],
    [0, 3],
    [0, 1],
    [1, 0, 3],
  ]) {
    const r = session([
      ...prefix.slice(0, 5),
      { ...prefix[5], path },
      prefix[5],
      { ...change, id: 2 },
      { ...change, id: 1 },
      change,
      change,
    ])
    assert.ok(r[5].error && r[7].error && r[8].error)
    assert.equal(r[9].owner, 3)
    assert.equal(r[10].duplicate, 1)
  }
})
test('S9 neither sibling nor parent inherit reviewed bindings, sibling report keeps its grant and receipt', () => {
  const v = 'ctx::resources[0]*ctx::premise::value'
  const r = session([
    ...base(p),
    submit(5, 3, 'std::logic::emitValue(' + v + ',info:(control:"propose"))'),
    { ...change, generation: 6 },
    submit(7, 3, 'app::report("done",' + v + ')'),
    submit(8, 1, 'ctx::premise'),
    submit(9, 1, 'ctx::knowledge'),
    submit(10, 1, 'app::report("sum",sum(ctx::artifacts))'),
    { ...change, generation: 11 },
    submit(11, 0, 'app::submit(ctx::artifacts[0]*2)'),
  ])
  assert.equal(r[3].value, p.sibling)
  assert.equal(r[8].value, p.factor * p.change.value, JSON.stringify(r[8]))
  assert.ok(r[9].error && r[12].error)
  assert.deepEqual(
    r[10].value.map((x) => x.resources),
    [[1 - p.slot], [p.slot]],
  )
  assert.equal(r[10].value[0].value, r[3].value)
  assert.equal(r[13].value, p.expected)
})
