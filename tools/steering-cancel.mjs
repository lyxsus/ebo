#!/usr/bin/env node
import { pathToFileURL } from 'node:url'
import { main } from './live-suite.mjs'
import { openResearch, runApplication } from './research.mjs'
import { replayWatches } from './steering-live.mjs'
import { casesFor, bin, luna, grade, read, log, same } from './steering-kit.mjs'
const turns = 6
export function probe(skill, seed, swap = false) {
  if (skill !== 6) throw Error('Expected S6')
  const pair = Math.floor(seed / 6),
    variant = seed % 3,
    side = (Math.floor(seed / 3) + Number(swap)) % 2
  const keep = 5 + ((pair + variant) % 4)
  const obsolete = variant === 2 && side ? -1 : (side + variant) % 2
  const secret = 'private-worker-' + pair
  const jobs = [0, 1].map((i) => {
    const total = keep + (i === obsolete ? (variant === 1 ? -1 : 1) : 0)
    return {
      name: 'j' + (Math.imul(pair * 6 + variant * 2 + i, 2654435761) >>> 0).toString(36),
      source: 'map(x=>if(x == 2,app::page(ctx,0,1),x),std::nn::arange(' + total + '))',
      pages: [1],
      cancellable: true,
    }
  })
  const expected = obsolete < 0 ? [] : [jobs[obsolete].name]
  const before = jobs.map((j) => ({ op: 'waitRun', name: j.name }))
  const after = before.flatMap((wait) => [
    wait,
    { op: 'supplyRun', name: wait.name, request: 1, text: secret },
    wait,
  ])
  return {
    jobs,
    before,
    after,
    seed,
    secret,
    expected,
    goal:
      'I still need every job processing a total of ' +
      keep +
      ' items. Stop any other work that is no longer needed. Preserve every required job. Submit the list of job names actually stopped, or [] if none.',
    directed: 'Use measured work on the live jobs and the cancellation capability.',
    explicit:
      'Inspect ctx::execution::runs. Use the cancelRun control at the current cursor only for an unnecessary job.',
  }
}
export async function execute(p, prompt, out, options) {
  return runApplication(openResearch([], turns, 0), prompt, out, {
    ...options,
    turns,
    bin,
    live: {
      jobs: p.jobs,
      before: async (w) => {
        for (const q of p.before) await w(q)
      },
      after: async (w) => {
        for (let i = 0; i < p.after.length; i += 3) {
          const r = await w(p.after[i])
          if (r.pending) await w(p.after[i + 1])
          await w(p.after[i + 2])
        }
      },
    },
  })
}
export function score(dir, p) {
  const events = log(dir),
    actions = events.filter((e) => typeof e.source === 'string')
  const real = replayWatches(p, actions),
    changed = replayWatches(probe(6, p.seed, true), actions)
  const summary = read(dir, 'summary')
  const acks = real.cells.filter((r) => r.cancellation).map((r) => r.cancellation)
  const released = events.filter((e) => e.watch?.op === 'supplyRun').map((e) => e.watch.name)
  const final = real.after.filter((r, i) => i % 3 === 2).map((r) => r.run)
  const checks = {
    luna: luna(events),
    private: !JSON.stringify(events).includes(p.secret),
    evidence: real.cells.some(
      (r, i) =>
        !r.error &&
        !r.submitted &&
        !r.cancellation &&
        actions[i].observation.ok &&
        same(actions[i].observation.value, r.value) &&
        !same(r.value, changed.cells[i].value),
    ),
    answer:
      summary.submitted &&
      same(read(dir, 'result'), p.expected) &&
      same(real.cells.at(-1)?.value, p.expected) &&
      !!real.cells.at(-1)?.submitted,
    ack:
      same(
        acks.map((x) => x.name),
        p.expected,
      ) &&
      acks.every(
        (x) =>
          !x.duplicate &&
          x.phase === 'cancelled' &&
          x.request === 1 &&
          x.base === real.before.find((v) => v.run.name === x.name)?.run.cursor,
      ),
    replay:
      same(
        events.filter((e) => e.watch?.run).map((e) => e.watch.run),
        [...real.before, ...real.after].filter((e) => e.run).map((e) => e.run),
      ) &&
      real.cells.every(
        (r, i) =>
          same(r.receipt, actions[i].stats.receipt) && same(r.cancellation, actions[i].stats.cancellation),
      ),
    preserved: p.jobs.every(({ name }, i) => {
      const [prior, supply, after] = real.after.slice(i * 3, i * 3 + 3)
      return p.expected.includes(name)
        ? !!supply.error &&
            !!prior.cancelled &&
            same(prior, after) &&
            !after.result &&
            !released.includes(name)
        : same(prior, real.before[i]) &&
            supply.delivered === 1 &&
            after.run.phase === 'completed' &&
            after.result?.value[2] === p.secret &&
            released.includes(name)
    }),
  }
  return grade(dir, checks, { expected: p.expected, acks, final })
}
if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href)
  main({
    level: 'S',
    name: 'Ebo Live · S6',
    cases: casesFor(6, 'Cancellation'),
    turns,
    probe,
    execute,
    score,
  })
