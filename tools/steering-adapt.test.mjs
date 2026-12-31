import assert from 'node:assert/strict'
import { test } from 'node:test'
import { session } from './steering-kit.mjs'
import { openResearch } from './research.mjs'
import { measure, probe } from './steering-adapt.mjs'
const open = { ...openResearch([], 22, 1), history: true, live: true, subscriptionBytes: 256, feedback: true }
const outcome = { op: 'feedback', id: 0, revision: 0, cursor: 0, evidence: [{ job: 'north', review: false }] }
const cell = (source, id = 0) => ({ op: 'turn', id, source })
const read = cell('ctx::execution::feedback')
test('S10 host gates, bounds and orders feedback, invalidating pending proposals', () => {
  const denied = session([{ ...open, feedback: false }, outcome, read])
  assert.ok(denied[1].error && denied[2].error)
  const r = session([
    { ...open, guarded: true },
    { ...outcome, id: 1 },
    { ...outcome, evidence: 'a'.repeat(4097) },
    outcome,
    outcome,
    { ...read, generation: 0 },
    { ...read, generation: 1 },
  ])
  assert.ok(r[1].error && r[2].error && r[4].error && r[5].superseded, JSON.stringify(r))
  assert.equal(r[3].feedback, 1)
  assert.deepEqual(r[6].value, [{ revision: 0, cursor: 1, evidence: outcome.evidence }])
})
test('S10 feedback is root-only and survives replacement without relabeling', () => {
  const install = cell(
    '...std::prelude. pub monitor(events) = []. pub run(ctx) = std::logic::emitValue(0,info:(control:"subscribe")).',
  )
  const packet = { ...outcome, revision: 1 }
  const r = session([
    open,
    { op: 'watch', name: 'a', source: '1', pages: [] },
    install,
    packet,
    install,
    { ...packet, cursor: 1 },
    cell('app::spawn("inspect",[],3)'),
    { ...packet, cursor: 1, revision: 2 },
    { ...read, id: 1 },
    cell('app::report("ok",0)', 1),
    read,
  ])
  assert.equal(r[3].revision, 1, JSON.stringify(r))
  assert.ok(r[5].error && r[7].error && r[8].error, JSON.stringify(r))
  assert.deepEqual(r.at(-1).value, [{ revision: 1, cursor: 1, evidence: outcome.evidence }])
})
test('S10 appends at most sixteen records and starts clean in a new session', () => {
  const packets = Array.from({ length: 17 }, (_, cursor) => ({ ...outcome, cursor }))
  const r = session([open, ...packets, read])
  assert.equal(r[16].feedback, 16)
  assert.ok(r[17].error)
  assert.equal(r[18].value.length, 16)
  assert.deepEqual(session([open, read])[1].value, [])
})
test('S10 evaluation keeps future ids separate and rejects duplicate notifications', () => {
  const { training, held } = probe(10, 1200)
  const jobs = [...training, ...held.flat()].map((row) => row.job)
  assert.equal(new Set(jobs).size, jobs.length)
  const invalid =
    '...std::prelude. pub monitor(events) = [events[0]::job, events[0]::job]. pub run(ctx) = std::logic::emitValue(0,info:(control:"subscribe")).'
  assert.equal(measure(held[0], invalid).valid, false)
})
