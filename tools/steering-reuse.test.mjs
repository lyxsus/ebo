import assert from 'node:assert/strict'
import { test } from 'node:test'
import { session } from './steering-kit.mjs'
import { opening, correct } from './steering-revision.mjs'
import { probe } from './steering-reuse.mjs'
const turn = (generation, source) => ({ op: 'turn', source, id: 0, generation })
const dispatch =
  'std::logic::emitValue([n::name for n in ctx::derived if !n::current],info:(control:"derive"))'
const values = '[n::value for n in ctx::derived]'
const propose = 'std::logic::emitValue(' + values + ',info:(control:"propose"))'
const commit = 'app::submit(' + values + ')'
test('S8 selective invalidation preserves clean receipts and rejects stale commit', () => {
  for (const seed of [1080, 1081, 1082, 1083, 1084]) {
    const p = probe(8, seed)
    const r = session([
      opening(p),
      turn(0, dispatch),
      turn(1, 'ctx::derived'),
      turn(2, propose),
      correct(p, 3),
      turn(4, commit),
      turn(5, 'ctx::derived'),
      turn(6, dispatch),
      turn(7, 'ctx::derived'),
    ])
    assert.equal(r[1].dispatches?.length, 3, JSON.stringify(r[1]))
    assert.equal(r[3].verification?.revision, 0, JSON.stringify(r[3]))
    assert.ok(r[5].error)
    assert.deepEqual(
      r[7].dispatches.map((n) => n.name),
      p.changed,
    )
    for (const [i, n] of r[2].value.entries()) {
      if (p.changed.includes(n.name)) {
        assert.equal(r[6].value[i].value, null)
        assert.ok(r[8].value[i].receipt > 3)
      } else {
        assert.deepEqual(r[6].value[i], n)
        assert.deepEqual(r[8].value[i], n)
      }
    }
  }
})
test('S8 no-op correction preserves all outputs and charges no new dispatch', () => {
  const p = probe(8, 1085)
  const r = session([
    opening(p),
    turn(0, dispatch),
    turn(1, 'ctx::derived'),
    turn(2, propose),
    correct(p, 3),
    turn(4, 'ctx::derived'),
    turn(5, commit),
  ])
  assert.deepEqual(r[5].value, r[2].value)
  assert.deepEqual(r[6].value, p.expected)
})
test('S8 missing grants and failed computations do not partially publish', () => {
  const p = probe(8, 1080)
  p.revisioned.nodes[2].source = 'ctx::input::b'
  const r = session([
    opening(p),
    turn(0, dispatch),
    turn(1, 'ctx::derived'),
    turn(2, 'std::logic::emitValue(["unknown"],info:(control:"derive"))'),
  ])
  assert.ok(r[1].error && r[3].error)
  assert.ok(r[2].value.every((n) => !n.current && n.receipt === 0))
})
