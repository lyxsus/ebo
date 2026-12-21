// Derive the list from the same signature tables as the interpreter. Fail
// the site build if a new table shape stops producing completions.
import { readFileSync } from 'node:fs'

const notes = {
  load: 'Read a graph from the project. Relative paths start in the directory of the calling module.',
  snapshot: 'Choose a fixed view of a graph. Use infer: subclass to follow subclass edges.',
  match:
    'Match a pattern against a snapshot. Each distinct projected row retains its supporting witnesses.',
  why: 'Explain the selected answer using the facts and derivations that support it.',
  whyNot: 'Inspect missing evidence, exclusions or an unmet threshold for a requested answer.',
  project: 'Keep the named variables. Different witnesses can project to the same row.',
  atLeast: 'Require a minimum number of distinct matches within each group.',
  checkTypes: 'Check type promises in an explicit graph view.',
  validate: 'Check a data graph against shapes and return a validation report.',
  conforms: 'Test whether the selected data meets the supplied shapes.',
  solve: 'Find satisfying bindings. An incomplete bounded search can return a residual problem.',
  reduce: 'Supply bindings to an open expression and simplify what is known.',
  prove: 'Check a supported mathematical claim and its side conditions.',
  rule: 'Construct a clause from premises and a head. A rule alone does not assert any facts.',
  theory: 'Collect the rules that a derivation may use.',
  derive: 'Apply the selected theory to a snapshot and retain proof evidence.',
  evidenceFor: 'Retrieve the derivation of one ground triple.',
  watch: 'Track a pattern over an incremental snapshot.',
  advance: 'Update a watch to a new revision and retain its changes.',
  remove: 'Return a revision with the specified assertions removed.',
  add: 'Return a revision with the specified assertions added.',
  graph: 'Construct an RDF graph of ground facts.',
  import: 'Bind the exports of another module. Browser imports resolve against the project files.',
  pattern: 'Define a relation. Variables listed in the header are public outputs.',
  keyed: 'Associate values with explicit axis keys.',
  align: 'Reorder values to the requested key order.',
  dot: 'Compute a dot product. Align keyed vectors before combining them.',
  verifyCode: 'Replay the artifact proof against its source before executing it.',
  executeCode: 'Evaluate a verified scalar program.',
}
export function builtins() {
  const entries = {}
  for (const name of [
    'calls',
    'logic',
    'discovery',
    'discovery/index',
    'cards',
    'computation',
    'tensor',
    'neural',
  ]) {
    const code = readFileSync('../crates/ebo-runtime/src/program/' + name + '.rs', 'utf8')
    const table = code.match(
      /fn (?:builtin_)?signature\([\s\S]*?Some\(match name \{([\s\S]*?)_ =>/i,
    )?.[1]
    if (!table) throw Error('Missing Ebo signature table ' + name)
    for (const m of table.matchAll(
      /((?:"\w+"\s*\|\s*)*"\w+")[^=]*(?:==\s*\d+\s*)?=>\s*\(\s*(\d+|positional(?:\.max\(1\))?),\s*&\[([^\]]*)\]/g,
    )) {
      const args = m[2].startsWith('positional')
        ? '…'
        : Array.from({ length: +m[2] }, (_, i) => 'arg' + (i + 1)).join(', ')
      const opts = [...m[3].matchAll(/"(\w+)"/g)].map((v) => v[1] + ': …')
      for (const [, label] of m[1].matchAll(/"(\w+)"/g)) {
        const detail = label + '(' + [args, ...opts].join(', ') + ')'
        const e = (entries[label] ??= { detail: '', info: notes[label] || '', type: 'function' })
        e.detail += (e.detail ? ' or ' : '') + detail
      }
    }
  }
  for (const key of ['graph', 'import', 'pattern'])
    entries[key] = { type: 'keyword', detail: key, info: notes[key] }
  for (const key of [
    'Bool',
    'Int',
    'Rational',
    'String',
    'IRI',
    'Type',
    'Snapshot',
    'Pattern',
    'Graph',
    'Float32',
    'Float64',
  ]) {
    entries[key] ??= { type: 'type', detail: key, info: 'Ebo type' }
  }
  for (const key of ['Int', 'Bool', 'String', 'IRI', 'Rational', 'Snapshot', 'Graph', 'Type'])
    entries[key].info = 'Ebo type · ' + key
  for (const k of Object.keys(notes)) if (!entries[k]) throw Error('Missing builtin ' + k)
  return entries
}
