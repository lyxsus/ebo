import { snippet, demos } from './catalog.mjs'
import { highlight } from './language.mjs'

export function codeBlock(page, lang = '', text, lessons, legacy) {
  const [syntax, mode = 'program', host = 'none', select = ''] = lang.split(/\s+/)
  const isProgram =
    syntax === 'ebo' ||
    (legacy &&
      syntax === 'text' &&
      !['discovery', 'composition'].includes(page) &&
      /\.\s*$/m.test(text) &&
      !text.startsWith('why(?'))
  const program = !isProgram
    ? null
    : legacy || ['adapters', 'training'].includes(page)
      ? snippet(page, text)
      : { path: 'lesson.ebo', mode, host, select, source: text }
  if (program && page === 'order' && !text.startsWith('::')) {
    const keys = demos['training/keys.ebo'].source
    program.source =
      keys.slice(0, keys.indexOf(text.startsWith('features') ? 'features =' : 'W: Float32')) + text
    program.setup = true
  }
  const label = program
    ? { dataset: 'Ebo · data', scalar: 'Ebo · verified', checked: 'Ebo · checked' }[program.mode] ||
      'Ebo'
    : { sh: 'Terminal', rust: 'Rust', json: 'JSON', ttl: 'Turtle', output: 'Result' }[syntax] ||
      'Notation'
  let data = '',
    actions = ''
  if (program) {
    const key = page + '/' + (1 + Object.keys(lessons).length)
    lessons[key] = program
    data =
      ' id="lesson-' +
      Object.keys(lessons).length +
      '" data-lesson="' +
      key +
      '" data-program="' +
      encodeURIComponent(JSON.stringify(program)) +
      '"'
    actions = '<button data-edit>Edit</button><button data-run>▶ Run</button>'
  }
  const refs = new Set(
    [...text.matchAll(/examples\/([\w./-]+\.ebo)\b/g)].map((m) => m[1]).filter((k) => demos[k]),
  )
  if (syntax === 'sh' && text.includes('neural/pool.json')) refs.add('pool')
  const jumps = [...refs]
    .map((path) => '<a href="playground.html#' + path + '">▶ ' + path + '</a>')
    .join(' ')
  const info = program?.setup ? ' · Edit shows setup' : ''
  const open = program
    ? '<a class="open-example" href="playground.html#lesson/' +
      page +
      '/' +
      Object.keys(lessons).length +
      '" title="Open the complete program in the playground">Playground ↗</a>'
    : ''
  return `<section class="snippet"${data}><div class="codebar"><span>${label}${info}</span>${open}<button data-copy>Copy</button>${actions}</div><pre><code>${highlight(text, syntax)}</code></pre>${jumps ? '<div class="jumps">' + jumps + '</div>' : ''}</section>`
}
