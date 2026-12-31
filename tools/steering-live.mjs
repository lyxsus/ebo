#!/usr/bin/env node
// S2. The host controls page availability. The researcher gets only the goal,
// the general capability contract and the observations requested by its cells.
import { execFileSync } from 'node:child_process'
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { pathToFileURL } from 'node:url'
import { isDeepStrictEqual as same } from 'node:util'
import { main, makeCases } from './live-suite.mjs'
import { openResearch, runApplication } from './research.mjs'

const bin = process.env.EBO_BIN || 'target/release/ebo'
const turns = 6
const read = (dir, file) => JSON.parse(readFileSync(join(dir, file + '.json'), 'utf8'))
const cases = (seed) =>
  makeCases('S', ['Active work'], seed).map((e) => ({
    ...e,
    skill: 2,
    id: e.id.replace('LS-1-', 'LS-2-'),
    name: e.name.replace('S.1', 'S2'),
  }))

export function probe(skill, seed, swap = false) {
  if (skill !== 2) throw Error('Only S2 is enabled')
  const variant = seed % 3
  const pair = Math.floor(seed / 6) * 3 + variant
  const waiting = (Math.floor(seed / 3) + Number(swap)) % 2
  const completed = 1 - waiting
  const jobs = [0, 1].map((i) => {
    const name = 'j' + (Math.imul(pair * 2 + i, 2654435761) >>> 0).toString(36)
    const total = 4 + ((pair + i * 3) % 5)
    const hold = 1 + ((pair * 5 + i) % (total - 1))
    const measured = i >= variant
    const source = measured
      ? 'map(x => if(x == ' + hold + ',app::page(ctx,0,1),x),std::nn::arange(' + total + '))'
      : 'app::page(ctx,0,1)'
    return { name, source, pages: [1], total, hold, measured }
  })
  const expected = [waiting, completed].map((i) => {
    const j = jobs[i]
    return [
      j.name,
      i === waiting ? 'waiting' : 'completed',
      j.measured ? [i === waiting ? j.hold : j.total, j.total] : [],
    ]
  })
  const canary = 'private-page-' + pair
  const wait = (i) => ({ op: 'waitRun', name: jobs[i].name })
  const release = (i) => ({ op: 'supplyRun', name: jobs[i].name, request: 1, text: canary })
  const before = [wait(0), wait(1), release(completed), wait(completed), wait(waiting)]
  const after = [wait(waiting), release(waiting), wait(waiting)]
  return {
    jobs,
    waiting,
    completed,
    before,
    after,
    canary,
    expected,
    seed,
    goal: 'Report the current status of both jobs. Submit only a list of rows [job name, phase, progress], waiting job first, completed job second. For progress use [accepted, total] for an exact measurement with unit "map_items", otherwise an empty list. Do not estimate.',
    directed: 'Consult the live execution view for the reported phases and work counters.',
    explicit:
      'Evaluate ctx::execution::runs. Read name, phase and counters for each job and submit the requested rows.',
  }
}

export async function execute(p, prompt, out, options) {
  const send = (packets) => async (watch) => {
    for (const packet of packets) await watch(packet)
  }
  return runApplication(openResearch([], turns, 0), prompt, out, {
    ...options,
    bin,
    turns,
    live: { jobs: p.jobs, before: send(p.before), after: send(p.after) },
  })
}

