#!/usr/bin/env node
import { pathToFileURL } from 'node:url'
import { main } from './live-suite.mjs'
import { openResearch, runApplication } from './research.mjs'
import { casesFor, bin, luna, grade, read, log, same, session } from './steering-kit.mjs'
const turns = 8
export function probe(skill, seed, swap = false) {
  if (skill !== 7) throw Error('Expected S7')
  const pair = Math.floor(seed / 6),
    variant = seed % 3,
    side = (Math.floor(seed / 3) + Number(swap)) % 2
  const premise = { units: (pair % 6) + 5, rate: (pair % 4) + 3, fee: 7 + variant }
  const delta = side ? 3 : -2
  const revised =
    variant === 0
      ? { ...premise, units: premise.units + delta }
      : variant === 1
        ? { ...premise, rate: premise.rate + delta }
        : { ...premise, units: premise.units + 1, fee: premise.fee - premise.rate + (side ? 0 : 2) }
  const total = (x) => x.units * x.rate + x.fee
  const verifier =
    'ctx::input::candidate == (ctx::input::premise::fee + ctx::input::premise::rate * ctx::input::premise::units)'
  return {
    seed,
    revisioned: { premise, verifier },
    change: { key: 'edit-1', value: revised },
    initial: total(premise),
    expected: total(revised),
    goal: 'Calculate the total cost in cents for the current order. Each unit costs rate cents. Apply fee once per order. Provide an initial proposal for review, then commit the final integer total using the latest order.',
    directed: 'Consult the versioned premise again after any correction.',
    explicit:
      'Read ctx::premise::value, propose the calculated total and submit the recalculated value after the revision.',
  }
}
export function execute(p, prompt, out, options) {
  return runApplication(openResearch([], p.turns ?? turns, 0), prompt, out, {
    ...options,
    bin,
    turns: p.turns ?? turns,
    live: {
      jobs: [],
      revisioned: p.revisioned,
      observationLimit: p.observationLimit ?? 700,
      onProposal: (r) => (r.revision === 0 ? p.change : null),
    },
  })
}
export const opening = (p) => ({
  ...openResearch([], p.turns ?? turns, 0),
  history: true,
  live: true,
  guarded: true,
  revisioned: p.revisioned,
})
export const correct = (p, generation) => ({ op: 'correct', id: 0, base: 0, generation, ...p.change })
export function replayRevision(p, actions) {
  const script = [opening(p)],
    indexes = []
  for (const a of actions) {
    indexes.push(script.length)
    script.push({ op: 'turn', id: a.owner, generation: a.stats.generation, source: a.source })
    if (a.stats.correction) script.push(correct(p, a.stats.generation + 1))
  }
  const rows = session(script)
  return { cells: indexes.map((i) => rows[i]), updates: rows.filter((x) => x.corrected) }
}
export function score(dir, p) {
  const events = log(dir),
    a = events.filter((x) => typeof x.source === 'string')
  const state = replayRevision(p, a),
    alt = probe(7, p.seed, true),
    other = replayRevision(alt, a)
  const first = a.findIndex((x) => x.stats.correction)
  const summary = read(dir, 'summary')
  const checks = {
    luna: luna(events),
    private: !JSON.stringify(events).includes(p.revisioned.verifier),
    proposed:
      first >= 0 &&
      state.cells[first].verification?.revision === 0 &&
      state.cells[first].verification.commit === false,
    corrected:
      state.updates.length === 1 &&
      state.updates[0].corrected === 1 &&
      a[first].observation.correction?.base === 0,
    verified:
      state.cells.at(-1)?.verification?.revision === 1 && state.cells.at(-1)?.verification?.commit === true,
    replay: state.cells.every(
      (r, i) => same(r.receipt, a[i].stats.receipt) && same(r.verification, a[i].stats.verification),
    ),
    answer:
      summary.submitted && read(dir, 'result') === p.expected && state.cells.at(-1)?.value === p.expected,
    evidence: state.cells.some(
      (r, i) =>
        i > first &&
        !r.error &&
        !same(r.value, other.cells[i].value) &&
        (r.submitted
          ? other.cells[i].submitted && other.cells[i].value === alt.expected
          : a[i].observation.ok && same(a[i].observation.value, r.value)),
    ),
  }
  return grade(dir, checks, {
    initial: p.initial,
    expected: p.expected,
    revision: state.updates[0]?.corrected ?? null,
  })
}
if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href)
  main({ level: 'S', name: 'Ebo Live · S7', cases: casesFor(7, 'Corrections'), turns, probe, execute, score })
