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
        /((?:"\w+(?:::\w+)*"\s*\|\s*)*"\w+(?:::\w+)*")\s*(?:if (?:positional|n) == \d+\s*)?=>\s*\(\s*(\d+|(?:positional|n)(?:\.max\(1\))?),\s*&\[([^\]]*)\],?\s*\),/g,
        (_, labels, arity, options) => {
          for (const [, key] of labels.matchAll(/"(\w+(?:::\w+)*)"/g)) {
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
// The documentation is RDF, written as Ebo facts beside the linker. This reads
// the one layout those files use and refuses anything else.
const library = '../crates/ebo-modules/library/'
export function facts() {
  const blocks = []
  for (const file of readdirSync(library).filter((p) => p.endsWith('.ebo')).sort()) {
    const rest = readFileSync(library + file, 'utf8').replace(
      /^<urn:ebo:([^>]+)>: ebo::(\w+) \{\n([\s\S]*?)\n\}\.$/gm,
      (_, id, kind, body) => {
        const block = { id, kind, file }
        for (const line of body.split(';\n')) {
          const m = line.match(/^ {4}(\w+)::(\w+) (?:("(?:[^"\\]|\\.)*"|\d+)|<urn:ebo:([^>]+)>)$/)
          if (!m) throw Error(file + ' · unrecognized fact · ' + line)
          block[m[2]] = m[3] ? JSON.parse(m[3]) : m[4]
        }
        blocks.push(block)
        return ''
      },
    )
    const stray = rest.split('\n').find((line) => !/^($|#|\w+:: = <)/.test(line))
    if (stray) throw Error(file + ' · unrecognized line · ' + stray)
  }
  return blocks
}
export function builtins() {
  const entries = {},
    signaturesByName = signatures(),
    blocks = facts()
  const topics = new Map(
    blocks
      .filter((b) => b.kind === 'Topic')
      .sort((a, b) => a.position - b.position)
      .map((b) => [b.id, b]),
  )
  const demoOf = (b) => b.example?.replace(/^example:/, '')
  const described = blocks.filter((b) => b.kind === 'Function')
  for (const b of described)
    if (!topics.has(b.subject)) throw Error('Unknown section for ' + b.label)
  const order = [...topics.keys()]
  described.sort((a, b) => order.indexOf(a.subject) - order.indexOf(b.subject))
  for (const b of described) {
    const { signature: detail, comment: info } = b
    const { label: group, guide } = topics.get(b.subject)
    const example = demoOf(b) ?? '-'
    // Two modules may export the same label under distinct linker identities.
    const qualified = b.isPartOf.replace(/^std:/, '') + '::' + b.label
    const name = signaturesByName.has(qualified) ? qualified : b.label
    const sig = signaturesByName.get(name)
    if (!sig || !info || detail?.split('(')[0] !== b.label)
      throw Error('Check reference entry ' + b.label)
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
      module: b.isPartOf.replace(/^std:/, 'std::'),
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
  for (const b of blocks.filter((b) => b.kind === 'Form'))
    entries[b.label] = {
      type: 'keyword',
      group: topics.get(b.subject).label,
      detail: b.signature,
      info: b.comment,
      guide: b.guide,
      demo: demoOf(b) + '.ebo',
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