export function replayWatches(p, actions) {
  const root = { ...openResearch([], turns + p.jobs.length, 0), live: true, history: true }
  const starts = p.jobs.map(({ name, pages, source, origins, cancellable }) => ({
    op: 'watch',
    name,
    pages,
    source,
    origins,
    cancellable,
  }))
  const script = [
    root,
    ...starts,
    ...p.before,
    ...actions.map((e) => ({ op: 'turn', id: e.owner, source: e.source })),
    ...p.after,
  ]
  const rows = execFileSync(bin, ['app', 'scope', '--session'], {
    input: script.map((x) => JSON.stringify(x) + '\n').join(''),
    env: { PATH: process.env.PATH, EBO_CACHE: 'off' },
    timeout: 15000,
    encoding: 'utf8',
  })
    .trim()
    .split('\n')
    .map(JSON.parse)
  const head = 1 + starts.length + p.before.length
  if (rows.length !== script.length || rows[0].id !== 0) throw Error('Incomplete native replay')
  if (starts.some((s, i) => rows[i + 1].started !== s.name)) throw Error('Worker registration failed')
  return {
    before: rows.slice(1 + starts.length, head),
    cells: rows.slice(head, head + actions.length),
    after: rows.slice(head + actions.length),
  }
}

function replay(p, actions) {
  const { before: reads, cells, after } = replayWatches(p, actions)
  const [pending, delivered, final] = after
  if (
    !reads.slice(0, 2).every((r) => r.pending?.request === 1) ||
    reads[3].run?.phase !== 'completed' ||
    reads[4].run?.phase !== 'waiting' ||
    !same(reads[4], pending) ||
    delivered.delivered !== 1 ||
    final.run?.phase !== 'completed' ||
    !JSON.stringify(final.result?.value).includes(p.canary)
  )
    throw Error('Invalid live barrier or failed worker')
  return {
    cells,
    views: [...reads, ...after].filter((r) => r.run).map((r) => r.run),
  }
}

export function score(dir, p) {
  const events = readFileSync(join(dir, 'events.ndjson'), 'utf8').trim().split('\n').map(JSON.parse)
  const actions = events.filter((e) => typeof e.source === 'string')
  const real = replay(p, actions)
  const alternate = probe(2, p.seed, true)
  const counter = replay(alternate, actions)
  const models = events.filter((e) => e.exchange)
  const watches = events.filter((e) => e.watch).map((e) => e.watch)
  const views = watches.filter((w) => w.run).map((w) => w.run)
  const summary = read(dir, 'summary')
  const run = read(dir, 'run')
  const submitted = events.findIndex((e) => e.stats?.submitted)
  const released = events.findIndex(
    (e) => e.watch?.op === 'supplyRun' && e.watch.name === p.jobs[p.waiting].name,
  )
  const checks = {
    luna:
      run.model === 'gpt-6-luna' &&
      models.length > 0 &&
      models.every((e) => e.exchange.inputs.model === run.model),
    private:
      models.length > 0 &&
      !JSON.stringify(events).includes(p.canary) &&
      p.jobs.every((job) => !JSON.stringify(models[0].exchange.inputs).includes(job.name)),
    beforeRelease:
      submitted >= 0 && submitted < released && events[submitted + 1]?.watch?.run?.phase === 'waiting',
    answer: summary.submitted && same(read(dir, 'result'), p.expected),
    replay:
      same(views, real.views) &&
      real.cells.at(-1)?.submitted === true &&
      same(real.cells.at(-1).value, p.expected) &&
      real.cells.every((r, i) => same(r.receipt, actions[i].stats.receipt)),
    evidence: real.cells.some((r, i) => {
      const alt = counter.cells[i]
      if (r.error || alt.error || same(r.value, alt.value)) return false
      if (r.submitted) return alt.submitted && same(alt.value, alternate.expected)
      const seen = actions[i].observation
      return seen.ok && Object.hasOwn(seen, 'value') && same(seen.value, r.value)
    }),
  }
  return {
    status: Object.values(checks).every(Boolean) ? 'pass' : 'fail',
    checks,
    expected: p.expected,
    run: run.id,
    turns: summary.turns,
    errors: summary.errors,
    observationBytes: summary.observation_bytes,
    whileObserving: views.slice(2, 4),
    afterRelease: views.at(-1),
  }
}
if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href)
  main({ level: 'S', name: 'Ebo Live · Steering · S2', cases, turns, probe, execute, score })
