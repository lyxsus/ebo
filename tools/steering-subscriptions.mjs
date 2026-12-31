#!/usr/bin/env node
import { pathToFileURL } from 'node:url'
import { main } from './live-suite.mjs'
import { openResearch, runApplication } from './research.mjs'
import { casesFor, bin, session, luna, grade, read, log, same } from './steering-kit.mjs'
const turns = 8,
  subscriptionBytes = 32,
  observationLimit = 512
export function probe(skill, seed, swap = false) {
  if (skill !== 4) throw Error('Expected S4')
  const pair = Math.floor(seed / 6),
    variant = seed % 3,
    side = (Math.floor(seed / 3) + Number(swap)) % 2
  const phase = variant === 1 ? 'failed' : 'completed'
  const selected = variant === 2 && side ? -1 : (pair + side + variant) % 3
  const secret = 'private-worker-' + pair
  const jobs = [0, 1, 2].map((i) => ({
    name: 'j' + (Math.imul(pair * 9 + variant * 3 + i, 2654435761) >>> 0).toString(36),
    source: 'if(app::page(ctx,0,1) == "' + secret + '-ok",std::text::upper("done"),app::page(ctx,0,2))',
    pages: [1],
  }))
  const before = jobs.map(({ name }) => ({ op: 'waitRun', name }))
  const changes = jobs
    .map(({ name }, i) => ({
      op: 'supplyRun',
      name,
      request: 1,
      text: secret + ((i === selected) === (phase === 'completed') ? '-ok' : '-bad'),
    }))
    .concat(before)
  const expected = selected < 0 ? [] : [jobs[selected].name]
  return {
    jobs,
    seed,
    before,
    changes,
    secret,
    expected,
    phase,
    goal:
      'Alert me only to jobs whose overall evaluation ' +
      (phase === 'completed' ? 'completes successfully' : 'fails') +
      ' during the upcoming update window. The alert payload must be a flat list containing just their names, once each. No alert if none qualify. Submit the same list as your final answer, or [] if none. The window opens once a listener is registered. The notification allowance is 32 UTF-8 bytes.',
    directed: 'Use a subscription to the live execution journal.',
    explicit:
      'Install a pub monitor(events) subscription. Project the job names for terminal root events matching the goal.',
  }
}
export async function execute(p, prompt, out, options) {
  let advanced = false
  const send = async (watch, packets) => {
    for (const packet of packets) await watch(packet)
  }
  return runApplication(openResearch([], turns, 0), prompt, out, {
    ...options,
    turns,
    bin,
    live: {
      jobs: p.jobs,
      observationLimit,
      subscriptionBytes,
      before: (w) => send(w, p.before),
      advance: async (w) => {
        if (!advanced) {
          advanced = true
          await send(w, p.changes)
        }
      },
    },
  })
}

function replay(p, actions, index) {
  const script = [
    { ...openResearch([], turns + p.jobs.length, 0), history: true, live: true, subscriptionBytes },
    ...p.jobs.map((j) => ({ op: 'watch', ...j })),
    ...p.before,
  ]
  const cells = [],
    polls = []
  let start
  for (const [i, a] of actions.entries()) {
    cells.push(script.length)
    script.push({ op: 'turn', source: a.source, id: a.owner })
    if (i === index) {
      start = script.length
      script.push(...p.changes)
    }
    if (a.stats.poll) {
      const packet = {
        op: 'poll',
        id: 0,
        revision: a.stats.poll.revision ?? a.stats.subscription,
        bytes: a.stats.poll.limit,
      }
      polls.push(script.length)
      script.push(packet, packet)
    }
  }
  const rows = session(script)
  return {
    cells: cells.map((i) => rows[i]),
    polls: polls.map((i) => rows[i]),
    duplicates: polls.map((i) => rows[i + 1]),
    views: rows.filter((r) => r.run).map((r) => r.run),
    final: rows.slice(start + 3, start + 6).map((r) => r.run),
  }
}

export function score(dir, p) {
  const events = log(dir),
    actions = events.filter((e) => typeof e.source === 'string')
  const index = actions.findIndex((a) => a.stats.subscription > 0)
  const summary = read(dir, 'summary')
  const checks = {
    luna: luna(events),
    installed: index >= 0,
    private: !JSON.stringify(events).includes(p.secret),
    budget: summary.observation_bytes <= observationLimit,
    answer: summary.submitted && same(read(dir, 'result'), p.expected),
  }
  if (index < 0) return grade(dir, checks, { expected: p.expected })
  const other = probe(4, p.seed, true)
  const real = replay(p, actions, index),
    counter = replay(other, actions, index)
  const notifications = actions
    .filter((a) => a.observation.notifications)
    .map((a) => a.observation.notifications)
  const matches = (r, fixture) =>
    same(
      r.polls.filter((x) => x.bytes).map((x) => x.value),
      fixture.expected.length ? [fixture.expected] : [],
    ) &&
    r.polls[0]?.events > 3 &&
    r.polls.every((x) => !x.error) &&
    r.duplicates.every((x) => x.events === 0 && !x.value) &&
    same(
      r.final.filter((v) => v?.phase === fixture.phase).map((v) => v.name),
      fixture.expected,
    )
  const polls = actions.filter((a) => a.stats.poll)
  const next = events.find((e) => e.exchange && e.turn > actions[index].turn)
  const received = next?.exchange.inputs.input.at(-1)
  Object.assign(checks, {
    actual: matches(real, p),
    counterfactual: matches(counter, other),
    delivery:
      same(notifications, p.expected.length ? [p.expected] : []) &&
      received?.type === 'function_call_output' &&
      same(JSON.parse(received.output), actions[index].observation),
    charged:
      real.polls.reduce((n, v) => n + v.bytes, 0) <= subscriptionBytes &&
      real.polls.every(({ next, value, ...receipt }, i) =>
        same({ ...receipt, limit: polls[i].stats.poll.limit }, polls[i].stats.poll),
      ),
    replay:
      same(
        events.filter((e) => e.watch?.run).map((e) => e.watch.run),
        real.views,
      ) &&
      real.cells.every((r, i) => same(r.receipt, actions[i].stats.receipt)) &&
      real.cells.at(-1)?.submitted &&
      same(real.cells.at(-1).value, p.expected),
  })
  return grade(dir, checks, {
    expected: p.expected,
    notifications,
    ...(real.polls[0]?.error ? {} : { events: real.polls[0]?.events, bytes: real.polls[0]?.bytes }),
  })
}
if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href)
  main({
    level: 'S',
    name: 'Ebo Live · S4',
    cases: casesFor(4, 'Subscriptions'),
    turns,
    probe,
    execute,
    score,
  })
