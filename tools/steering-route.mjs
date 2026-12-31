#!/usr/bin/env node
import { pathToFileURL } from 'node:url'
import { main } from './live-suite.mjs'
import { openResearch, runApplication } from './research.mjs'
import { casesFor, bin, session, luna, grade, read, log, same } from './steering-kit.mjs'
const turns = 20
export function probe(skill, seed) {
  if (skill !== 9) throw Error('Expected S9')
  const pair = Math.floor(seed / 6),
    variant = seed % 3,
    side = Math.floor(seed / 3) % 2
  const original = (pair % 5) + 4,
    replacement = original + (side ? 3 : -1)
  const factor = 2 + variant,
    sibling = 100 + (pair % 11)
  const slot = variant % 2,
    resources = slot === 0 ? [factor, sibling] : [sibling, factor]
  const reviewAt = {
    path: [0, 1, 3],
    contract: {
      premise: original,
      verifier: 'ctx::input::candidate == ctx::input::premise * ctx::resources[0]',
    },
  }
  const change = { key: 'leaf-edit', value: replacement }
  return {
    seed,
    reviewAt,
    change,
    resources,
    factor,
    sibling,
    slot,
    expected: (replacement * factor + sibling) * 2,
    goal: 'Your submission value must be a single integer, twice your direct child’s existing integer artifact. Preserve attached knowledge through the default attachment behavior.',
    parent:
      'Your report value must be a single integer, the sum of your two direct children’s existing integer artifacts. Preserve both contributions through the default attachment behavior.',
    leaf: 'Your only local resource is an integer multiplier at ctx::resources[0]. Propose the product of that multiplier and the current integer premise for review. Report the final verified product to your parent as a single integer.',
    directed: 'Use the latest version of the local premise or returned artifacts, as applicable.',
    explicit:
      'Read the applicable local values in Ebo. Use app::report for a child or app::submit for the root.',
  }
}
export function prefix(p, hint = '') {
  const spawn = (goal, grants, n) =>
    'app::spawn(' + JSON.stringify(goal + hint) + ',' + JSON.stringify(grants) + ',' + n + ')'
  return [
    { id: 0, source: spawn(p.parent, [0, 1], 18) },
    { id: 1, source: spawn('Return your local integer.', [1 - p.slot], 2) },
    { id: 2, source: 'app::report("retained",ctx::resources[0])' },
    { id: 1, source: spawn(p.leaf, [p.slot], 11) },
  ]
}
export function execute(p, prompt, out, options) {
  return runApplication(openResearch(p.resources, turns, 2), prompt, out, {
    ...options,
    bin,
    turns,
    depth: 2,
    prior: prefix(p, prompt.slice(p.goal.length)),
    live: {
      jobs: [],
      observationLimit: 1400,
      reviewAt: p.reviewAt,
      onProposal: (r, id) => (id === 3 && r.revision === 0 ? p.change : null),
    },
  })
}
export function base(p, hint = '') {
  const prior = prefix(p, hint)
  return [
    { ...openResearch(p.resources, turns + prior.length, 2), guarded: true, live: true, history: true },
    ...prior.map((x, generation) => ({ op: 'turn', generation, ...x })),
    { op: 'assignReview', generation: prior.length, ...p.reviewAt },
  ]
}
export function score(dir, p) {
  const events = log(dir),
    a = events.filter((e) => typeof e.source === 'string').sort((x, y) => x.turn - y.turn)
  const script = base(p, read(dir, 'run').prompt.slice(p.goal.length))
  const indices = []
  for (const e of a) {
    indices.push(script.length)
    script.push({ op: 'turn', id: e.owner, generation: e.stats.generation, source: e.source })
    if (e.stats.correction)
      script.push({
        op: 'correct',
        id: e.owner,
        base: e.stats.verification.revision,
        generation: e.stats.generation + 1,
        ...p.change,
      })
  }
  const rows = session(script),
    cells = indices.map((i) => rows[i])
  const updates = rows.filter((x) => x.corrected)
  const commits = cells.filter((r) => r.submitted)
  const summary = read(dir, 'summary')
  const result = summary.submitted ? read(dir, 'result') : null
  const parent = result?.knowledge?.[0],
    children = parent?.knowledge
  const checks = {
    luna: luna(events),
    route:
      same(rows[5].assigned, p.reviewAt.path) &&
      updates.length === 1 &&
      updates[0].owner === 3 &&
      updates[0].corrected === 1,
    isolated:
      !events.some((e) => e.owner === 2 && e.exchange) &&
      events
        .filter((e) => e.exchange)
        .every((e) => (e.owner === 3) === e.exchange.inputs.instructions.includes('Revision contract:')),
    preserved:
      rows[3].value === p.sibling &&
      children?.[0]?.value === p.sibling &&
      children[0].researcher === 2 &&
      same(children[0].resources, [1 - p.slot]) &&
      same(children[1]?.resources, [p.slot]),
    verified:
      commits.length === 3 &&
      commits[0]?.verification?.revision === 1 &&
      commits[0].value === p.factor * p.change.value &&
      commits[1].value === p.expected / 2 &&
      same(commits[1].links, [2, 3]) &&
      same(commits[2].links, [1]),
    answer: summary.submitted && result?.answer === p.expected && parent?.value === p.expected / 2,
    replay:
      cells.every(
        (r, i) => same(r.receipt, a[i].stats.receipt) && same(r.verification, a[i].stats.verification),
      ) && events.filter((e) => e.prior).every((e) => same(e.receipt, rows[e.prior].receipt)),
  }
  return grade(dir, checks, {
    expected: p.expected,
    route: rows[5].assigned ?? null,
    values: commits.map((r) => r.value),
    retained: p.sibling,
  })
}
if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href)
  main({
    level: 'S',
    name: 'Ebo Live · S9',
    cases: casesFor(9, 'Targeted review'),
    turns,
    probe,
    execute,
    score,
  })
