import { test } from 'node:test'
import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { mkdtempSync, readFileSync, rmSync } from 'node:fs'
import { join } from 'node:path'
import { tmpdir } from 'node:os'
import { interrupted, openResearch, runApplication } from './research.mjs'
import { probe, score } from './steering.mjs'

test('message exhaustion spends a model turn without adding an attempt or replaying a call', async (t) => {
  const base = mkdtempSync(join(tmpdir(), 'ebo-s1-retry-'))
  t.after(() => rmSync(base, { force: true, recursive: true }))
  const out = join(base, 'retry')
  const cutoff = {
    status: 'incomplete',
    incomplete_details: { reason: 'max_messages' },
    output: [{ type: 'message', phase: 'commentary', content: [{ type: 'output_text', text: 'partial' }] }],
    usage: { input_tokens: 1, output_tokens: 1 },
  }
  assert.equal(interrupted({ ...cutoff, output: [...cutoff.output, { type: 'function_call' }] }), false)
  let i = 0
  const summary = await runApplication(openResearch([], 3, 0), 'inspect', out, {
    bin: process.env.EBO_BIN,
    history: true,
    turns: 3,
    observe: false,
    respond: async () => {
      i++
      if (i === 2) return cutoff
      const source = i === 1 ? 'app::save(42,0)' : 'app::submit([ctx::execution::cursor,ctx::state])'
      return {
        output: [
          { type: 'function_call', name: 'ebo', call_id: 'c' + i, arguments: JSON.stringify({ source }) },
        ],
        usage: cutoff.usage,
      }
    },
  })
  assert.equal(summary.turns, 3)
  assert.equal(summary.incompleteResponses, 1)
  assert.deepEqual(JSON.parse(readFileSync(join(out, 'result.json'))), [1, 42])
})

