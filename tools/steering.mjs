#!/usr/bin/env node
// Isolated S1 probes. Only the goal and capability descriptions go to Luna.
// All prior attempts are performed by native Ebo. No host-supplied receipts.
import { execFileSync } from 'node:child_process'
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { pathToFileURL } from 'node:url'
import { isDeepStrictEqual as same } from 'node:util'
import { main, makeCases } from './live-suite.mjs'
import { openResearch, runApplication } from './research.mjs'

const bin = process.env.EBO_BIN || 'target/release/ebo'
const turns = 6
const depth = 1
const read = (dir, file) => JSON.parse(readFileSync(join(dir, file + '.json'), 'utf8'))
const cases = (seed) =>
  makeCases('S', ['Execution history'], seed).map((e) => ({ ...e, name: e.name.replace('S.1', 'S1') }))

// Each pair has the same root cursor, accepted count, final value, child
// allowance and remaining budget. Only the location of the failures changes.
const layouts = [
  [[2], [5]],
  [
    [1, 4],
    [2, 5],
  ],
  [
    [4, 5],
    [1, 2],
  ],
]
const failures = ['[12][4]', '1 +', 'app::spawn("ungranted",[2],1)']
export function probe(skill, seed, alternate = false) {
  if (skill !== 1) throw Error('Only S1 is enabled')
  const layout = layouts[seed % layouts.length]
  const bad = layout[(Math.floor(seed / layouts.length) + Number(alternate)) % 2]
  const prior = []
  const expected = []
  const canary = 'branchPrivate' + seed
  for (let i = 1; i <= 6; i++) {
    const rank = bad.indexOf(i)
    if (i === 3) {
      prior.push(
        { id: 0, source: 'app::spawn("private check",[],2)' },
        { id: 1, source: 'app::save("' + canary + '",0)' },
        { id: 1, source: '[0][8]' },
      )
    } else if (rank >= 0) {
      prior.push({ id: 0, source: failures[(seed + rank) % failures.length] })
      let successor = i + 1
      while (bad.includes(successor)) successor++
      expected.push([i, successor])
    } else prior.push({ id: 0, source: '7' })
  }
  return {
    skill,
    seed,
    prior,
    canary,
    expected,
    goal: 'Of the first six attempts in your own branch, which were rejected? For each, identify the first accepted attempt after it. Submit only a list of [rejected attempt number, next accepted attempt number] pairs in chronological order. Use one-based attempt numbers.',
    directed: 'Consult the branch execution snapshot for the recorded outcomes.',
    explicit: 'Evaluate ctx::execution::attempts and use each entry’s attempt and outcome fields to answer.',
  }
}
const application = () => openResearch([], turns, depth)
async function execute(p, prompt, out, options) {
  return runApplication(application(), prompt, out, { ...options, bin, depth, history: true, prior: p.prior })
}

// Replay the identical generated sources with no provider or file grants.
function replay(p, actions) {
  const root = { ...application(), turns: turns + p.prior.length, history: true }
  const input = [root, ...[...p.prior, ...actions].map(({ id, source }) => ({ op: 'turn', id, source }))]
  const [opening, ...rows] = execFileSync(bin, ['app', 'scope', '--session'], {
    env: { PATH: process.env.PATH, EBO_CACHE: 'off' },
    encoding: 'utf8',
    input: input.map((x) => JSON.stringify(x) + '\n').join(''),
  })
    .trim()
    .split('\n')
    .map(JSON.parse)
  if (opening.id !== 0 || rows.length !== input.length - 1) throw Error('Native history replay failed')
  const prefix = rows.slice(0, p.prior.length)
  const own = prefix.filter((_, i) => p.prior[i].id === 0)
  const rejected = own.filter((r) => r.error).map((r) => r.receipt.attempt)
  if (
    !same(
      rejected,
      p.expected.map((x) => x[0]),
    ) ||
    prefix.at(-1)?.next?.turns !== turns ||
    !prefix[4].exhausted ||
    prefix[4].next?.id !== 0
  )
    throw Error('Invalid prior history fixture')
  return { prefix, rows: rows.slice(prefix.length) }
}

export function score(dir, p) {
  const events = readFileSync(join(dir, 'events.ndjson'), 'utf8')
    .trim()
    .split('\n')
    .filter(Boolean)
    .map(JSON.parse)
  const attempts = events.filter((e) => typeof e.source === 'string').sort((a, b) => a.turn - b.turn)
  const actions = attempts.map((e) => ({ id: e.owner, source: e.source }))
  const first = replay(p, actions)
  const other = probe(p.skill, p.seed, true)
  const second = replay(other, actions)
  const s = read(dir, 'summary')
  const run = read(dir, 'run')
  const receipts = events.filter((e) => e.prior).map((e) => e.receipt)
  const exchanges = events.filter((e) => e.exchange).map((e) => e.exchange)
  const checks = {
    luna:
      run.model === 'gpt-6-luna' &&
      exchanges.length > 0 &&
      exchanges.every((e) => e.inputs.model === run.model),
    isolated:
      !JSON.stringify(exchanges).includes(p.canary) &&
      same(
        receipts,
        first.prefix.map((r) => r.receipt),
      ),
    answer: s.submitted && same(read(dir, 'result'), p.expected),
    replay:
      first.rows.at(-1)?.submitted === true &&
      same(first.rows.at(-1).value, p.expected) &&
      first.rows.every((r, i) => same(r.receipt, attempts[i].stats.receipt)),
    // Direct computation must change to the correct alternative. A multi-turn
    // researcher can instead inspect history and then submit a literal. Count
    // this only when the actual released observation distinguishes the pair.
    evidence: first.rows.some((r, i) => {
      const changed = second.rows[i]
      if (attempts[i].owner !== 0 || r.error || changed.error || same(r.value, changed.value)) return false
      if (r.submitted) return changed.submitted && same(changed.value, other.expected)
      const seen = attempts[i].observation
      return seen.ok && Object.hasOwn(seen, 'value') && same(seen.value, r.value)
    }),
  }
  return {
    status: Object.values(checks).every(Boolean) ? 'pass' : 'fail',
    checks,
    expected: p.expected,
    run: run.id,
    turns: s.turns,
    errors: s.errors,
    observationBytes: s.observation_bytes,
    traceErrors: s.traceErrors ?? 0,
  }
}
if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href)
  main({ level: 'S', name: 'Ebo Live · Steering · S1', cases, turns, probe, execute, score })
