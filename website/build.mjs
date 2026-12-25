import { publicNote } from './public-note.mjs'
import { cpSync, rmSync } from 'node:fs'
import { visualTours } from './tours.mjs'
import {
  mkdirSync,
  readFileSync,
  writeFileSync,
  copyFileSync,
  readdirSync,
  existsSync,
} from 'node:fs'
import { resolve, relative, dirname, basename } from 'node:path'
import { buildSync } from 'esbuild'
import { marked } from 'marked'
import { pages, notes, shelves } from './book.mjs'
import { builtins } from './builtins.mjs'
import { standardLibrary } from './standard.mjs'
import { execute } from './probe.mjs'
import { codeBlock } from './docs-code.mjs'
import { files as project, demos } from './catalog.mjs'
import { visual } from './visuals.mjs'
import { evaluateOrders, evaluateScenes } from './visual-build.mjs'
import { pictures } from './diagrams.mjs'
import { scenes } from './visual-programs.mjs'
import { esc, library } from './library.mjs'
import { posts, figures, isFigure, listing } from './blog.mjs'
import { grammar } from './grammar-build.mjs'
const read = (p) => readFileSync(p, 'utf8')
const out = (p, s) => writeFileSync('dist/' + p, s)
const github = 'https://github.com/lyxsus/ebo'
// The site's GoatCounter code, as in <code>.goatcounter.com. Empty leaves analytics out.
const goatcounter = 'lyxsus'
const analytics = goatcounter
  ? `<script data-goatcounter="https://${goatcounter}.goatcounter.com/count" async src="https://gc.zgo.at/count.js"></script>`
  : ''
const plain = (s) =>
  s
    .replace(/<[^>]*>/g, '')
    .replaceAll('&amp;', '&')
    .replaceAll('&gt;', '>')
    .replaceAll('&lt;', '<')
    .replaceAll('&quot;', '"')
    .replaceAll(/\s+/g, ' ')
    .trim()
const slug = (s) =>
  s
    .toLowerCase()
    .replace(/[^\p{L}\p{N} _-]/gu, '')
    .replaceAll(' ', '-')
const standard = standardLibrary(await execute({ mode: 'standard', files: {}, source: '' }))
const sceneData = await evaluateScenes()
mkdirSync('dist', { recursive: true })
for (const f of ['style.css', 'visuals.css', 'mark.svg', 'favicon.ico']) copyFileSync(f, 'dist/' + f)
out('.nojekyll', '')
// DRAFTS=1 also builds posts marked as drafts.
const blog = posts(process.env.DRAFTS === '1')
if (blog.length) cpSync('blog', 'dist/blog', { recursive: true, filter: (f) => !f.endsWith('.md') })
mkdirSync('dist/programs', { recursive: true })
mkdirSync('dist/shop', { recursive: true })
for (const [key, source] of Object.entries(project))
  if (/^(programs|shop)\//.test(key)) out(key, source)
const index = [],
  lessons = {}
const cards = new Map()
for (const line of read('lesson-cards.txt').split(/\r?\n/).filter(Boolean)) {
  const [id, lead, explanation, result, edit, ...rest] = line.split(' | ')
  if (
    cards.has(id) ||
    rest.length ||
    ![lead, explanation, result, edit].every((s) => s?.length > 15)
  )
    throw Error('Invalid lesson card ' + id)
  cards.set(id, { lead, read: explanation, result, edit })
}
// New technical reports are readable as soon as they land. A curated
// chapter can introduce them later without changing the public URL.
// Keep repository-only pages out of both incremental builds and auto-discovery.
// The pages for models stay in the repository: a model reads them as files.
const retired = new Set(['roadmap', 'migration', 'model-primer', 'model-reference'])
for (const key of retired) rmSync('dist/' + key + '.html', { force: true })
const standalone = new Set()
const readNote = (key) =>
  publicNote(read('../' + notes[key])).replace(
    /\[([^\]]+)\]\(https:\/\/app\.notion\.com\/[^)]+\)/g,
    '$1',
  )
