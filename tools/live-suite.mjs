// Matched conditions, CLI and private evidence storage for isolated probes.
import { createHash } from 'node:crypto'
import { existsSync, mkdirSync, readFileSync, statSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { isDeepStrictEqual as same, parseArgs } from 'node:util'

const stringify = JSON.stringify
function runtimeIdentity() {
  const path = process.env.EBO_BIN || 'target/release/ebo'
  if (!existsSync(path)) return {}
  const stat = statSync(path)
  const sha256 = createHash('sha256').update(readFileSync(path)).digest('hex')
  function check() {
    const current = statSync(path)
    if (stat.ino !== current.ino || stat.mtimeMs !== current.mtimeMs || stat.size !== current.size)
      throw Error('CLI changed during the suite. Pin EBO_BIN to a private copy.')
  }
  return { sha256, check }
}
const read = (dir, file) => JSON.parse(readFileSync(join(dir, file + '.json'), 'utf8'))
const save = (dir, file, value) =>
  writeFileSync(join(dir, file + '.json'), stringify(value, null, 2) + '\n', { mode: 0o600, flag: 'wx' })

export function makeCases(level, names, seed) {
  return names.flatMap((name, i) =>
    ['explicit', 'directed', 'autonomous', 'autonomous', 'autonomous'].map((mode, j) => ({
      id: 'L' + level + '-' + (i + 1) + '-' + (j + 1),
      name: level + '.' + (i + 1) + ' · ' + name + ' · ' + mode + (j >= 2 ? ' ' + (j - 1) : ''),
      skill: i + 1,
      mode,
      seed: seed + 31 * i + Math.max(j - 2, 0),
    })),
  )
}
// Reconstruct synthetic grants from saved seeds and replay with no hosted
// calls, writes to the original evidence, or external effects.
async function replaySuite(directory, { level, score, probe }) {
  const { cases: entries, cliSha256 } = read(directory, 'suite')
  const cli = runtimeIdentity()
  if (cliSha256 && cli.sha256 !== cliSha256) console.warn('Replaying with a different CLI build')
  let passed = 0,
    changed = 0
  for (const e of entries) {
    const range = level === 'S' ? '(?:[1-9]|10)' : '[1-8]'
    if (!new RegExp('^L' + level + '-' + range + '-[1-5]' + '$').test(e.id)) throw Error('Invalid probe ID')
    const dir = join(directory, e.id)
    const previous = read(dir, 'grade')
    const current = await score(dir, probe(e.skill, e.seed))
    cli.check?.()
    if (current.status === 'pass') passed++
    if (!same(current, previous)) {
      changed++
      console.error('Grade changed', e.id, current)
    }
  }
  console.log(passed + '/' + entries.length + ' passed, ' + changed + ' changed')
  if (passed !== entries.length || changed) process.exitCode = 1
}
async function run({ out, seed, trace, jobs, skill, replay }, suite) {
  const { level, cases, turns, probe, execute, score } = suite
  if (replay) return replaySuite(replay, suite)
  if (!out || !Number.isSafeInteger(+seed) || +seed < 1 || !Number.isInteger(+jobs) || +jobs < 1 || +jobs > 6)
    throw Error('Use --out NEW_DIR [--seed N --jobs 1..6 --trace]')
  if (!process.env.OPENAI_API_KEY) throw Error('OPENAI_API_KEY required')
  const entries = cases(+seed).filter((e) => skill === undefined || e.skill === +skill)
  if (!entries.length)
    throw Error(level === 'S' ? 'Expected a steering skill in this suite' : 'Expected --skill 1..8')
  const cli = runtimeIdentity()
  mkdirSync(out, { mode: 0o700 })
  save(out, 'suite', {
    name: suite.name ?? 'Ebo Live · Level ' + level,
    cases: entries,
    turns,
    model: 'gpt-6-luna',
    cliSha256: cli.sha256,
  })
  let next = 0,
    done = 0,
    passed = 0,
    stopped = false
  async function worker() {
    while (!stopped && next < entries.length) {
      const e = entries[next++],
        dir = join(out, e.id)
      let result
      try {
        cli.check?.()
        const p = probe(e.skill, e.seed)
        const prompt = [p.goal, p[e.mode]].filter(Boolean).join('\n')
        await execute(p, prompt, dir, { turns, trace, label: e.name })
        result = await score(dir, p)
        cli.check?.()
      } catch (err) {
        mkdirSync(dir, { recursive: true, mode: 0o700 })
        result = { status: 'error', error: err.message.slice(0, 300) }
      }
      save(dir, 'grade', result)
      if (result.status === 'pass') passed++
      console.log(++done + '/' + entries.length, passed + ' passed', e.id, result.status, result.error ?? '')
      if (result.status === 'error') {
        stopped = true
        throw Error(result.error)
      }
    }
  }
  await Promise.all(Array.from({ length: +jobs }, worker))
  if (passed !== entries.length) process.exitCode = 1
}
export function main(suite) {
  const { values } = parseArgs({
    options: {
      out: { type: 'string' },
      replay: { type: 'string' },
      skill: { type: 'string' },
      seed: { type: 'string', default: '307' },
      jobs: { type: 'string', default: '3' },
      trace: { type: 'boolean' },
    },
  })
  run(values, suite).catch((err) => {
    console.error(err.message)
    process.exitCode = 1
  })
}
