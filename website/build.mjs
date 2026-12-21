import { visualTours } from './tours.mjs'
import { library } from './library.mjs'
import { visual } from './visuals.mjs'
import { evaluateScenes } from './visual-build.mjs'
const sceneData = await evaluateScenes()
import {
  mkdirSync,
  readFileSync,
  writeFileSync,
  copyFileSync,
  readdirSync,
  existsSync,
} from 'node:fs'
import { resolve, relative, dirname, basename } from 'node:path'
import { builtins } from './builtins.mjs'
import { marked } from 'marked'
import { codeBlock } from './docs-code.mjs'
import { files as project, demos } from './catalog.mjs'

const read = (p) => readFileSync(p, 'utf8')
const out = (p, s) => writeFileSync('dist/' + p, s)
const esc = (s) =>
  s
    .replaceAll('&', '&amp;')
    .replaceAll('<', '&lt;')
    .replaceAll('>', '&gt;')
    .replaceAll('"', '&quot;')
const cli = 'ebo'
const groups = {
  'Start here': ['intro', 'functions', 'visuals', 'labs', 'overview', 'examples'],
  Language: [
    'data',
    'modules',
    'reasoning',
    'solving',
    'logic',
    'proofs',
    'self-hosting',
    'rule-discovery',
  ],
  Applications: [
    'exchange',
    'interactive',
    'live',
    'neural',
    'planning',
    'execution',
    'distributed',
    'accelerator',
  ],
  Research: ['foundations', 'discovery', 'checked-discovery', 'representation', 'composition'],
  Project: ['architecture', 'roadmap'],
}
const pages = Object.values(groups).flat()
const files = { overview: 'README.md', examples: 'examples/README.md', roadmap: 'ROADMAP.md' }
for (const file of readdirSync('../docs').filter((f) => f.endsWith('.md'))) {
  const slug = basename(file, '.md')
  if (!pages.includes(slug)) (groups.Project.push(slug), pages.push(slug))
  files[slug] = 'docs/' + file
}
const links = Object.fromEntries(Object.entries(files).map(([k, v]) => [v, k + '.html']))
links['labs.md'] = 'labs.html'
const intro = `# Your first query

In Ebo, a graph records what you know. A pattern describes what you want to find. Each match can explain which facts made it true.


[Try the editable experiments](labs.md) for eight short programs.

## Run the reviewer example

From the repository root with stable Rust installed, run

~~~sh
cargo build --locked
target/debug/${cli} run examples/review.${cli}
~~~

The program reads a local Turtle graph. Its question is which researchers opted in and wrote a paper on a requested topic.

~~~text
${read('../examples/review.' + cli).trim()}
~~~

## Follow a shared variable

Look at \`?t\`. It appears in the request and in the paper. Both must bind to the **same topic**. Giving them different names would admit unrelated papers.

The snapshot enables subclass inference. An assertion that Bo is a Fellow can therefore establish that Bo is a Researcher when the class hierarchy supplies the link.

## Inspect the evidence

The final \`why\` expression asks about Bo and paper b1. Two topics support this pair. The result has seven distinct pairs and nine witnesses. Losing one matching topic can change the explanation while leaving the pair in place.

Try [patterns and modules](docs/modules.md), [type checking](docs/reasoning.md) or [proof replay](docs/proofs.md) next.
`
const texts = Object.fromEntries(
  pages.map((k) => [
    k,
    k === 'intro'
      ? intro
      : k === 'functions'
        ? read('guides/functions.md')
        : k === 'visuals'
          ? read('guides/visuals.md')
          : k === 'labs'
            ? read('labs.md')
            : read('../' + files[k]),
  ]),
)
texts.examples =
  read('guides/examples.md') +
  '\n\n## Project example notes\n\n' +
  texts.examples.replace(/^# .+\n/, '')
for (const k of pages)
  texts[k] = texts[k].replace(/\[([^\]]+)\]\(https:\/\/app\.notion\.com\/[^)]+\)/g, '$1')
