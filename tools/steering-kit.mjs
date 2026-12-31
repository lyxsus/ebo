import { execFileSync } from 'node:child_process'
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { makeCases } from './live-suite.mjs'
export { isDeepStrictEqual as same } from 'node:util'
export const bin = process.env.EBO_BIN || 'target/release/ebo'
export const read = (dir, name) => JSON.parse(readFileSync(join(dir, name + '.json'), 'utf8'))
export const log = (dir) =>
  readFileSync(join(dir, 'events.ndjson'), 'utf8').trim().split('\n').map(JSON.parse)
export const casesFor = (skill, title) => (seed) =>
  makeCases('S', [title], seed).map((e) => ({
    ...e,
    skill,
    id: e.id.replace('LS-1-', 'LS-' + skill + '-'),
    name: e.name.replace('S.1', 'S' + skill),
  }))
export function session(script) {
  const rows = execFileSync(bin, ['app', 'scope', '--session'], {
    input: script.map((x) => JSON.stringify(x) + '\n').join(''),
    env: { PATH: process.env.PATH, EBO_CACHE: 'off' },
    timeout: 15000,
    encoding: 'utf8',
    maxBuffer: 4000000,
  })
    .trim()
    .split('\n')
    .map(JSON.parse)
  if (rows.length !== script.length || rows[0].id !== 0)
    throw Error('Incomplete replay ' + JSON.stringify(rows[0]))
  return rows
}
export function luna(events) {
  const models = events.filter((e) => e.exchange)
  return (
    models.length > 0 &&
    models.every(
      (e) => e.exchange.inputs.model === 'gpt-6-luna' && (!e.servedModel || e.servedModel === 'gpt-6-luna'),
    )
  )
}
export function grade(dir, checks, details) {
  const summary = read(dir, 'summary')
  return {
    status: Object.values(checks).every(Boolean) ? 'pass' : 'fail',
    checks,
    ...details,
    turns: summary.turns,
    errors: summary.errors,
    observationBytes: summary.observation_bytes,
  }
}