function play(cells, { observe, history = true } = {}) {
  const requests = [
    { ...openResearch([], 64, 3), history },
    ...cells.map(([id, source]) => (source === null ? { op: 'cancel', id } : { op: 'turn', id, source })),
  ]
  const out = execFileSync(
    process.env.EBO_BIN || 'target/release/ebo',
    ['app', 'scope', '--session', ...(observe ? ['--observe', observe] : [])],
    {
      input: requests.map((x) => JSON.stringify(x) + '\n').join(''),
      encoding: 'utf8',
      env: { PATH: process.env.PATH, EBO_CACHE: 'off' },
    },
  )
    .trim()
    .split('\n')
    .map(JSON.parse)
  assert.equal(out[0].id, 0, JSON.stringify(out[0]))
  return out.slice(1)
}
test('S1 distinguishes failure stages and preserves the accepted prefix and frozen snapshot', (t) => {
  const base = mkdtempSync(join(tmpdir(), 'ebo-s1-'))
  t.after(() => rmSync(base, { force: true, recursive: true }))
  const observe = join(base, 'native')
  const rows = play(
    [
      'app::save(ctx::execution,"PRIVATE_RESULT")',
      '1 +',
      '[1][4]',
      'app::spawn("PRIVATE_GOAL",[3],1)',
      '42',
      '(before:ctx::state,now:ctx::execution)',
    ].map((src) => [0, src]),
    { observe },
  )
  const { before, now } = rows.at(-1).value
  assert.deepEqual(before, { cursor: 0, revision: 0, attempts: [] })
  assert.equal(now.cursor, 5)
  assert.equal(now.revision, 2)
  assert.deepEqual(
    now.attempts,
    rows.slice(0, 5).map((r) => r.receipt),
  )
  assert.deepEqual(
    now.attempts.map((a) => [a.attempt, a.base, a.revision, a.outcome, a.graph.phase]),
    [
      [1, 0, 1, 'accepted', 'completed'],
      [2, 1, 1, 'rejected', null],
      [3, 1, 1, 'rejected', 'failed'],
      [4, 1, 1, 'rejected', 'completed'],
      [5, 1, 2, 'accepted', 'completed'],
    ],
  )
  assert.equal(now.attempts[2].graph.code, 'B001')
  assert.doesNotMatch(JSON.stringify(now), /PRIVATE|bounds|spawn|save/)
  for (const a of now.attempts) {
    const frames = readFileSync(join(observe, 'turn-' + a.attempt + '.ndjson'), 'utf8')
      .split('\n')
      .filter(Boolean)
      .map(JSON.parse)
    assert.equal(a.graph.events, frames.length)
    assert.equal(a.graph.phase, frames.at(-1)?.phase ?? null)
  }
})
test('S1 does not cross parent, child, grandchild, cancelled or sibling scopes', () => {
  const rows = play([
    [0, '[1][3]'],
    [0, 'app::spawn("child",[],10)'],
    [1, 'ctx::execution'],
    [0, 'ctx::execution'],
    [1, 'app::spawn("inner",[],3)'],
    [2, 'ctx::execution'],
    [2, '1 +'],
    [2, null],
    [1, 'ctx::execution'],
    [1, 'app::report("ok",5)'],
    [0, 'app::spawn("other",[],3)'],
    [3, 'ctx::execution'],
    [3, null],
    [0, 'ctx::execution'],
  ])
  for (const i of [2, 5, 11]) assert.deepEqual(rows[i].value, { revision: 0, cursor: 0, attempts: [] })
  assert.match(rows[3].error, /inactive/)
  assert.deepEqual(rows[8].value.attempts, [rows[2].receipt, rows[4].receipt])
  assert.deepEqual(rows.at(-1).value.attempts, [rows[0].receipt, rows[1].receipt, rows[10].receipt])
})
test('S1 without the grant exposes neither prior activity nor receipts', () => {
  const rows = play(
    [
      [0, '42'],
      [0, 'ctx::execution'],
    ],
    { history: false },
  )
  assert.equal(rows[0].value, 42)
  assert.ok(rows[1].error)
  assert.ok(rows.every((r) => !('receipt' in r)))
})
test('S1 can inspect the full branch-local attempt limit after repeated rejection', () => {
  const last = play([
    ...Array.from({ length: 63 }, () => [0, '1 +']),
    [
      0,
      'app::submit([ctx::execution::cursor,ctx::execution::attempts[62]::attempt,ctx::execution::revision])',
    ],
  ]).at(-1)
  assert.deepEqual(last.value, [63, 63, 0])
  assert.equal(last.receipt.attempt, 64)
  assert.equal(last.next, null)
})

test('S1 qualification rejects a lucky answer, accepts a query and does not prime the conversation', async (t) => {
  const base = mkdtempSync(join(tmpdir(), 'ebo-s1-grade-'))
  t.after(() => rmSync(base, { force: true, recursive: true }))
  const p = probe(1, 307)
  for (const query of [false, true]) {
    const out = join(base, String(query))
    const cells = [
      ...(query ? ['ctx::execution::attempts'] : []),
      'app::submit(' + JSON.stringify(p.expected) + ')',
    ]
    let index = 0
    await runApplication(openResearch([], 6, 1), p.goal, out, {
      bin: process.env.EBO_BIN,
      depth: 1,
      history: true,
      prior: p.prior,
      observe: false,
      respond: async (payload) => {
        const req = JSON.parse(payload)
        assert.equal(req.model, 'gpt-6-luna')
        assert.ok(!payload.includes(p.canary))
        if (!index) assert.deepEqual(req.input, [{ role: 'user', content: p.goal }])
        return {
          output: [
            {
              type: 'function_call',
              name: 'ebo',
              call_id: 'c' + index,
              arguments: JSON.stringify({ source: cells[index++] }),
            },
          ],
          usage: { input_tokens: 1, output_tokens: 1 },
        }
      },
    })
    const result = score(out, p)
    assert.equal(result.checks.answer, true)
    assert.equal(result.checks.evidence, query)
    assert.equal(result.status, query ? 'pass' : 'fail')
  }
})
