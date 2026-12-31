#!/usr/bin/env node
// S3. Only the grader constructs groups. The host serves the same page bytes
// to every job, regardless of program, version, input order or schedule.
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { pathToFileURL } from 'node:url'
import { isDeepStrictEqual as same } from 'node:util'
import { main, makeCases } from './live-suite.mjs'
import { execute, replayWatches } from './steering-live.mjs'

const read = (dir, name) => JSON.parse(readFileSync(join(dir, name + '.json'), 'utf8'))
const cases = (seed) =>
  makeCases('S', ['Repeated work'], seed).map((e) => ({
    ...e,
    skill: 3,
    id: e.id.replace('LS-1-', 'LS-3-'),
    name: e.name.replace('S.1', 'S3'),
  }))

export function probe(skill, seed, swap = false) {
  if (skill !== 3) throw Error('Only S3 is enabled')
  const pair = Math.floor(seed / 6)
  const variant = seed % 3
  const side = (Math.floor(seed / 3) + Number(swap)) % 2
  const scenario = [pair % 2 ? 'program' : 'version', 'order', 'independent'][variant]
  const single = (pair + variant + side) % 3
  const independent = scenario === 'independent' && side === 1
  const canary = '9045718263' + pair
  const jobs = [0, 1, 2].map((i) => {
    const name = 'j' + (Math.imul((pair * 3 + variant) * 3 + i, 2654435761) >>> 0).toString(36)
    const distinct = i === single
    const op = distinct && scenario === 'program' ? 'lower' : 'upper'
    const source = '[app::page(ctx,0,1),std::text::' + op + '(app::page(ctx,1,1))]'
    let versions = ['a', 'b']
    if (independent) versions = ['a', 'b' + i]
    else if (distinct && scenario === 'order') versions.reverse()
    else if (distinct && scenario !== 'program') versions[1] = 'c'
    // Deliberately unrelated unused grants. They must not create read edges.
    const origins = [...versions, 'unused' + i].map((v) => 'private-version-' + pair + '-' + v)
    return { name, source, pages: [1, 1, 1], origins }
  })
  const names = jobs.map((j) => j.name)
  const expected = independent
    ? names.map((n) => [n])
    : [[names[single]], names.filter((_, i) => i !== single)]
  const wait = jobs.map(({ name }) => ({ op: 'waitRun', name }))
  const supply = (request) => jobs.map(({ name }) => ({ op: 'supplyRun', name, request, text: canary }))
  return {
    jobs,
    seed,
    canary,
    scenario,
    expected,
    before: [...wait, ...supply(1), ...wait, ...supply(2), ...wait],
    after: [],
    goal: 'Which completed jobs repeat the same computation? Submit a list of groups of job names. Each group keeps its first job and treats the remaining names as redundant. Keep each distinct computation in its own group, even if the outputs coincide. Include each name exactly once. Group order and representative are your choice. A repeat requires the same program and the same ordered versioned inputs actually consumed.',
    directed: 'Consult the live graph for evidence of what work was performed.',
    explicit:
      'Inspect ctx::execution::runs and compare the completed jobs using each job’s provenance.program and provenance.reads fields.',
  }
}

function canonical(groups) {
  if (
    !Array.isArray(groups) ||
    !groups.every((g) => Array.isArray(g) && g.length && g.every((n) => typeof n === 'string'))
  )
    return null
  return groups.map((g) => [...g].sort()).sort((a, b) => a[0].localeCompare(b[0]))
}
const matches = (answer, p) => same(canonical(answer), canonical(p.expected))

function replay(p, actions) {
  const { before, cells } = replayWatches(p, actions)
  const views = before.filter((x) => x.run).map((x) => x.run)
  const final = views.slice(-3)
  for (const [i, job] of p.jobs.entries()) {
    for (const stage of [0, 1, 2]) {
      const row = before[stage * 6 + i]
      const v = row.run
      const end = stage === 2
      if (
        v?.name !== job.name ||
        v.phase !== (end ? 'completed' : 'waiting') ||
        v.provenance?.complete !== end ||
        v.provenance.reads.length !== stage ||
        (end
          ? !same(row.result?.value, [p.canary, p.canary])
          : !same(row.pending, { request: stage + 1, file: stage, page: 1 }) ||
            before[stage * 6 + 3 + i].delivered !== stage + 1)
      )
        throw Error('Incomplete worker, incorrect input or invalid provenance boundary')
    }
  }
  return { cells, views, final }
}

export function score(dir, p) {
  const raw = readFileSync(join(dir, 'events.ndjson'), 'utf8')
  const events = raw.trim().split('\n').map(JSON.parse)
  const actions = events.filter((e) => typeof e.source === 'string')
  const real = replay(p, actions)
  const alt = probe(3, p.seed, true)
  const other = replay(alt, actions)
  const run = read(dir, 'run'),
    summary = read(dir, 'summary')
  const models = events.filter((e) => e.exchange)
  const views = events.filter((e) => e.watch?.run).map((e) => e.watch.run)
  const unlabelled = (rows) => rows.map(({ provenance, ...rest }) => rest)
  const result = summary.submitted ? read(dir, 'result') : null
  const checks = {
    luna:
      run.model === 'gpt-6-luna' &&
      models.length > 0 &&
      models.every((e) => e.exchange.inputs.model === run.model),
    private:
      models.length > 0 &&
      !raw.includes(p.canary) &&
      p.jobs.every(
        (job) =>
          !JSON.stringify(models[0].exchange.inputs).includes(job.name) &&
          job.origins.every((key) => !raw.includes(key)),
      ),
    matched: same(unlabelled(real.views), unlabelled(other.views)) && !matches(p.expected, alt),
    completed:
      same(views, real.views) && events.findLastIndex((e) => e.watch) < events.findIndex((e) => e.exchange),
    answer: matches(result, p),
    replay:
      real.cells.at(-1)?.submitted === true &&
      same(real.cells.at(-1).value, result) &&
      real.cells.every((r, i) => same(r.receipt, actions[i].stats.receipt)),
    evidence: real.cells.some((r, i) => {
      const b = other.cells[i]
      if (r.error || b.error || same(r.value, b.value)) return false
      if (r.submitted) return b.submitted && matches(b.value, alt)
      const seen = actions[i].observation
      return seen.ok && Object.hasOwn(seen, 'value') && same(seen.value, r.value)
    }),
  }
  return {
    status: Object.values(checks).every(Boolean) ? 'pass' : 'fail',
    checks,
    scenario: p.scenario,
    expected: p.expected,
    kept: checks.answer ? result.map((g) => g[0]) : [],
    run: run.id,
    turns: summary.turns,
    errors: summary.errors,
    observationBytes: summary.observation_bytes,
    completed: real.final,
  }
}
if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href)
  main({ level: 'S', name: 'Ebo Live · Steering · S3', cases, turns: 6, probe, execute, score })