for (const name of readdirSync('../docs').filter((f) => f.endsWith('.md'))) {
  const key = basename(name, '.md')
  // The language tour is the technical note under the overview.
  if (retired.has(key) || key === 'language') continue
  notes[key] = 'docs/' + name
  if (!pages().some((p) => p.key === key)) {
    shelves.Project[key] = readNote(key).split('\n')[0].replace(/^# /, '')
  }
  if (!existsSync('guides/' + name)) standalone.add(key)
}
const book = pages()
const get = (key) => book.find((p) => p.key === key)
const rel = Object.fromEntries(Object.entries(notes).map(([k, v]) => [v, k + '.html']))
rel['labs.md'] = 'labs.html'
rel['README.md'] = 'overview.html'
function resolveLinks(html, path) {
  return html.replace(/href="([^"]+)"/g, (m, url) => {
    if (/^(programs|shop)\/[a-z-]+\.ebo$/.test(url) && project[url]) return m
    if (/^([a-z]+:|#|\/)/i.test(url) || /^[\w-]+\.html(#|$)/.test(url)) return m
    const [p, hash] = url.split('#')
    const dest = relative('.', resolve(dirname(path), p))
    if (dest.startsWith('examples/') && demos[dest.slice(9)])
      return 'href="playground.html#' + dest.slice(9) + '"'
    const fixtures = {
      'examples/neural/pool.json': 'pool',
      'examples/neural/scorer.json': 'neural/messages.ebo',
      'examples/ui/ranker.json': 'ui/live.ebo',
      'examples/review.ttl': 'review',
    }
    if (Object.hasOwn(fixtures, dest)) return 'href="playground.html#' + fixtures[dest] + '"'
    const link = rel[dest] || github + '/blob/main/' + dest
    return 'href="' + esc(link + (hash ? '#' + (link.endsWith('.html') ? hash.replace(/^m[0-9]+--/, '') : hash) : '')) + '"'
  })
}
function shell(key, title, body, description) {
  const hasViz = body.includes('data-scene=')
  const hasGrammar = body.includes('data-grammar=')
  const hasEditors = body.includes('data-program=') || key === 'playground'
  const nav = (url, label, show) =>
    `<a class="nav-${url}" href="${url}.html"${show ? ' aria-current="page"' : ''}>${label}</a>`
  const canonical = 'https://lyxsus.github.io/ebo/' + (key === 'index' ? '' : key + '.html')
  return `<!doctype html>
<html lang="en">
<head>
<meta charset="UTF-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>${esc(title)} · Ebo</title>
<meta name="description" content="${esc(description)}"><link rel="canonical" href="${canonical}">
<meta property="og:title" content="${esc(title)} · Ebo"><meta property="og:description" content="${esc(description)}">
<link rel="icon" href="favicon.ico" sizes="16x16 32x32 48x48"><link rel="icon" href="mark.svg" type="image/svg+xml" sizes="any"><link rel="preload" as="font" type="font/woff2" href="dm-sans-normal.woff2" crossorigin>
<script>let t;try{t=localStorage.getItem('theme')}catch{}document.documentElement.dataset.theme=t||(matchMedia('(prefers-color-scheme: dark)').matches?'dark':'light')</script>
<link rel="stylesheet" href="style.css"><link rel="stylesheet" href="visuals.css">
${hasViz ? '<script defer src="visual-data.js"></script>' : ''}
<script defer src="app.js"></script>
${hasGrammar ? '<script defer src="grammar.js"></script>' : ''}
${analytics}
${hasEditors ? '<script defer src="samples.js"></script>' + (key === 'playground' ? '<script defer src="lessons.js"></script>' : '') + '<script defer src="play.js"></script>' : ''}
</head>
<body>
<a class="skip" href="#main">Skip to content</a>
<header><nav aria-label="Main">
<a class="brand" href="index.html"><img width="32" height="32" src="mark.svg" alt="">Ebo</a>
${nav('overview', 'Docs', !/^(index|playground|examples|visuals|functions|programs|blog(-.*)?)$/.test(key))}
${nav('examples', 'Examples', ['examples', 'visuals', 'programs'].includes(key))}
${nav('functions', 'Functions', key === 'functions')}
${nav('playground', 'Playground', key === 'playground')}
${blog.length ? nav('blog', 'Blog', /^blog(-|$)/.test(key)) : ''}
<button id="find" aria-label="Search documentation" aria-haspopup="dialog"><svg viewBox="0 0 24 24" aria-hidden="true"><circle cx="10" cy="10" r="6.5"/><path d="m15 15 6 6"/></svg><span>Search</span><kbd>/</kbd></button>
<a class="github" href="${github}">GitHub ↗</a>
<button id="theme" aria-label="Toggle theme"><svg viewBox="0 0 24 24" aria-hidden="true"><circle cx="12" cy="12" r="8.5"/><path fill="currentColor" d="M12 4a8 8 0 0 0 0 16Z"/></svg></button>
</nav></header>
<dialog id="search" aria-label="Search documentation"><form method="dialog"><input type="search" placeholder="Search guides, examples and functions" aria-label="Search" autocomplete="off"><button>Close</button></form><div id="found" role="status">Loading index…</div><div id="hits"></div></dialog>
${body}
<footer class="colophon"><span>Ebo documentation</span><a href="install.html">Install</a><a href="${github}">GitHub ↗</a></footer>
</body></html>`
}
function sidebar(page) {
  return `<aside class="sidebar"><button id="menu" aria-controls="book" aria-expanded="false">All guides <span>↓</span></button><nav id="book" aria-label="Chapters">${Object.entries(
    shelves,
  )
    .map(
      ([shelf, group]) =>
        `<details ${[page.shelf, 'Learn Ebo', 'Reference'].includes(shelf) ? 'open' : ''}><summary>${shelf}</summary>${Object.entries(
          group,
        )
          .map(
            ([k, label]) =>
              `<a href="${k}.html"${k === page.key ? ' aria-current="page"' : ''}>${esc(label)}</a>`,
          )
          .join('')}</details>`,
    )
    .join('')}</nav></aside>`
}
// The article explains its own programs. The playground only points back to it.
const postCard = ({ title, summary }) => ({
  lead: summary,
  read: 'This program comes from the article “' + title + '”, which explains it.',
  result: 'Run it and compare the result with the article.',
  edit: 'Change a value and run it again.',
})
function render(page) {
  const { key, shelf, step, total, prev, next, post, figure } = page
  const ids = new Set(),
    toc = [],
    sections = [],
    programs = {}
  function parse(source, legacy = false) {
    let html = marked.parse(source, {
      renderer: Object.assign(new marked.Renderer(), {
        code({ lang, text }) {
          if (post && isFigure(lang)) return figure({ lang, text })
          return codeBlock(key, lang, text, programs, legacy)
        },
      }),
    })
    html = resolveLinks(html, legacy || standalone.has(key) ? notes[key] : 'guide.md')
    return html.replace(/<h([1-5])>(.*?)<\/h\1>/g, (_, level, text) => {
      const label = plain(text)
      let id = slug(text.replace(/<[^>]*>/g, '')) || 'section'
      while (ids.has(id)) id += '-1'
      ids.add(id)
      if (level === '2' && !legacy) toc.push([id, label])
      const rank = legacy ? Math.min(6, +level + 1) : +level
      const anchor =
        rank === 1
          ? ''
          : `<a class="permalink" href="#${id}" aria-label="Link to ${esc(label)}">#</a>`
      return `<h${rank} id="${id}">${text}${anchor}</h${rank}>`
    })
  }
  function collect(html) {
    for (const block of html.split(/(?=<h[1-5] id=")/)) {
      const h = block.match(/^<h([1-5]) id="([^"]+)">([\s\S]*?)<\/h\1>/)
      if (!h) continue
      const body = plain(
        block
          .slice(h[0].length)
          .replace(/<div class="codebar">.*?<\/div>/g, '')
          .replace(/<\/(?:p|li|td|tr|pre)>/g, ' '),
      )
      sections.push([h[2], plain(h[3].replace(/<a class="permalink".*/s, '')), body])
    }
  }
  const source = post ? post.file : key === 'labs' ? 'labs.md' : 'guides/' + key + '.md'
  const manuscript = (post ? post.markdown : standalone.has(key) ? readNote(key) : read(source)).replace(
    '<!--state-count-->',
    String(Object.values(sceneData).flat().length),
  )
  const manuscriptPath = standalone.has(key) ? notes[key] : 'website/' + source
  const title = manuscript.split('\n')[0].slice(2)
  // Keep the CLI source intact
  // and let the reader run the calculation with the two recorded replies.
  const lesson =
    key === 'sessions'
      ? manuscript.replace('```ebo', '```text').replace(
          'Build the CLI',
          `Open the [interactive session](playground.html#training/session.ebo) to answer each request, inspect checkpoints and replay. Or run the same calculation here with recorded replies. The camera estimates 3.5 parcels and the person counts four. Change the count to see both uses of the label update together.

\`\`\`ebo
image = Float32[1.5, 2].
prediction = image[0] + image[1].
label = 4.
answer = [prediction, label, label].
\`\`\`

## Run a session locally

Build the CLI`,
        )
      : manuscript
  let html = parse(lesson)
  const description = post?.summary || plain(html.match(/<p>([\s\S]*?)<\/p>/)?.[1] || page.label)
  collect(html)
  html = html
    .replace(/<!--visual:([a-z]+)-->/g, (_, name) => visual(name, sceneData))
    .replace(/<!--library:(examples|functions)-->/g, (_, kind) => library(kind, sections, standard))
    .replace('<!--std-tree-->', () => standard.tree())
    .replace('<!--std-directory-->', () => standard.directory(sections))
  let technical = ''
  if (notes[key] && !standalone.has(key)) {
    const raw = readNote(key)
    // Distinguish the reference path from newer optional decoder backends.
    const reference =
      key === 'transformers'
        ? raw.replace(
            'There is no KV cache or accelerator backend for these dense operators.',
            'For incremental generation or selected Metal operations, see the next two sections.',
          )
        : raw
    const old = parse(reference, true)
    const root = old.match(/^<h2 id="([^"]+)">.*?<\/h2>/)
    const parts = old
      .slice(root?.[0].length || 0)
      .split(/(?=<h3 id=")/)
      .filter((s) => s.trim())
    const label = key === 'examples' ? 'Project example notes' : 'Technical notes'
    toc.push(['notes', label])
    technical = `<section class="notes" id="notes"><h2>${label}</h2><p>From <a href="${github}/blob/main/${notes[key]}">${notes[key]} ↗</a>. Open a section for details and limits.</p>`
    for (const part of parts) {
      const h = part.match(/^<h3 id="([^"]+)">([\s\S]*?)<\/h3>/)
      const anchor = h?.[1] || root?.[1] || 'reference'
      const label = h ? h[2].replace(/<a class="permalink".*/s, '') : 'Scope and examples'
      const content = part.slice(h?.[0].length || 0)
      collect(`<h3 id="${anchor}">${label}</h3>` + content)
      technical += `<details class="note" id="${anchor}"><summary>${label}</summary><div>${content}<a class="section-link" href="#${anchor}">Link to this section</a></div></details>`
    }
    technical += '</section>'
  }
  index.push([key, title, sections, shelf])
  for (const [id, program] of Object.entries(programs)) {
    const card = /^(programs|shop)\//.test(program.path) ? demos[program.path].tour : post ? postCard(post) : cards.get(id)
    if (!card) throw Error('Write the lesson walkthrough in lesson-cards.txt for ' + id)
    const before = (html + technical).split('data-lesson="' + id + '"')[0]
    const heading = [...before.matchAll(/<(h[1-6]|summary)\b[^>]*>(.*?)<\/\1>/g)].at(-1)?.[2]
    const topic = heading ? plain(heading.replace(/<a class="permalink".*/s, '')) : page.label
    const link = key + '.html#lesson-' + id.split('/')[1]
    lessons[id] = {
      ...program,
      tour: { title: topic, ...card, link, linkText: page.label },
    }
    cards.delete(id)
  }
  const outline = toc.map(([id, t]) => `<a href="#${id}">${esc(t)}</a>`).join('')
  const nav = (k, text) =>
    k ? `<a href="${k}.html"><span>${text}</span>${get(k).label}</a>` : '<span></span>'
  const article = `<main id="main" class="docs${post ? ' post' : ''}">${post ? '' : sidebar(page)}
    <article>
      <div class="eyebrow">${post ? post.day + (post.draft ? ' · Draft' : '') : shelf}${shelf === 'Learn Ebo' ? ' · ' + step + ' / ' + total : ''}</div>
      ${html.replace(/<\/p>/, (m) => m + (outline ? '<details class="jump"><summary>On this page</summary>' + outline + '</details>' : ''))}
      ${technical}
      ${post ? '<p><a href="blog.html">← All posts</a></p>' : `<nav class="turns" aria-label="Reading order">${nav(prev, '← Previous')}${nav(next, 'Next →')}</nav>`}
    </article>
    <nav class="outline" aria-label="On this page">${outline ? '<b>On this page</b>' + outline : ''}
      <a class="source-link" href="${github}/blob/main/${manuscriptPath}">Page source ↗</a>
    </nav>
    </main>`
  out(key + '.html', shell(key, title, article, description))
}
for (const page of book) render(page)
for (const post of blog) {
  for (const [mark, kind] of post.markdown.matchAll(/<!--grammar:(\w+)-->/g)) {
    const figure = await grammar(kind)
    post.markdown = post.markdown.replace(mark, () => figure)
  }
  render({ key: post.key, label: post.title, shelf: 'Blog', post, figure: await figures(post.key, post.markdown) })
}
if (blog.length) {
  index.push(['blog', 'Blog', [['main', 'Blog', blog.map((p) => p.title + '. ' + p.summary).join(' ')]], 'Blog'])
  out('blog.html', shell('blog', 'Blog', listing(blog), 'Articles about Ebo, with programs you can run on the page.'))
}
if (cards.size) throw Error('Unknown lesson cards ' + [...cards.keys()].join(', '))
const playground = read('playground.html')
const help = playground.split('<section class="lab-help">')[1].split('</section>')[0]
const settings = help.split(/(?=<h[23] id=")/).flatMap((part) => {
  const h = part.match(/^<h[23] id="([^"]+)">(.+?)<\/h[23]>/)
  if (!h) return []
  const sections = [[h[1], plain(h[2]), plain(part.slice(h[0].length))]]
  for (const [, title, description] of part.matchAll(/<dt>(.*?)<\/dt>\s*<dd>([\s\S]*?)<\/dd>/g))
    sections.push([h[1], plain(title), plain(description)])
  return sections
})
index.push(['playground', 'Playground', settings, 'Tools'])
const vision = read('vision.html')
index.push(['vision', 'Vision & Research', [['controller', 'Controller transfer', plain(vision)]], 'Learn'])
out('vision.html', shell('vision', 'Vision & Research', vision, 'How Ebo tests whether a replacement preserves evidence, gradients and behavior.'))
out('search.js', 'window.pages=' + JSON.stringify(index) + ';')
out('lessons.js', 'window.lessons=' + JSON.stringify(lessons) + ';')
out('visual-data.js', 'window.sceneData=' + JSON.stringify(sceneData) + ';')
const introduction = blog.find((post) => post.key === 'blog-introducing-ebo')
const home = read('home.html')
  .replace('<!--introduction-->', introduction ? `<a href="${introduction.key}.html">Read the introduction →</a>` : '')
  .replace('<!--diagram-count-->', String(Object.keys(scenes).length))
  .replace('<!--orders-->', esc(JSON.stringify(await evaluateOrders())))
  .replace('<!--deck-->', visual('record', sceneData, true))
  .replace(/<!--icon:(\w+)-->/g, (_, name) => {
    const i = scenes[name].initial
    return `<svg class="drawing" viewBox="0 0 380 202" aria-hidden="true">${pictures[name](i, sceneData[name][i]).svg}</svg>`
  })
out(
  'index.html',
  shell(
    'index',
    'Ask a question. Keep the why.',
    home,
    'Ebo is a graph-native, evidence-aware neuro-symbolic programming language for facts, rules, functions and neural models. Run examples and inspect their evidence in your browser.',
  ),
)
out(
  'playground.html',
  shell(
    'playground',
    'Playground',
    playground,
    'Run Ebo programs, edit data and inspect evidence in your browser.',
  ),
)
buildSync({
  entryPoints: ['app.js', 'worker.js', 'lsp-worker.js', 'play.js', 'grammar.js'],
  loader: { '.ebo': 'text' },
  bundle: true,
  minify: true,
  outdir: 'dist',
})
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
