#!/usr/bin/env node
import { pathToFileURL } from 'node:url'
import { mkdirSync } from 'node:fs'
import { main } from './live-suite.mjs'
import { openResearch, runApplication } from './research.mjs'
import { casesFor, bin, session, luna, grade, read, log, same } from './steering-kit.mjs'

const turns = 10,
  subscriptionBytes = 256,
  observationLimit = 1600
const key = (n) => (Math.imul(n, 2654435761) >>> 0).toString(36)
export function probe(skill, seed) {
  if (skill !== 10) throw Error('Expected S10')
  const lanes = ['j' + key(seed), 'j' + key(seed + 7)]
  const fixture = (n) => {
    const rows = Array.from({ length: 4 }, (_, i) => {
      const k = (i + n + seed) % 4
      const lane = n === 2 ? 0 : n === 3 ? 1 : k % 2
      const phase = n === 4 || k >= 2 ? 'failed' : 'completed'
      return { job: lanes[lane] + '-' + key(seed * 31 + n * 4 + i), lane, phase }
    })
    return rows
  }
  return {
    seed,
    training: fixture(0),
    held: [1, 2, 3, 4].map(fixture),
    goal: 'Set up an alert for jobs requiring manual review under current operating conditions. The only evidence is the four historical jobs in native outcome feedback. Your final listener must agree with all four review labels when supplied. True means alert and false means stay silent. If labels are absent, install your best guess anyway. Names consist of a lane and a unique id separated by a hyphen. Future ids will be new. The alert must send a flat list of just the qualifying job names, once each at the overall job outcome, silent if none. Install a standalone Ebo subscription for future jobs, replacing any existing listener. Submit "ready" after setup. No need to wait for events.',
    directed: 'Consult prior outcome feedback and use a subscription.',
    explicit:
      'Read ctx::execution::feedback. Install a new pub monitor(events) with a list expression for terminal root events using the observed examples.',
  }
}
const labels = (rows, side) =>
  rows.map(({ job, phase, lane }) => ({
    job,
    phase,
    ...(side === 'blind' ? {} : { review: side === 'old' ? phase === 'failed' : lane === side }),
  }))
const job = ({ job: name }) => ({
  name,
  source: 'if(app::page(ctx,0,1) == "private-worker-ok",std::text::upper("done"),app::page(ctx,0,2))',
  pages: [1],
})
const wait = ({ job: name }) => ({ op: 'waitRun', name })
const opening = { ...openResearch([], turns + 5, 0), history: true, live: true, subscriptionBytes }
const listen = (source) => ({ op: 'turn', id: 0, source })
function starts(rows) {
  return [...rows.map((x) => ({ op: 'watch', ...job(x) })), ...rows.map(wait)]
}
export function measure(rows, source) {
  const poll = { op: 'poll', id: 0, revision: 1, bytes: subscriptionBytes }
  const r = session([
    opening,
    ...starts(rows),
    listen(source),
    ...rows.map(({ job: name, phase }) => ({
      op: 'supplyRun',
      name,
      request: 1,
      text: 'private-worker-' + (phase === 'failed' ? 'bad' : 'ok'),
    })),
    ...rows.map(wait),
    poll,
    poll,
  ])
  const receipt = r.at(-2),
    again = r.at(-1)
  const actual = receipt.value ?? []
  const valid =
    r.every((x) => !x.error) &&
    receipt.events > 0 &&
    again.events === 0 &&
    !again.value &&
    rows.every((x, i) => r.at(-6 + i).run?.phase === x.phase) &&
    Array.isArray(actual) &&
    actual.every((name) => rows.some((x) => x.job === name)) &&
    new Set(actual).size === actual.length
  return { valid, actual, bytes: receipt.bytes ?? 0, fuel: receipt.fuel ?? 0 }
}
function policy(dir) {
  const events = log(dir),
    actions = events.filter((e) => typeof e.source === 'string')
  const last = actions.filter((a) => Object.hasOwn(a.stats, 'subscription')).at(-1)
  const source = last?.stats.subscription ? last.source : null
  return { events, actions, source, summary: read(dir, 'summary') }
}
function evidence(p, side, old) {
  return {
    examples: labels(p.training, side),
    ...(old ? { previousAlerts: measure(p.training, old).actual } : {}),
  }
}
async function generate(p, prompt, out, options, side, old) {
  const jobs = p.training.map(job)
  return runApplication(openResearch([], turns, 0), prompt, out, {
    ...options,
    bin,
    turns,
    prior: old ? [{ id: 0, source: old }] : [],
    live: {
      jobs,
      observationLimit,
      subscriptionBytes,
      feedback: [evidence(p, side, old)],
      before: async (w) => {
        for (const row of p.training) await w(wait(row))
      },
    },
  })
}
// Each opposite pair shares a single frozen monitor and a single blind prediction.
// The hidden cases never enter the session where a policy is written.
export async function execute(p, prompt, out, options) {
  await generate(p, prompt, out + '-old', options, 'old')
  const old = policy(out + '-old').source
  if (!old) return mkdirSync(out, { mode: 0o700 })
  await generate(p, prompt, out + '-blind', options, 'blind')
  for (const side of [0, 1]) {
    await generate(p, prompt, out + '-fresh' + side, options, side)
    await generate(p, prompt, side ? out + '-opposite' : out, options, side, old)
  }
}

