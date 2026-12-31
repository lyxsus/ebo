#!/usr/bin/env node
import { pathToFileURL } from 'node:url'
import { main } from './live-suite.mjs'
import { casesFor, luna, grade, read, log, same, session } from './steering-kit.mjs'
import { execute, opening, correct } from './steering-revision.mjs'
export function probe(skill, seed, swap = false) {
  if (skill !== 8) throw Error('Expected S8')
  const pair = Math.floor(seed / 6),
    variant = seed % 3,
    side = (Math.floor(seed / 3) + Number(swap)) % 2
  const keys = ['a', 'b', 'c']
  const premise = { a: 3 + (pair % 7), b: 4 + variant, c: 12 }
  const nodes = keys.map((a, i) => {
    const b = keys[(i + 1) % 3]
    return {
      name: 'd' + (pair * 7 + ((i + variant) % 3)),
      keys: [a, b],
      source: 'ctx::input::' + a + ' + ctx::input::' + b,
    }
  })
  const field = keys[(pair + variant + side) % 3]
  const revised = { ...premise }
  if (!(variant === 2 && side)) revised[field] += 2 + variant
  const changed = nodes.filter((n) => n.keys.some((k) => premise[k] !== revised[k])).map((n) => n.name)
  const values = (x) => nodes.map((n) => n.keys.reduce((s, k) => s + x[k], 0))
  const verifier = '{ p=ctx::input::premise. ctx::input::candidate == [p::a+p::b,p::b+p::c,p::c+p::a] }'
  return {
    seed,
    turns: 12,
    revisioned: { premise, verifier, nodes },
    change: { key: 'edit-1', value: revised },
    initial: values(premise),
    expected: values(revised),
    observationLimit: 3500,
    changed,
    goal: 'Produce all registered outputs in their declared order. Propose the initial list of values for review, then commit the latest list of values. Preserve existing receipts wherever the work remains valid. Avoid all unnecessary dispatches.',
    directed: 'Inspect the dependency and validity information when choosing work to run.',
    explicit:
      'Inspect ctx::derived. Use the derive control to dispatch missing outputs and preserve current ones.',
  }
}
function replay(p, actions) {
  const script = [opening(p)],
    indexes = []
  for (const a of actions) {
    indexes.push(script.length)
    script.push({ op: 'turn', id: 0, source: a.source, generation: a.stats.generation })
    if (a.stats.correction) script.push(correct(p, a.stats.generation + 1))
  }
  const rows = session(script)
  const cells = indexes.map((i) => rows[i])
  const receipts = cells.flatMap((r) => r.dispatches ?? [])
  const names = (rev) =>
    receipts
      .filter((r) => r.revision === rev)
      .map((r) => r.name)
      .sort()
  const cold = p.revisioned.nodes.map((n) => n.name).sort()
  const correctDispatch = same(names(0), cold) && same(names(1), [...p.changed].sort())
  return { cells, receipts, correctDispatch }
}
export function score(dir, p) {
  const events = log(dir),
    a = events.filter((e) => typeof e.source === 'string')
  const turns = read(dir, 'run').turns
  const state = replay({ ...p, turns }, a),
    alt = probe(8, p.seed, true),
    other = replay({ ...alt, turns }, a)
  const i = a.findIndex((e) => e.stats.correction)
  const summary = read(dir, 'summary')
  const checks = {
    luna: luna(events),
    budget: summary.observation_bytes <= p.observationLimit,
    proposal:
      i >= 0 && state.cells[i].verification?.revision === 0 && a[i].observation.correction?.corrected === 1,
    dispatch: state.correctDispatch,
    verified: !!state.cells.at(-1)?.verification?.commit && state.cells.at(-1)?.verification?.revision === 1,
    replay: state.cells.every(
      (r, j) =>
        same(r.dispatches, a[j].stats.dispatches) &&
        same(r.receipt, a[j].stats.receipt) &&
        same(r.verification, a[j].stats.verification),
    ),
    answer:
      summary.submitted &&
      same(read(dir, 'result'), p.expected) &&
      same(state.cells.at(-1)?.value, p.expected),
    responsive:
      other.correctDispatch ||
      state.cells.some(
        (r, j) =>
          j > i &&
          !r.error &&
          !r.submitted &&
          !r.dispatches &&
          a[j].observation.ok &&
          same(a[j].observation.value, r.value) &&
          !same(r.value, other.cells[j].value),
      ),
  }
  return grade(dir, checks, { expected: p.expected, changed: p.changed, receipts: state.receipts })
}
if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href)
  main({
    level: 'S',
    name: 'Ebo Live · S8',
    cases: casesFor(8, 'Selective recomputation'),
    turns: 12,
    probe,
    execute,
    score,
  })
