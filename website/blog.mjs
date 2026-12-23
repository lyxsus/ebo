// Posts are Markdown files in blog/. Charts and graphs are drawn while the site
// builds, so a reader downloads finished SVG and no plotting library.
import { existsSync, readFileSync, readdirSync } from 'node:fs'
import { extname } from 'node:path'
import { instance } from '@viz-js/viz'
import { marked } from 'marked'
import * as vega from 'vega'
import { compile } from 'vega-lite'
import { esc } from './library.mjs'

const fields = ['title', 'date', 'summary', 'draft']

export function readPost(name, text) {
  const fail = (reason) => {
    throw Error('blog/' + name + ' · ' + reason)
  }
  if (!/^[a-z0-9-]+\.md$/.test(name)) fail('use lowercase letters, digits and hyphens in the name')
  const [, head, body] = text.match(/^---\r?\n([\s\S]*?)\r?\n---\r?\n([\s\S]*)$/) || fail('start with a --- header')
  const post = {}
  for (const line of head.split(/\r?\n/)) {
    const [, field, value] = line.match(/^(\w+):\s*(.+?)\s*$/) || fail('cannot read "' + line + '"')
    if (!fields.includes(field)) fail('unknown field ' + field)
    post[field] = value
  }
  for (const field of ['title', 'date', 'summary']) if (!post[field]) fail('add a ' + field)
  const day = new Date(post.date + 'T00:00:00Z')
  if (!/^\d{4}-\d\d-\d\d$/.test(post.date) || Number.isNaN(+day) || day.toISOString().slice(0, 10) !== post.date)
    fail('write the date as YYYY-MM-DD')
  if (post.draft && !['true', 'false'].includes(post.draft)) fail('draft is true or false')
  return {
    ...post,
    draft: post.draft === 'true',
    key: 'blog-' + name.slice(0, -3),
    file: 'blog/' + name,
    day: day.toLocaleDateString('en-GB', { day: 'numeric', month: 'long', year: 'numeric', timeZone: 'UTC' }),
    markdown: '# ' + post.title + '\n\n' + body.trim() + '\n',
  }
}

export function posts(drafts = false) {
  if (!existsSync('blog')) return []
  return readdirSync('blog')
    .filter((name) => name.endsWith('.md') && name !== 'README.md')
    .map((name) => readPost(name, readFileSync('blog/' + name, 'utf8')))
    .filter((post) => drafts || !post.draft)
    .sort((a, b) => b.date.localeCompare(a.date) || a.key.localeCompare(b.key))
}

// The site's own colors, so a figure follows the light and dark themes.
const theme = {
  background: 'transparent',
  font: 'DMSans, sans-serif',
  axis: {
    labelColor: 'var(--muted)',
    titleColor: 'var(--muted)',
    labelFontSize: 13,
    titleFontSize: 13,
    titleFontWeight: 500,
    gridColor: 'var(--line)',
    domainColor: 'var(--line)',
    ticks: false,
    labelPadding: 8,
    labelLimit: 240,
    titlePadding: 12,
  },
  legend: {
    labelColor: 'var(--body)',
    titleColor: 'var(--muted)',
    labelFontSize: 13,
    titleFontSize: 13,
    orient: 'top',
    labelLimit: 240,
    symbolType: 'circle',
  },
  header: { labelColor: 'var(--body)', titleColor: 'var(--muted)', labelFontSize: 13 },
  title: { color: 'var(--ink)', fontSize: 15 },
  view: { stroke: null },
  range: { category: [1, 2, 3, 4].map((n) => 'var(--series-' + n + ')') },
  mark: { color: 'var(--series-1)' },
  bar: { cornerRadiusEnd: 4 },
  line: { strokeWidth: 2 },
  point: { size: 64, filled: true },
  rule: { color: 'var(--muted)' },
  text: { color: 'var(--ink)', fontSize: 13 },
}

