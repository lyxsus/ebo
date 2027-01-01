import { snippet, demos } from './catalog.mjs'
import { highlight } from './language.mjs'

const withSetup = new Set([
  'adapters', 'training', 'higher', 'affine',
  'console', 'remote', 'live-steering', 'semantic', 'scoped-execution',
])

export function codeBlock(page, lang = '', text, lessons, legacy) {
  const [syntax, mode = 'program', host = 'none', select = ''] = lang.split(/\s+/)
  const download = syntax === 'ebo-file' ? demos[text.trim()] : null
  if (syntax === 'ebo-file') {
    if (!download || !/^(programs|shop)\//.test(download.path)) throw Error('Unknown program ' + text)
    text = download.source
  }
  // Native outline samples name external archives supplied by the reader.
  // The web host has no user filesystem and never fetches missing weights.
  const native = syntax === 'ebo' && /src::"[^"]+\.safetensors"/.test(text)
  const isProgram =
    syntax === 'ebo' ||
    (legacy &&
      syntax === 'text' &&
      !['discovery', 'composition'].includes(page) &&
      /\.\s*$/m.test(text) &&
      !text.startsWith('why(?'))
  const program = download
    ? {
        path: download.path,
        mode: download.mode,
        select: download.select,
        host: 'none',
        source: text,
      }
    : !isProgram || native
      ? null
      : legacy || withSetup.has(page)
        ? snippet(page, text)
        : { path: 'lesson.ebo', mode, host, select, source: text }
  if (program && page === 'order' && !text.startsWith('::')) {
    const keys = demos['training/keys.ebo'].source
    program.source =
      keys.slice(0, keys.indexOf(text.startsWith('features') ? 'features =' : 'W: Float32')) + text
    program.setup = true
  }
  const label = native
    ? 'Ebo · local checkpoint'
    : program
      ? { dataset: 'Ebo · data', scalar: 'Ebo · verified', checked: 'Ebo · checked' }[
          program.mode
        ] || 'Ebo'
      : { sh: 'Terminal', rust: 'Rust', json: 'JSON', ttl: 'Turtle', output: 'Result', metal: 'Metal', stablehlo: 'StableHLO', proof: 'Proof' }[
          syntax
        ] ||
        'Notation'
  let position,
    data = '',
    actions = ''
  if (program) {
    const n = 1 + Object.keys(lessons).length
    // The language tour gained an explicit prelude before the legacy query tour.
    // Preserve the existing public overview/2 through overview/8 routes.
    position = page === 'overview' && n > 1 && n <= 9 ? (n === 2 ? 9 : n - 1) : n
    // Keep bookmarks to the two original technical notes stable.
    if (page === 'modules' && n > 3) position = n <= 6 ? n + 2 : n - 3
    const key = page + '/' + position
    lessons[key] = program
    data =
      ' id="lesson-' +
      position +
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
  const fileLink = download
    ? '<a class="source-file" href="' +
      download.path +
      '" download>↓ ' +
      download.path.split('/').at(-1) +
      '</a>'
    : ''
  const info = program?.setup ? ' · Edit shows setup' : ''
  const open = program
    ? '<a class="open-example" href="playground.html#lesson/' +
      page +
      '/' +
      position +
      '" title="Open the complete program in the playground">Playground ↗</a>'
    : ''
  return `<section class="snippet"${data}><div class="codebar"><span>${label}${info}</span>${fileLink}${open}<button data-copy>Copy</button>${actions}</div><pre><code>${highlight(text, syntax)}</code></pre>${jumps ? '<div class="jumps">' + jumps + '</div>' : ''}</section>`
}
