import { realpathSync } from 'node:fs'
import { spawnSync } from 'node:child_process'
import { isDeepStrictEqual } from 'node:util'
import { execute } from './probe.mjs'
import { examples, files } from './catalog.mjs'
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
for (const s of cases) {
  if (s.mode === 'syntax') {
    const native = spawnSync(bin, ['check', root + s.path], { encoding: 'utf8' })
    if (native.error) throw native.error
    const wasm = await execute(s)
    if (native.status === 0 && wasm.summary === 'Syntax accepted') same++
    else {
      diff++
      console.error(s.path, native.stderr, wasm.error)
    }
    continue
  }
  const args =
    s.mode === 'dataset'
      ? ['export', '--format', 'trig', '--rdf-version', '1.2']
      : ['run', '--json']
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
  const project = {
    ...files,
    ...Object.fromEntries(Object.entries(files).map(([k, v]) => [root + k, v])),
  }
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