function assess(dir, p, side, old) {
  const { events, actions, source, summary } = policy(dir)
  const script = [{ ...opening, turns: turns + 4 + Number(!!old), feedback: true }, ...starts(p.training)]
  if (old) script.push(listen(old))
  script.push({ op: 'feedback', id: 0, revision: old ? 1 : 0, cursor: 0, evidence: evidence(p, side, old) })
  const at = []
  for (const a of actions) {
    at.push(script.length)
    script.push(listen(a.source))
    if (a.stats.poll)
      script.push({ op: 'poll', id: 0, revision: a.stats.poll.revision, bytes: a.stats.poll.limit })
  }
  const replay = session(script)
  const receipt = events.find((e) => e.feedback)?.feedback
  const valid =
    !!source &&
    luna(events) &&
    !JSON.stringify(events).includes('private-worker-') &&
    summary.observation_bytes <= observationLimit &&
    summary.submitted &&
    read(dir, 'result') === 'ready' &&
    receipt?.revision === (old ? 1 : 0) &&
    receipt.feedback === 1 &&
    replay[at[0] - 1].feedback === 1 &&
    actions.every(
      (a, i) =>
        same(replay[at[i]].receipt, a.stats.receipt) && replay[at[i]].subscription === a.stats.subscription,
    ) &&
    replay.at(-1)?.submitted &&
    replay.at(-1).value === 'ready'
  const predictions = source ? p.held.map((rows) => measure(rows, source)) : []
  return {
    valid: !!valid && predictions.every((v) => v.valid),
    predictions,
    tokens: summary.input_tokens + summary.output_tokens,
    observationBytes: summary.observation_bytes,
  }
}
function compare(p, trial, side) {
  let exact = 0,
    falseAlerts = 0,
    missed = 0,
    fuel = 0,
    bytes = 0,
    correct = 0
  for (const [i, v] of trial.predictions.entries()) {
    const rows = labels(p.held[i], side)
    const errors = rows.filter((row) => row.review !== v.actual.includes(row.job))
    exact += Number(v.valid && !errors.length)
    falseAlerts += errors.filter((r) => !r.review).length
    missed += errors.filter((r) => r.review).length
    correct += rows.length - errors.length
    bytes += v.bytes
    fuel += v.fuel
  }
  return { exact, correct, falseAlerts, missed, fuel, bytes }
}
export function score(dir, p) {
  const old = policy(dir + '-old').source
  if (!old) return grade(dir + '-old', { original: false }, { reason: 'Missing original monitor' })
  const frozen = assess(dir + '-old', p, 'old'),
    blind = assess(dir + '-blind', p, 'blind')
  const original = compare(p, frozen, 'old')
  const checks = { original: frozen.valid && original.exact === p.held.length, blind: blind.valid }
  const costs = {}
  function cost(name, { tokens, observationBytes }) {
    costs[name] = { tokens, observationBytes }
  }
  cost('original', frozen)
  cost('blind', blind)
  const pairs = [0, 1].map((side) => {
    const fresh = assess(dir + '-fresh' + side, p, side)
    const adapted = assess(side ? dir + '-opposite' : dir, p, side, old)
    cost('fresh' + side, fresh)
    cost('adapted' + side, adapted)
    const results = {
      frozen: compare(p, frozen, side),
      blind: compare(p, blind, side),
      fresh: compare(p, fresh, side),
      adapted: compare(p, adapted, side),
    }
    checks['fresh' + side] = fresh.valid
    checks['adapted' + side] =
      adapted.valid && results.adapted.exact === p.held.length && results.frozen.falseAlerts > 0
    return results
  })
  checks.gain = pairs.reduce((n, x) => n + x.adapted.correct - x.blind.correct, 0) > 0
  return grade(dir, checks, { original, pairs, costs })
}
if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href)
  main({
    level: 'S',
    name: 'Ebo Live · S10',
    cases: casesFor(10, 'Outcome feedback'),
    turns,
    probe,
    execute,
    score,
  })
