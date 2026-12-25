// Work out the first state of each figure that changes Ebo's grammar, so that
// a reader sees it before any program is loaded.
import { readFileSync } from 'node:fs'
import { execute } from './probe.mjs'
import { added, drawTree, figures, job, meanings, operator, plain, ranks, samples, shown, starts } from './grammar.mjs'

const read = (path) => readFileSync(path, 'utf8')
export const files = Object.fromEntries([
  ...['lexer', 'parser'].map((name) => [name + '.ebo', read('../crates/ebo-runtime/src/lang/' + name + '.ebo')]),
  ...['write', 'tree', 'dialect', 'itself'].map((name) => [name + '.ebo', read('blog/reads-itself/' + name + '.ebo')]),
])
export async function run(args) {
  const report = await execute(args)
  if (report.error || report.trap) throw Error(report.error || report.trap)
  return { value: report.json.values[args.select], output: shown(report.output) }
}
export const calculate = async (text) => (await run(plain('...std::prelude.\nresult = ' + text + '.'))).output

export async function grammar(kind) {
  const rows = ranks(files['parser.ebo'])
  if (kind === 'rank') {
    const { value } = await run(job(files, 'tree.ebo', { source: JSON.stringify(samples[0]) }))
    return figures.rank({ rows, ...value, answer: await calculate(value.text) })
  }
  if (kind === 'operator') {
    const { symbol, rank, source } = starts.apply
    const changed = operator(files, symbol, rank)
    const values = { symbol: JSON.stringify(symbol), meaning: meanings.apply.ebo, source: JSON.stringify(source) }
    const { value } = await run(job(changed.files, 'dialect.ebo', values))
    return figures.operator({ lines: added(changed.lines), text: value.text, answer: (await run(plain(value.text))).output })
  }
  if (kind !== 'self') throw Error('Unknown grammar figure ' + kind)
  const { value } = await run(job(files, 'itself.ebo', { source: JSON.stringify(files['parser.ebo']) }, 'reading'))
  if (value.count) throw Error('parser.ebo does not read itself')
  return figures.self({ rows, tokens: value.tokens })
}
