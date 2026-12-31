import { test } from 'node:test'
import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { openResearch } from './research.mjs'

const grant = { ...openResearch([], 24, 1), live: true, history: true, subscriptionBytes: 128 }
const turn = (source, id = 0) => ({ op: 'turn', source, id })
const start = (name = 'a', source = 'app::page(ctx,0,1)') => ({ op: 'watch', name, pages: [1], source })
const wait = (name = 'a') => ({ op: 'waitRun', name })
const supply = (name = 'a') => ({ op: 'supplyRun', request: 1, text: 'private-worker-page', name })
const control = (kind) => 'std::logic::emitValue(0,info:(control:"' + kind + '"))'
const install = (expression, id = 0) =>
  turn(
    '...std::prelude. pub monitor(events) = ' + expression + '. pub run(ctx) = ' + control('subscribe') + '.',
    id,
  )
const poll = (revision = 1, bytes = 128) => ({ op: 'poll', id: 0, revision, bytes })
const roots = '[e::job for e in events if (e::task == 0) & (e::phase == "completed")]'
function session(commands, open = grant) {
  const script = [open, ...commands]
  const rows = execFileSync(process.env.EBO_BIN || 'target/release/ebo', ['app', 'scope', '--session'], {
    input: script.map((x) => JSON.stringify(x) + '\n').join(''),
    encoding: 'utf8',
    timeout: 15000,
    env: { PATH: process.env.PATH, EBO_CACHE: 'off' },
  })
    .trim()
    .split('\n')
    .map(JSON.parse)
  assert.equal(rows.length, script.length)
  assert.equal(rows[0].id, 0, JSON.stringify(rows[0]))
  return rows.slice(1)
}

test('S4 a native monitor sees only new events, charges once, ignores other jobs and cannot observe itself', () => {
  const r = session([
    start(),
    wait(),
    install(roots),
    poll(),
    turn('2+3'),
    poll(),
    start('b'),
    wait('b'),
    supply('b'),
    wait('b'),
    poll(),
    supply(),
    wait(),
    poll(),
    poll(),
  ])
  assert.equal(r[2].subscription, 1, JSON.stringify(r[2]))
  for (const i of [3, 5, 10, 14]) assert.equal(r[i].events, 0, JSON.stringify(r[i]))
  assert.deepEqual(r[13].value, ['a'], JSON.stringify(r[13]))
  assert.equal(r[13].bytes, 5)
  assert.equal(r[13].events, r[12].run.cursor - r[1].run.cursor)
  assert.deepEqual(r[13].from, [r[1].run.cursor])
  assert.deepEqual(r[13].to, [r[12].run.cursor])
  assert.equal(r[13].next.turns, r[10].next.turns - 1)
  assert.equal(r[14].next.turns, r[13].next.turns)
  assert.doesNotMatch(JSON.stringify(r[13]), /private-worker-page/)
})

test('S4 replacement, suppression and removal preserve revision boundaries', () => {
  const r = session([
    start(),
    start('b'),
    wait(),
    wait('b'),
    install('[]'),
    supply(),
    wait(),
    poll(),
    install('[count(events)]'),
    poll(),
    poll(2),
    supply('b'),
    wait('b'),
    poll(2),
    turn(control('unsubscribe')),
    poll(2),
  ])
  assert.equal(r[7].bytes, 0)
  assert.ok(r[7].events > 0)
  assert.equal(r[7].value, undefined)
  assert.match(r[9].error, /stale/)
  assert.equal(r[10].events, 0)
  assert.deepEqual(r[13].value, [r[13].events])
  assert.equal(r[14].subscription, null)
  assert.match(r[15].error, /no active/)
})

test('S4 denied root, suspended owner, invalid revisions and missing exports fail closed', () => {
  assert.match(
    session([start(), wait(), install(roots)], { ...grant, subscriptionBytes: undefined })[2].error,
    /grant/,
  )
  const r = session([
    start(),
    wait(),
    install(roots),
    turn(control('subscribe')),
    turn('app::spawn("child",[],4)'),
    poll(),
    install(roots, 1),
    { op: 'cancel', id: 1 },
    supply(),
    wait(),
    poll(),
    turn('app::submit(2)'),
    poll(),
  ])
  assert.ok(r[3].error)
  assert.ok(r[5].error && r[6].error && r[12].error)
  assert.deepEqual(r[10].value, ['a'])
})

test('S4 over-budget delivery can be retried once, replacement cannot reset cumulative bytes', () => {
  const r = session(
    [
      start(),
      start('b'),
      wait(),
      wait('b'),
      install(roots),
      supply(),
      wait(),
      poll(1, 4),
      poll(),
      poll(),
      install(roots),
      supply('b'),
      wait('b'),
      poll(2),
    ],
    { ...grant, subscriptionBytes: 9 },
  )
  assert.match(r[7].error, /budget/)
  assert.deepEqual(r[8].value, ['a'])
  assert.equal(r[9].events, 0)
  assert.match(r[13].error, /budget/)
  assert.equal(r[13].value, undefined)
})

test('S4 callbacks cannot read pages, trigger another control or return unbounded batches', () => {
  for (const expr of ['app::submit([1])', '[app::page((paged:true),0,1)]', '42']) {
    const r = session([start(), wait(), install(expr), supply(), wait(), poll(), turn('app::submit(7)')])
    assert.equal(r[2].subscription, 1, JSON.stringify(r[2]))
    assert.ok(r[5].error, JSON.stringify(r[5]))
    assert.equal(r[6].value, 7)
  }
  const r = session([
    start('a', '[app::page(ctx,0,1),map(x=>std::text::upper("x"),std::nn::arange(400))]'),
    wait(),
    install(roots),
    supply(),
    wait(),
    poll(),
  ])
  assert.match(r[5].error, /coverage|256/)
})
