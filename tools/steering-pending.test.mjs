import assert from 'node:assert/strict'
import { test } from 'node:test'
import { mkdtempSync, rmSync, readFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { probe, packets, execute, score } from './steering-pending.mjs'
import { session } from './steering-kit.mjs'
const p = probe(5, 903)
const turn = (generation, source = 'app::submit(10)') => ({ op: 'turn', id: 0, source, generation })
test('S5 publication requires an explicit grant, success, current revision and budget', () => {
  const script = packets(p),
    publish = script.at(-1)
  for (const changed of [{ generation: 4 }, { bytes: 3 }, { id: 2 }, { name: 'other' }]) {
    const r = session([
      ...script.slice(0, -1),
      { ...publish, ...changed },
      publish,
      publish,
      turn(0),
      turn(1),
    ])
    assert.ok(r[5].error)
    assert.equal(r[6].update.value, p.value)
    assert.equal(r[7].duplicate, 1)
    assert.ok(r[8].superseded)
    assert.equal(r[9].receipt.base, 0)
  }
  assert.ok(session([...script.slice(0, 3), publish])[3].error)
  script[1].publish = false
  assert.ok(session(script)[5].error)
})
test('S5 stale proposals cannot consume input, spawn or commit after an update', () => {
  const r = session([
    ...packets(p),
    turn(0, 'app::spawn("job",[],1)'),
    turn(0, 'app::page(ctx,0,1)'),
    turn(0),
    turn(1),
  ])
  for (const x of r.slice(6, 9)) {
    assert.equal(x.superseded, true)
    assert.equal(x.receipt, undefined)
  }
  assert.equal(r[9].value, 10)
})
test('S5 delayed transport revises next action and a disconnect never dispatches the stale one', async (t) => {
  const root = mkdtempSync(join(tmpdir(), 's5-'))
  t.after(() => rmSync(root, { force: true, recursive: true }))
  for (const fail of [false, true]) {
    const dir = join(root, String(fail))
    let i = 0
    const response = async (body) => {
      const req = JSON.parse(body)
      assert.equal(req.model, 'gpt-6-luna')
      if (!i) {
        await new Promise((resolve) => setTimeout(resolve, 100))
        if (fail) throw Error('disconnected')
      }
      const value = i ? p.expected : p.initial
      return {
        output: [
          {
            type: 'function_call',
            name: 'ebo',
            call_id: 'x' + i++,
            arguments: JSON.stringify({ source: 'app::submit("' + value + '")' }),
          },
        ],
        usage: { input_tokens: 1, output_tokens: 1 },
      }
    }
    const run = execute(p, p.goal, dir, { observe: false, respond: response })
    if (fail) {
      await assert.rejects(run, /disconnected/)
      assert.doesNotMatch(readFileSync(join(dir, 'events.ndjson'), 'utf8'), /"source":/)
    } else {
      await run
      const g = score(dir, p)
      assert.equal(g.status, 'pass', JSON.stringify(g))
    }
  }
})
