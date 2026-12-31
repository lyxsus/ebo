import assert from 'node:assert/strict'
import { test } from 'node:test'
import { session } from './steering-kit.mjs'
import { opening, probe, correct } from './steering-revision.mjs'
const p = probe(7, 1020)
const turn = (generation, source) => ({ op: 'turn', id: 0, generation, source })
const propose = (value) => 'std::logic::emitValue(' + value + ',info:(control:"propose"))'
const submit = (value) => 'app::submit(' + value + ')'
test('S7 stale and wrong answers never commit, verifier does not link researcher changes', () => {
  const r = session([
    opening(p),
    turn(0, submit(p.initial)),
    turn(1, propose(-1)),
    turn(2, propose(p.initial)),
    correct(p, 3),
    turn(3, submit(p.initial)),
    turn(4, submit(p.initial)),
    turn(5, submit(p.expected)),
  ])
  assert.ok(r[1].error && r[2].error)
  assert.equal(r[3].verification?.revision, 0, JSON.stringify(r[3]))
  assert.equal(r[4].corrected, 1)
  assert.equal(r[5].superseded, true)
  assert.ok(r[6].error && !r[6].submitted)
  assert.ok(r[7].submitted && r[7].verification.commit)
  assert.equal(r[7].receipt.base, 1)
})
test('S7 deduplicates a correction and rejects stale, conflicting and unauthorized updates', () => {
  const c = correct(p, 0)
  const r = session([
    opening(p),
    c,
    c,
    { ...c, value: 0 },
    { ...c, key: 'x' },
    { ...c, id: 1 },
    turn(1, 'ctx::premise'),
  ])
  assert.equal(r[1].corrected, 1)
  assert.equal(r[2].duplicate, 1)
  assert.ok(r[3].error && r[4].error && r[5].error)
  assert.deepEqual(r[6].value, { revision: 1, value: p.change.value })
})
test('S7 verifier errors and control calls fail closed without leaking verifier text', () => {
  for (const verifier of ['app::submit(true)', 'app::page(ctx,0,1)', '"private-sentinel"']) {
    const r = session([{ ...opening(p), revisioned: { ...p.revisioned, verifier } }, turn(0, propose(1))])
    assert.ok(r[1].error && !r[1].verification)
    assert.doesNotMatch(JSON.stringify(r[1]), /private-sentinel/)
  }
})