const titles = Object.fromEntries(
  pages.map((k) => [
    k,
    texts[k]
      .split('\n')[0]
      .replace(/^# (M\d+ · )?/, '')
      .replace(/ in M\d+$/, ''),
  ]),
)
Object.assign(titles, {
  overview: 'Reference overview',
  examples: 'Examples',
  roadmap: 'Roadmap',
  intro: 'Your first query',
})
const slug = (s) =>
  s
    .toLowerCase()
    .replace(/[^\p{L}\p{N} _-]/gu, '')
    .replaceAll(' ', '-')
mkdirSync('dist', { recursive: true })
for (const f of ['style.css', 'visuals.css', 'mark.svg']) copyFileSync(f, 'dist/' + f)
out('.nojekyll', '')
out('visual-data.js', 'window.sceneData=' + JSON.stringify(sceneData) + ';')
out(
  'search.js',
  'window.pages=' + JSON.stringify(pages.map((k) => [k, titles[k], texts[k].toLowerCase()])) + ';',
)
const a = (k) => `<a href="${k}.html">${esc(titles[k])}</a>`
function shell(title, body) {
  return `<!doctype html><html lang="en"><meta charset="UTF-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>${esc(title)} · Ebo</title><link rel="icon" href="mark.svg"><link rel="stylesheet" href="style.css"><script defer src="search.js"></script><link rel="stylesheet" href="visuals.css"><script defer src="visual-data.js"></script><script defer src="app.js"></script>
 <script defer src="samples.js"></script><script defer src="play.js"></script><header><nav><a class="brand" href="index.html"><img width="33" height="33" src="mark.svg" alt="">Ebo</a><a href="intro.html">Docs</a><a class="github" href="functions.html">Functions</a><a href="playground.html">Playground</a><a class="github" href="https://github.com/lyxsus/ebo">GitHub ↗</a><button id="find">Search <kbd>/</kbd></button><button id="theme" aria-label="Toggle theme">◐</button></nav></header>
 <dialog><form method="dialog"><input type="search" placeholder="Find a guide…" aria-label="Search documentation"><button>Close</button></form><div id="hits"></div></dialog>
 ${body}</html>`
}
for (const [i, k] of pages.entries()) {
  const path = files[k] || 'intro.md'
  const ids = new Set()
  const html = marked
    .parse(texts[k], {
      renderer: Object.assign(new marked.Renderer(), {
        code({ lang, text }) {
          return codeBlock(k, lang, text)
        },
      }),
    })
    .replace('<!--library:examples-->', () => library('examples', []))
    .replace('<!--library:functions-->', () => library('functions', []))
    .replace(/<!--visual:([a-z]+)-->/g, (_, name) => visual(name, sceneData))
    .replace(/href="([^"]+)"/g, (m, url) => {
      if (/^([a-z]+:|#|\/)/i.test(url)) return m
      const [p, hash] = url.split('#')
      const dest = relative('.', resolve(dirname(path), p))
      if (/^[\w-]+\.html(#|$)/.test(url)) return m
      if (dest.startsWith('examples/') && demos[dest.slice(9)])
        return 'href="playground.html#' + dest.slice(9) + '"'
      if (dest === 'examples/neural/pool.json') return 'href="playground.html#pool"'
      if (dest === 'examples/neural/scorer.json')
        return 'href="playground.html#neural/messages.ebo"'
      if (dest === 'examples/ui/ranker.json') return 'href="playground.html#ui/live.ebo"'
      if (dest === 'examples/review.ttl') return 'href="playground.html#review"'
      const link = links[dest] || 'https://github.com/lyxsus/ebo/blob/main/' + dest
      return 'href="' + esc(link + (hash ? '#' + hash : '')) + '"'
    })
    .replace(/<h([1234])>(.*?)<\/h\1>/g, (_, level, text) => {
      let id = slug(text.replace(/<[^>]*>/g, ''))
      while (ids.has(id)) id += '-1'
      ids.add(id)
      return `<h${level} id="${id}">${text}</h${level}>`
    })
  const side = Object.entries(groups)
    .map(
      ([label, ks]) =>
        '<h3>' +
        label +
        '</h3>' +
        ks
          .map((key) => (key === k ? a(key).replace('<a ', '<a aria-current="page" ') : a(key)))
          .join(''),
    )
    .join('')
  out(
    k + '.html',
    shell(
      titles[k],
      `<main class="docs"><aside><button id="menu" aria-expanded="false">Browse guides ↓</button><div>${side}</div></aside><article>${html}<footer>${i ? a(pages[i - 1]) : ''} ${i < pages.length - 1 ? a(pages[i + 1]) + ' →' : ''}</footer></article></main>`,
    ),
  )
}
out(
  'index.html',
  shell(
    'Knowledge you can execute',
    read('home.html').replace('<!--deck-->', visual('record', sceneData, true)),
  ),
)
import { buildSync } from 'esbuild'
buildSync({
  entryPoints: ['app.js', 'worker.js', 'lsp-worker.js'],
  bundle: true,
  minify: true,
  outdir: 'dist',
})
buildSync({ entryPoints: ['play.js'], bundle: true, minify: true, outfile: 'dist/play.js' })
out(
  'samples.js',
  'window.catalog=' +
    JSON.stringify({
      files: project,
      demos,
      diagrams: visualTours(sceneData),
      builtins: builtins(),
    }) +
    ';',
)
out('playground.html', shell('Playground', read('playground.html')))
for (const family of ['dm-sans', 'newsreader', 'jetbrains-mono']) {
  const dir = 'node_modules/@fontsource-variable/' + family
  copyFileSync(dir + '/LICENSE', 'dist/' + family + '-LICENSE.txt')
  for (const style of family === 'newsreader' ? ['normal', 'italic'] : ['normal'])
    copyFileSync(
      dir + '/files/' + family + '-latin-wght-' + style + '.woff2',
      'dist/' + family + '-' + style + '.woff2',
    )
}
copyFileSync('node_modules/@bjorn3/browser_wasi_shim/LICENSE-MIT', 'dist/wasi-LICENSE.txt')
// Keep the licenses of the editor and bundled browser dependencies with the site.
const licenses = []
for (const name of [
  'codemirror',
  'crelt',
  'style-mod',
  'w3c-keyname',
  ...['@lezer', '@codemirror'].flatMap((scope) =>
    readdirSync('node_modules/' + scope).map((k) => scope + '/' + k),
  ),
]) {
  const path = 'node_modules/' + name + '/LICENSE'
  if (existsSync(path)) licenses.push(name + '\n' + read(path))
}
out('editor-LICENSE.txt', licenses.join('\n\n'))
