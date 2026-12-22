import { readFileSync, readdirSync } from 'node:fs'

// Recover the accepted arguments from Rust, including guarded overloads
// and multi-line option lists. Refuse a partially understood table.
function signatures() {
  const map = new Map()
  const root = '../crates/ebo-runtime/src/program/'
  for (const path of readdirSync(root, { recursive: true })
    .filter((p) => p.endsWith('.rs'))
    .sort()) {
    const file = path.slice(0, -3)
    const rust = readFileSync(root + path, 'utf8')
    if (!/^(?:pub(?:\([^)]*\))? )?fn (?:builtin_)?signature\(/m.test(rust)) continue
    const table = rust.match(
      /fn (?:builtin_)?signature\([\s\S]*?Some\(match name \{([\s\S]*?)_ =>/,
    )?.[1]
    if (!table) throw Error('Missing signature table ' + file)
    const remainder = table
      .replace(/((?:"\w+"\s*\|\s*)*"\w+") => \(if n == 2 \{ 2 \} else \{ 1 \}, &\[\]\),/g,
        '$1 => (1, &[]), $1 => (2, &[]),')
      .replace(/=>\s*\{\s*(\([^{}]+?\))\s*\},?/g, '=> $1,')
      .replace(
        /((?:"\w+"\s*\|\s*)*"\w+")\s*(?:if (?:positional|n) == \d+\s*)?=>\s*\(\s*(\d+|(?:positional|n)(?:\.max\(1\))?),\s*&\[([^\]]*)\],?\s*\),/g,
        (_, labels, arity, options) => {
          for (const [, key] of labels.matchAll(/"(\w+)"/g)) {
            if (!map.has(key)) map.set(key, { arities: [], options: [], file })
            const sig = map.get(key)
            sig.arities.push(/^\d+$/.test(arity) ? Number(arity) : '…')
            sig.options.push(...[...options.matchAll(/"(\w+)"/g)].map((m) => m[1]))
          }
          return ''
        },
      )
    if (remainder.trim()) throw Error('Unrecognized signature in ' + file + ': ' + remainder)
  }
  return map
}
const forms = {
  graph: [
    'graph { facts }',
    'Group ground facts into an RDF graph. A graph literal has no unknown slots.',
    'data',
    'reasoning/contracts.ebo',
  ],
  src: [
    'src::module',
    'Resolve a sibling relative to this source. Select a public name or bind the namespace.',
    'modules',
    'shop/checkout.ebo',
  ],
  pub: [
    'pub name = value.',
    'Expose a binding to callers. A spread after pub re-exports the names it opens.',
    'modules',
    'shop/prelude.ebo',
  ],
  pattern: [
    'pattern(?columns) { conditions }',
    'Describe a relation. The header lists the visible columns. Other variables remain local witnesses.',
    'patterns',
    'review.ebo',
  ],
}
export function builtins() {
  const entries = {},
    signaturesByName = signatures()
  let group, guide
  for (const line of readFileSync('api.txt', 'utf8').trim().split(/\r?\n/)) {
    if (!line) continue
    if (line.startsWith('# ')) {
      ;[group, guide] = line.slice(2).split(' | ')
      continue
    }
    const [detail, info, example] = line.split(' | ')
    const name = detail.split('(')[0]
    const sig = signaturesByName.get(name)
    if (!sig || !example || !info) throw Error('Check reference entry ' + line)
    const arities = detail
      .split(' → ')[0]
      .split(' / ')
      .map((form) => {
        const args = form.match(/\((.*?)\)/)[1]
        return sig.arities.includes('…')
          ? '…'
          : args.split(', ').filter((a) => a.length && !a.startsWith('…')).length
      })
    if (arities.sort().join() !== sig.arities.sort().join())
      throw Error('Check arities ' + name + '. Expected ' + sig.arities.join(' or ') + '.')
    const demo =
      example === '-'
        ? null
        : example.includes('/') || example === 'review'
          ? example + '.ebo'
          : 'ref/' + example
    entries[name] = {
      detail,
      info,
      type: 'function',
      group,
      guide,
      demo,
      options: sig.options,
      file: sig.file,
    }
    signaturesByName.delete(name)
  }
  if (signaturesByName.size)
    throw Error('Undocumented calls: ' + [...signaturesByName.keys()].join(', '))
  for (const [key, [detail, info, guide, demo]] of Object.entries(forms))
    entries[key] = {
      type: 'keyword',
      group: 'Language forms',
      detail,
      info,
      guide,
      demo,
      options: [],
    }
  for (const key of [
    'Int',
    'Rational',
    'Bool',
    'String',
    'IRI',
    'Type',
    'Snapshot',
    'Pattern',
    'Graph',
    'List',
    'Bytes',
    'Tensor',
    'Float32',
    'Float64',
  ]) {
    entries[key] ??= { type: 'type', detail: key, info: 'Ebo type · ' + key }
  }
  return entries
}
