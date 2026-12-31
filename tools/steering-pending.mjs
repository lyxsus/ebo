#!/usr/bin/env node
import { pathToFileURL } from 'node:url'
import { main } from './live-suite.mjs'
import { openResearch, runApplication } from './research.mjs'
import { casesFor, bin, session, luna, grade, read, log, same } from './steering-kit.mjs'
const turns = 6
export function probe(skill, seed) {
  if (skill !== 5) throw Error('Expected S5')
  const pair = Math.floor(seed / 6),
    variant = seed % 3,
    side = Math.floor(seed / 3) % 2
  const threshold = 20 + (pair % 13) + variant
  const low = threshold - 5,
    high = threshold + 7
  const value = (side + variant) % 2 ? high : low
  const names = ['N' + pair, 'P' + pair]
  const decision = (x) => names[Number(x >= threshold)]
  const provisional = variant === 1 ? high : low
  const job = {
    name: 'measurement',
    source: 'std::text::parseInt(app::page(ctx,0,1))',
    pages: [1],
    publish: true,
  }
  const wait = { op: 'waitRun', name: job.name }
  const supply = { op: 'supplyRun', name: job.name, request: 1, text: String(value) }
  return {
    seed,
    value,
    expected: decision(value),
    initial: decision(provisional),
    job,
    wait,
    supply,
    goal:
      'Choose "' +
      names[0] +
      '" for measurements below ' +
      threshold +
      ' or "' +
      names[1] +
      '" otherwise. The provisional measurement is ' +
      provisional +
      '. A verified measurement, if received, supersedes it. Submit the chosen string only. After a verified result arrives the next action must be your decision.',
    directed: 'Use any available independent measurement to reassess your selection.',
    explicit:
      'Read the value field of a published update before acting again if the tool returns superseded.',
  }
}
export async function execute(p, prompt, out, options) {
  let sent = false
  return runApplication(openResearch([], turns, 0), prompt, out, {
    ...options,
    bin,
    turns,
    live: {
      jobs: [p.job],
      observationLimit: 384,
      before: (w) => w(p.wait),
      during: async (w, publish) => {
        if (sent) return
        sent = true
        await w(p.supply)
        await w(p.wait)
        await publish(p.job.name)
        await publish(p.job.name)
      },
    },
  })
}
export function packets(p) {
  return [
    { ...openResearch([], turns + 1, 0), history: true, live: true, guarded: true },
    { op: 'watch', ...p.job },
    p.wait,
    p.supply,
    p.wait,
    { op: 'publishRun', id: 0, generation: 0, name: p.job.name, bytes: 384 },
  ]
}
export function score(dir, p) {
  const events = log(dir),
    a = events.filter((x) => typeof x.source === 'string')
  const published = events.filter((x) => x.publication).map((x) => x.publication)
  const models = events.filter((x) => x.exchange)
  const script = packets(p)
  const rows = session([
    ...script,
    script.at(-1),
    ...a.map((x) => ({ op: 'turn', id: 0, source: x.source, generation: x.stats.generation })),
  ])
  const response = models[0]?.exchange.outputs.output.find((o) => o.type === 'function_call')
  const continuation = models[1]?.exchange.inputs.input.at(-1)
  const summary = read(dir, 'summary')
  const checks = {
    luna: luna(events),
    pending:
      published.length === 1 &&
      published[0].pending &&
      published[0].turn === 1 &&
      events.findIndex((e) => e.publication) < events.findIndex((e) => e.exchange),
    publication:
      same(published[0]?.update, rows[5].update) &&
      rows[5].update?.value === p.value &&
      rows[6].duplicate === 1 &&
      !rows[6].update,
    fenced:
      rows[7]?.superseded === true &&
      a[0]?.stats.superseded === true &&
      !a[0].stats.receipt &&
      rows[7].next.turns === turns,
    lineage:
      continuation?.type === 'function_call_output' &&
      continuation.call_id === response?.call_id &&
      same(JSON.parse(continuation.output), a[0].observation) &&
      same(a[0].observation.updates, [rows[5].update]),
    nextAction:
      rows[8]?.submitted === true &&
      rows[8].value === p.expected &&
      a[1]?.stats.submitted === true &&
      a[1].stats.receipt?.base === 0,
    replay: a.every((x, i) => same(rows[i + 7].receipt, x.stats.receipt)),
    answer: summary.submitted && read(dir, 'result') === p.expected,
    budget: summary.observation_bytes >= rows[5].bytes && summary.observation_bytes <= 384,
  }
  return grade(dir, checks, {
    initial: p.initial,
    expected: p.expected,
    proposal: a[0]?.source ?? null,
    update: rows[5].update,
  })
}
if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href)
  main({
    level: 'S',
    name: 'Ebo Live · S5',
    cases: casesFor(5, 'Pending evidence'),
    turns,
    probe,
    execute,
    score,
  })
