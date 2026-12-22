import { strict as assert } from 'node:assert'
import { realpathSync, mkdtempSync, writeFileSync, rmSync } from 'node:fs'
import { spawnSync } from 'node:child_process'
import { isDeepStrictEqual } from 'node:util'
import { execute } from './probe.mjs'
import { examples, files } from './catalog.mjs'
import { compareDecoder } from './parity-decoder.mjs'
const root = realpathSync('../examples') + '/'
const bin = process.env.EBO_BIN || '../target/debug/ebo'
let same = 0,
  rejected = 0,
  diff = 0,
  normalized = 0
// Preserve blank-node equality and inequality throughout each report.
function canonical(value, key) {
  const ids = new Map()
  if (key === 'names/instances.ebo' && value?.values?.left) {
    // Rejected keys are enumerated in random blank label order. Anchor the
    // original instance first and keep the full rejection record for each.
    value = structuredClone(value)
    const original = value.values.left.keys[0][0]
    value.values.independent.rejected.sort(
      (a, b) => Number(b.key[0] === original) - Number(a.key[0] === original),
    )
  }
  if (key === 'reasoning/anonymous.ebo' && value?.observations) {
    value = structuredClone(value)
    const { evidence, values } = value.observations[3].results[0]
    // SHACL maxCount checks a set. Keep both asserted paths and their spans.
    evidence.roots.sort((a, b) => a - b)
    evidence.steps.sort((a, b) => a.id - b.id)
    const order = evidence.steps.map((s) => s.triple[2])
    values.sort((a, b) => order.indexOf(a) - order.indexOf(b))
  }
  const text = JSON.stringify(value, (k, v) =>
    key === 'compiler/plans.ebo' && k === 'measuredNs' ? v?.length : v,
  )
  return text.replace(/_:[0-9a-f]{24,32}\b/g, (label) => {
    if (!ids.has(label)) ids.set(label, ids.size)
    return '_:local' + ids.get(label)
  })
}
function first(a, b, path = '') {
  if (isDeepStrictEqual(a, b)) return ''
  if (a && b && typeof a === 'object' && typeof b === 'object') {
    for (const k of new Set([...Object.keys(a), ...Object.keys(b)])) {
      const d = first(a[k], b[k], path + '/' + k)
      if (d) return d
    }
  }
  return path + ' ' + String(a).slice(0, 85) + ' <> ' + String(b).slice(0, 85)
}
const cases = process.argv.includes('--repeat-blanks')
  ? Array.from({ length: 12 }, () =>
      examples.filter(
        (s) => s.path === 'reasoning/anonymous.ebo' || s.path === 'names/instances.ebo',
      ),
    ).flat()
  : examples
async function compareSession(sample, project) {
  const dir = mkdtempSync('.wasm/replies-')
  const path = root + sample.path
  const replies = {
    quantity: 12,
    confirm: true,
    payroll: 4800,
    labels: [2, 4, 6, 8, 10],
    camera: [1.5, 2],
    human: 4,
  }
  const cli = (args) => {
    const result = spawnSync(bin, ['app', 'session', ...args], { encoding: 'utf8' })
    assert.equal(result.status, 0, sample.path + ': ' + result.stderr)
    return JSON.parse(result.stdout)
  }
  try {
    let native = cli(['start', path, sample.select, 'example', dir + '/0'])
    const program = { ...sample, path, files: project }
    let web = await execute(program)
    for (let i = 0; ; i++) {
      assert.ok(web.checkpoint, sample.path + ': ' + (web.error || web.trap))
      assert.deepEqual(JSON.parse(web.checkpoint), native, sample.path + ' step ' + i)
      const q = native.pending
      if (!q) return
      assert.ok(i < 5 && Object.hasOwn(replies, q.channel), q.channel)
      const value = replies[q.channel]
      writeFileSync(dir + '/reply', JSON.stringify({ id: q.id, value }))
      native = cli([
        'resume',
        path,
        dir + '/' + i,
        dir + '/reply',
        dir + '/' + (i + 1),
        '--permit',
        q.channel,
      ])
      web = await execute({
        ...program,
        checkpoint: web.checkpoint,
        action: 'resume',
        permit: q.channel,
        request: q.id,
        value: JSON.stringify(value),
      })
    }
  } finally {
    rmSync(dir, { recursive: true })
  }
}
const project = {
  ...files,
  ...Object.fromEntries(Object.entries(files).map(([k, v]) => [root + k, v])),
}
for (const s of cases) {
  if (s.mode === 'session') {
    await compareSession(s, project)
    same++
    continue
  }
  if (/^(gpt2|qwen3)(-cached|-int8|-affine)?$/.test(s.host)) {
    await compareDecoder(bin, root, s)
    same++
    continue
  }
  const args =
    s.mode === 'dataset'
      ? ['data', 'export', '--format', 'trig', '--rdf-version', '1.2']
      : ['run', '--json']
  if (s.mode === 'checked') args.push('--checked')
  if (s.select) args.push('--select', s.select)
  if (s.host === 'rank') args.push('--live-ranker', root + 'ui/ranker.json')
  if (s.host === 'score')
    args.push(
      '--model',
      root + 'neural/scorer.json',
      '--allow-backward',
      'https://example.org/review/backward7',
    )
  const r = spawnSync(bin, [...args, root + s.path], { encoding: 'utf8', maxBuffer: 8 << 20 })
  if (r.error) throw r.error
  const w = await execute({ ...s, path: root + s.path, files: project })
  if (s.path === 'review.ebo') {
    const streamed = JSON.parse(r.stdout)
    if (isDeepStrictEqual(streamed.keys, w.json.values.rows.keys)) {
      same++
      continue
    }
  }
  if (
    w.error &&
    r.status !== 0 &&
    r.stderr.includes(w.error.match(/\[[A-Z]\d{3}\]/)?.[0] || 'unmatched code')
  ) {
    rejected++
    continue
  }
  const expected = r.stdout.trim()
    ? s.mode === 'dataset'
      ? r.stdout.trim()
      : JSON.parse(r.stdout)
    : r.stderr
  const actual = w.error || w.trap || (s.mode === 'dataset' ? w.output.trim() : w.json)
  if (isDeepStrictEqual(actual, expected)) same++
  else if (canonical(actual, s.path) === canonical(expected, s.path)) normalized++
  else {
    diff++
    console.log(
      s.path,
      first(JSON.parse(canonical(actual, s.path)), JSON.parse(canonical(expected, s.path))),
    )
  }
}
console.log({ same, normalized, rejected, diff })
if (diff) process.exitCode = 1
