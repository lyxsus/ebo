import assert from 'node:assert/strict'
import { test } from 'node:test'
import { openResearch } from './research.mjs'
import { session } from './steering-kit.mjs'
const opening = { ...openResearch([], 20, 1), live: true, history: true }
const job = {
  op: 'watch',
  name: 'work',
  source: '[app::page(ctx,0,1),app::page(ctx,0,2)]',
  pages: [2],
  cancellable: true,
  publish: true,
}
const wait = { op: 'waitRun', name: job.name }
const supply = { op: 'supplyRun', name: job.name, text: 'private', request: 1 }
const turn = (source, id = 0) => ({ op: 'turn', id, source })
const cancel = (cursor, id) =>
  turn('std::logic::emitValue((name:"work",cursor:' + cursor + '),info:(control:"cancelRun"))', id)
test('S6 cancellation acknowledges once, fences late input, repeated cancellation and publication', () => {
  const base = session([opening, job, wait])[2].run.cursor
  const script = [
    opening,
    job,
    wait,
    cancel(base),
    wait,
    supply,
    cancel(base),
    wait,
    turn('ctx::execution::runs'),
  ]
  const r = session(script)
  assert.equal(r[3].cancellation?.phase, 'cancelled', JSON.stringify(r[3]))
  assert.equal(r[3].cancellation.duplicate, false)
  assert.equal(r[6].cancellation.duplicate, true)
  assert.deepEqual(r[4], r[7])
  assert.ok(r[5].error && !r[7].result)
  assert.equal(r[8].value[0].phase, 'cancelled')
  const guarded = session([
    { ...opening, guarded: true },
    job,
    wait,
    { ...cancel(base), generation: 0 },
    { op: 'publishRun', name: 'work', id: 0, generation: 1, bytes: 512 },
  ])
  assert.ok(guarded[4].error)
})
test('S6 stale, unauthorized and child actions cannot stop current work', () => {
  const base = session([opening, job, wait])[2].run.cursor
  const r = session([
    opening,
    job,
    wait,
    turn('app::spawn("child",[],4)'),
    cancel(base, 1),
    { op: 'cancel', id: 1 },
    supply,
    wait,
    cancel(base),
    wait,
    { ...supply, request: 2 },
    wait,
    cancel(base),
  ])
  assert.ok(r[4].error && r[8].error && r[12].error)
  assert.deepEqual(r[7], r[9])
  assert.equal(r[11].run.phase, 'completed')
  assert.ok(session([opening, { ...job, cancellable: false }, wait, cancel(base)])[3].error)
})
