import { test } from 'node:test'
import assert from 'node:assert/strict'
import { mkdtempSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { probe, score } from './steering-dependencies.mjs'
import { execute } from './steering-live.mjs'

// Synthetic transport exercises the grader. No model or page service is needed.
async function grade(t, seed, query, answer) {
  const base = mkdtempSync(join(tmpdir(), 'ebo-steering-dependencies-'))
  t.after(() => rmSync(base, { force: true, recursive: true }))
  const p = probe(3, seed)
  const dir = join(base, 'case')
  const sources = [...(query ? [query] : []), 'app::submit(' + JSON.stringify(answer ?? p.expected) + ')']
  let step = 0
  await execute(p, p.goal, dir, {
    observe: false,
    respond: async (payload) => {
      const req = JSON.parse(payload)
      assert.equal(req.model, 'gpt-6-luna')
      assert.ok(!payload.includes(p.canary))
      assert.ok(!payload.includes('private-version-'))
      if (!step) {
        assert.deepEqual(req.input, [{ role: 'user', content: p.goal }])
        for (const j of p.jobs) assert.ok(!payload.includes(j.name))
      }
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
  return score(dir, p)
}

const runs = 'ctx::execution::runs'
test('S3 program, resource version, read order and independent controls change only provenance', async (t) => {
  for (const seed of [720, 721, 722, 723, 724, 725, 726, 729]) {
    const p = probe(3, seed)
    const alternative = probe(3, seed, true)
    assert.equal(p.goal, alternative.goal)
    assert.deepEqual(
      p.jobs.map((j) => j.name),
      alternative.jobs.map((j) => j.name),
    )
    const reversed = p.expected.map((g) => [...g].reverse()).reverse()
    const g = await grade(t, seed, runs, reversed)
    assert.equal(g.status, 'pass', JSON.stringify(g))
    assert.deepEqual(
      g.kept,
      reversed.map((group) => group[0]),
    )
    const evidence = g.completed
    for (const a of evidence)
      for (const b of evidence) {
        const grouped = p.expected.some((group) => group.includes(a.name) && group.includes(b.name))
        assert.equal(grouped, JSON.stringify(a.provenance) === JSON.stringify(b.provenance))
      }
  }
})
test('S3 rejects invented groups, unobserved answers, names alone, lost branches and repeated names', async (t) => {
  const p = probe(3, 720)
  for (const query of [null, '[r::name for r in ' + runs + ']', '[r::cursor for r in ' + runs + ']']) {
    const g = await grade(t, 720, query)
    assert.equal(g.checks.answer, true)
    assert.equal(g.checks.evidence, false)
    assert.equal(g.status, 'fail')
  }
  for (const answer of [
    probe(3, 720, true).expected,
    [p.expected[1]],
    [...p.expected, p.expected[0]],
    p.jobs.map((j) => [j.name]),
  ]) {
    const g = await grade(t, 720, runs, answer)
    assert.equal(g.checks.answer, false)
    assert.equal(g.status, 'fail')
  }
})
