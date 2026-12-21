import { snippet, demos } from './catalog.mjs'
import { highlight } from './language.mjs'
export function codeBlock(page, lang, text) {
  const isProgram =
    lang === 'ebo' ||
    (lang === 'text' &&
      !['discovery', 'composition'].includes(page) &&
      /\.\s*$/m.test(text) &&
      !text.startsWith('why(?'))
  const program = isProgram ? snippet(page, text) : null
  const label = isProgram
    ? 'Ebo'
    : { sh: 'Terminal', rust: 'Rust', json: 'JSON' }[lang] || 'Notation'
  const data = program ? ' data-program="' + encodeURIComponent(JSON.stringify(program)) + '"' : ''
  const setup = program?.setup ? ' · includes setup' : ''
  const actions = program ? '<button data-edit>Edit</button><button data-run>▶ Run</button>' : ''
  const refs = new Set(
    [...text.matchAll(/examples\/([\w./-]+\.ebo)\b/g)].map((m) => m[1]).filter((k) => demos[k]),
  )
  if (lang === 'sh' && text.includes('neural/pool.json')) refs.add('pool')
  const jumps = [...refs]
    .map((path) => '<a href="playground.html#' + path + '">▶ ' + path + '</a>')
    .join(' ')
  return (
    '<section class="snippet"' +
    data +
    '><div class="codebar"><span>' +
    label +
    setup +
    '</span><button data-copy>Copy</button>' +
    actions +
    '</div><pre><code>' +
    highlight(text, lang) +
    '</code></pre>' +
    (jumps ? '<div class="jumps">' + jumps + '</div>' : '') +
    '</section>'
  )
}