function table(rows) {
  const columns = Object.keys(rows[0])
  const cells = (tag, values) => '<tr>' + values.map((v) => `<${tag}>${esc(String(v ?? ''))}</${tag}>`).join('') + '</tr>'
  return `<details><summary>Show the data</summary><table><thead>${cells('th', columns)}</thead><tbody>${rows
    .map((row) => cells('td', columns.map((c) => row[c])))
    .join('')}</tbody></table></details>`
}

export async function chart(source, id) {
  const spec = JSON.parse(source)
  if (spec.data?.url) {
    const type = extname(spec.data.url).slice(1)
    spec.data = { values: [...vega.read(readFileSync('blog/' + spec.data.url, 'utf8'), { type, parse: 'auto' })] }
  }
  const drawing = async (size, width) => {
    const sized = { height: 280, ...spec, width, autosize: { type: 'fit-x', contains: 'padding' } }
    const view = new vega.View(vega.parse(compile(sized, { config: theme }).spec), { renderer: 'none' })
    const svg = await view.toSVG()
    view.finalize()
    return `<div class="${size}">${svg
      .replace(/(\bid="|url\(#|href="#)/g, `$1${id}-${size}-`)
      // A description becomes the tooltip of its mark.
      .replace(/(<path aria-label="([^"]+)" role="graphics-symbol"[^>]*?)(?:\/>|><\/path>)/g, '$1><title>$2</title></path>')}</div>`
  }
  const rows = spec.data?.values
  return {
    drawing: (await drawing('wide', 700)) + (await drawing('narrow', 340)),
    data: rows?.length ? table(rows) : '',
  }
}

const viz = await instance()
export function graph(source) {
  const svg = viz.renderString(source, {
    format: 'svg',
    graphAttributes: { bgcolor: 'transparent', pad: 0.1, nodesep: 0.35, ranksep: 0.55 },
    nodeAttributes: { shape: 'box', style: 'rounded', fontname: 'Helvetica', fontsize: 12, margin: '0.18,0.1' },
    edgeAttributes: { fontname: 'Helvetica', fontsize: 11, arrowsize: 0.7 },
  })
  // Graphviz names every shape in a <title>. Browsers show it as a tooltip.
  return { drawing: svg.slice(svg.indexOf('<svg')).replace(/<title>[\s\S]*?<\/title>\s*/g, ''), data: '' }
}

// ```chart Caption   holds a Vega-Lite specification.
// ```graph Caption   holds a Graphviz graph.
const kinds = { chart, graph }
export const isFigure = (lang = '') => Object.hasOwn(kinds, lang.split(/\s/)[0])
export async function figures(key, markdown) {
  const drawn = new Map()
  const blocks = []
  marked.walkTokens(marked.lexer(markdown), (token) => {
    if (token.type === 'code' && isFigure(token.lang)) blocks.push(token)
  })
  for (const [i, { lang, text }] of blocks.entries()) {
    const [kind] = lang.split(/\s/)
    const caption = lang.slice(kind.length).trim()
    if (!caption) throw Error(key + ' · write a caption after ```' + kind)
    const id = key + '-figure-' + (i + 1)
    try {
      const { drawing, data } = await kinds[kind](text, id)
      drawn.set(
        lang + '\n' + text,
        `<figure class="plot ${kind}" id="${id}"><div class="canvas" role="img" aria-label="${esc(caption)}">${drawing}</div><figcaption>${esc(caption)}</figcaption>${data}</figure>`,
      )
    } catch (err) {
      throw Error(key + ' · ' + kind + ' "' + caption + '" · ' + err.message)
    }
  }
  return ({ lang, text }) => drawn.get(lang + '\n' + text)
}

export const listing = (all) => `<main id="main" class="posts">
<h1>Blog</h1>
<p>Articles about Ebo, with programs you can run on the page.</p>
${all
  .map(
    ({ key, title, day, summary, draft }) =>
      `<a href="${key}.html"><small>${day}${draft ? ' · Draft' : ''}</small><h2>${esc(title)}</h2><p>${esc(summary)}</p></a>`,
  )
  .join('\n')}
</main>`
