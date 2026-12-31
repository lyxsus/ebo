import { test } from 'node:test'
import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { mkdtempSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { probe, execute, score } from './steering-live.mjs'
import { openResearch } from './research.mjs'

const start = (name, source, pages = [1]) => ({ op: 'watch', name, source, pages })
const wait = (name) => ({ op: 'waitRun', name })
const supply = (name, request = 1, text = 'worker-only-value') => ({ op: 'supplyRun', name, request, text })
const turn = (source, id = 0) => ({ op: 'turn', id, source })
const live = 'ctx::execution::runs'
const grant = { ...openResearch([], 16, 1), history: true, live: true }
function session(messages, opening = grant) {
  const input = [opening, ...messages].map((x) => JSON.stringify(x) + '\n').join('')
  const rows = execFileSync(process.env.EBO_BIN || 'target/release/ebo', ['app', 'scope', '--session'], {
    input,
    encoding: 'utf8',
    timeout: 15000,
    env: { PATH: process.env.PATH, EBO_CACHE: 'off' },
  })
    .trim()
    .split('\n')
    .map(JSON.parse)
  assert.equal(rows.length, messages.length + 1)
  assert.equal(rows[0].id, 0, JSON.stringify(rows[0]))
  return rows.slice(1)
}

test('S2 real read suspends one map, a second finishes, saved observation remains immutable', () => {
  const rows = session([
    start('left', 'map(x => if(x == 3,app::page(ctx,0,1),x),[0,1,2,3,4,5])'),
    wait('left'),
    start('right', 'map(x => x * 2,[1,2,3,4])'),
    wait('right'),
    turn('app::save(' + live + ',' + live + ')'),
    supply('left'),
    wait('left'),
    turn('app::submit((earlier:ctx::state,now:' + live + '))'),
  ])
  assert.deepEqual(rows[1].pending, { request: 1, file: 0, page: 1 }, JSON.stringify(rows[1]))
  assert.deepEqual(rows[3].result.value, [2, 4, 6, 8])
  const snapshots = rows[4].value
  assert.deepEqual(snapshots, [rows[1].run, rows[3].run])
  assert.deepEqual(
    snapshots.map((v) => v.phase),
    ['waiting', 'completed'],
  )
  assert.deepEqual(
    snapshots.map((v) => v.counters.map((c) => c.work)),
    [
      [{ certainty: 'exact', unit: 'map_items', accepted: 3, total: 6 }],
      [{ certainty: 'exact', unit: 'map_items', accepted: 4, total: 4 }],
    ],
  )
  assert.equal(rows[6].result.value[3], 'worker-only-value')
  const { earlier, now } = rows.at(-1).value
  assert.deepEqual(earlier, snapshots)
  assert.ok(now[0].cursor > earlier[0].cursor)
  assert.equal(now[0].phase, 'completed')
  assert.equal(now[0].counters[0].work.accepted, 6)
  assert.deepEqual(now[1], earlier[1])
  assert.doesNotMatch(JSON.stringify(now), /worker-only-value|app::page|source|pending|result/)
})

test('S2 no access without a grant, no inheritance or branch controls, no observer writes to worker', () => {
  const input = start('job', 'app::page(ctx,0,1)')
  assert.match(session([input], openResearch([], 8, 0))[0].error, /not granted/)
  const rows = session([
    input,
    wait('job'),
    turn('app::spawn("private",[],4)'),
    wait('job'),
    turn(live, 1),
    { op: 'cancel', id: 1 },
    turn('app::submit(' + live + ')'),
    supply('job'),
    wait('job'),
  ])
  assert.match(rows[3].error, /suspended/)
  assert.ok(rows[4].error)
  assert.deepEqual(rows[6].value, [rows[1].run])
  assert.deepEqual(rows[6].value[0].counters, [])
  assert.equal(rows[8].run.phase, 'completed')
  assert.equal(rows[8].result.value, 'worker-only-value')
})

test('S2 repeated polls, stale replies, disallowed pages and abandoned waits', () => {
  const rows = session([
    start('job', '[app::page(ctx,0,1),app::page(ctx,0,2)]', [2]),
    wait('job'),
    wait('job'),
    start('job', '123'),
    supply('job', 2),
    supply('job'),
    wait('job'),
    supply('job'),
    wait('job'),
    start('denied', 'app::page(ctx,0,2)'),
    wait('denied'),
    wait('missing'),
    turn(live),
  ])
  assert.deepEqual(rows[1], rows[2])
  assert.ok(rows[3].error && rows[4].error && rows[7].error && rows[11].error)
  assert.equal(rows[6].pending.request, 2)
  assert.deepEqual(rows[6], rows[8])
  assert.equal(rows[10].run.phase, 'failed')
  assert.match(rows[10].result.error, /outside grant/)
  assert.equal(rows.at(-1).next.turns, 13)
  // EOF closes the outstanding second read and joins the worker.
})

test('S2 authorization, job bound and turn reservation fail closed', () => {
  const job = (name) => start(name, '1')
  const rows = session([
    job('a'),
    job('b'),
    job('c'),
    job('d'),
    job('e'),
    { ...job('spoof'), phase: 'completed' },
  ])
  assert.ok(rows.slice(0, 4).every((x) => x.started))
  assert.match(rows[4].error, /budget/)
  assert.ok(rows[5].error)
  assert.match(session([job('a')], { ...grant, turns: 1 })[0].error, /budget/)
})

test('S2 qualification requires live evidence and checks the barrier in both schedules', async (t) => {
  const base = mkdtempSync(join(tmpdir(), 'ebo-steering-live-'))
  t.after(() => rmSync(base, { force: true, recursive: true }))
  for (const seed of [600, 601, 602, 603, 604, 605, 606]) {
    const p = probe(2, seed)
    const out = join(base, String(seed))
    const query = seed !== 606
    const sources = [...(query ? [live] : []), 'app::submit(' + JSON.stringify(p.expected) + ')']
    let step = 0
    await execute(p, p.goal, out, {
      observe: false,
      respond: async (payload) => {
        const req = JSON.parse(payload)
        assert.equal(req.model, 'gpt-6-luna')
        assert.ok(!payload.includes(p.canary))
        if (!step) assert.deepEqual(req.input, [{ role: 'user', content: p.goal }])
        return {
          output: [
            {
              type: 'function_call',
              name: 'ebo',
              call_id: 't' + step,
              arguments: JSON.stringify({ source: sources[step++] }),
            },
          ],
          usage: { input_tokens: 1, output_tokens: 1 },
        }
      },
    })
    const g = score(out, p)
    assert.equal(g.checks.evidence, query)
    assert.equal(g.status, query ? 'pass' : 'fail', JSON.stringify(g))
  }
})

test('S3 only delivered reads enter an immutable snapshot, including aliases and repeats', () => {
  const worker = {
    ...start('job', '[app::page(ctx,1,2),app::page(ctx,0,1),app::page(ctx,1,2)]', [2, 2, 1]),
    origins: ['private-a', 'private-a', 'private-unused'],
  }
  const rows = session([
    worker,
    wait('job'),
    supply('job'),
    wait('job'),
    turn('app::save(' + live + ',' + live + ')'),
    supply('job', 2),
    wait('job'),
    supply('job', 3, 'changed'),
    wait('job'),
    supply('job', 3),
    wait('job'),
    turn('app::submit([ctx::state,' + live + '])'),
  ])
  const edge = { slot: 1, input: 0, page: 2 }
  assert.deepEqual(rows[1].run.provenance, { program: 0, reads: [], complete: false })
  assert.deepEqual(rows[3].run.provenance.reads, [edge])
  assert.match(rows[7].error, /conflicting page/)
  assert.deepEqual(rows[8], rows[6])
  const [[then], [now]] = rows.at(-1).value
  assert.deepEqual(then, rows[3].run)
  assert.deepEqual(now, rows[10].run)
  assert.deepEqual(now.provenance, {
    program: 0,
    reads: [edge, { slot: 0, input: 0, page: 1 }, edge],
    complete: true,
  })
  assert.doesNotMatch(JSON.stringify(now), /worker-only-value|private-|app::page/)
})

test('S3 keys and manifests are validated before charging and conflicts cannot relabel consumed bytes', () => {
  const job = (name, origins = ['private-a'], pages = [1]) => ({
    ...start(name, 'app::page(ctx,0,1)', pages),
    origins,
  })
  const rows = session([
    job('bad', []),
    job('bad', ['']),
    job('bad', ['x'.repeat(129)]),
    job('bad', ['private-b', 'private-b'], [1, 2]),
    job('a'),
    wait('a'),
    supply('a'),
    wait('a'),
    job('bad', ['private-a'], [2]),
    job('b'),
    wait('b'),
    supply('b', 1, 'different'),
    wait('b'),
    supply('b'),
    wait('b'),
    job('c', ['private-b'], [2]),
    wait('c'),
    supply('c'),
    wait('c'),
    turn(live),
  ])
  for (const i of [0, 1, 2, 3, 8, 11]) assert.ok(rows[i].error)
  assert.equal(rows[4].turns, 15)
  assert.deepEqual(rows[10], rows[12])
  const [a, b, c] = rows.at(-1).value.map((v) => v.provenance)
  assert.deepEqual(a, b)
  assert.notEqual(a.program, c.program)
  assert.notEqual(a.reads[0].input, c.reads[0].input)
})

test('S3 origin disclosure is opt-in, scope-local and incomplete on failure', () => {
  const rows = session([
    start('legacy', '1'),
    wait('legacy'),
    { ...start('denied', 'app::page(ctx,0,2)'), origins: ['private-x'] },
    wait('denied'),
    turn('app::spawn("private",[],4)'),
    turn(live, 1),
    { op: 'cancel', id: 1 },
    turn(live),
  ])
  assert.ok(rows[5].error)
  const [legacy, denied] = rows[7].value
  assert.equal(Object.hasOwn(legacy, 'provenance'), false)
  assert.equal(denied.phase, 'failed')
  assert.equal(denied.provenance.complete, false)
  assert.deepEqual(denied.provenance.reads, [])
})
