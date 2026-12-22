import { builtins } from './builtins.mjs'
import { demos } from './catalog.mjs'
export const esc = (s) =>
  s
    .replaceAll('&', '&amp;')
    .replaceAll('<', '&lt;')
    .replaceAll('>', '&gt;')
    .replaceAll('"', '&quot;')
export const anchor = (name) => 'fn-' + name
function filtered(groups, kind) {
  return `<div data-filter><div class="filter">
    <input type="search" aria-label="Filter ${kind}" placeholder="Find a ${kind === 'functions' ? 'function, e.g. snapshot' : 'program'}…" autocomplete="off">
    <select aria-label="Category"><option value="">All topics</option>${[...groups.keys()].map((g) => `<option>${g}</option>`).join('')}</select>
    <button>Clear</button><output role="status"></output></div>
    ${[...groups].map(([name, items]) => `<section data-category><h2>${name}</h2>${items.join('')}</section>`).join('')}</div>`
}
export function library(kind, sections, standard) {
  if (kind === 'examples') return exampleLibrary(sections)
  const groups = new Map()
  const api = builtins()
  for (const [key, item] of Object.entries(api)) {
    if (!item.group) continue
    const { detail, info, options, group, guide, demo } = item
    const id = anchor(key)
    const source = demo ? demos[demo]?.source : ''
    const token = key + (item.type === 'keyword' ? '' : '(')
    if (demo && !(key === 'graph' ? /\bgraph\s*\{/.test(source) : source?.includes(token)))
      throw Error('Missing example of ' + key + ' in ' + demo)
    const labels = options.map((t) => t + ':').join(' ')
    const paths = standard.origins.get(key) || []
    const aliases = paths.flatMap((path) => standard.qualify(path, key))
    const names = aliases.join(' ')
    sections.push([id, key, detail + ' ' + labels + ' ' + info, null, aliases])
    if (!groups.has(group)) groups.set(group, [])
    const code = detail
      .split(' / ')
      .map((t) => `<code>${esc(t)}</code>`)
      .join(' or ')
    groups.get(group)
      .push(`<section class="entry" id="${id}" data-group="${group}" data-item="${key} ${names}"><h3><a href="#${id}">${key}</a></h3>
      <div class="signature">${code}</div>
      ${labels ? `<div class="named">Labels ${options.map((o) => '<code>' + o + ':</code>').join(' ')}</div>` : ''}
      <p>${esc(info)}</p>
      ${standard.imports(key)}
      <div class="entry-links">${demo ? `<a href="playground.html#call/${key}">Try ${key} ↗</a>` : ''}<a href="${guide}.html">Guide →</a></div>
    </section>`)
  }
  return filtered(groups, kind)
}

function exampleLibrary(sections) {
  const groups = new Map()
  for (const [key, { tour, source, path, mode, host }] of Object.entries(demos)) {
    const { title, group, lead, edit, diagnostic } = tour
    if (!groups.has(group)) groups.set(group, [])
    const id = 'example-' + key.replaceAll(/[.\/]/g, '-')
    const link = 'playground.html#' + key
    const quick = [
      ...new Set([...source.matchAll(/\b([A-Za-z][\w]*)\s*\(/g)].map((m) => m[1])),
    ].join(' ')
    const text = lead.replaceAll('`', '')
    const tags = [path, key, mode, host === 'none' ? '' : host, quick].join(' ')
    sections.push([id, title, text + ' ' + tags + ' ' + edit, link])
    groups.get(group)
      .push(`<section class="entry example-card" data-item="${esc(tags)}" id="${id}" data-group="${esc(group)}">
       <h3><a href="${link}">${esc(title)} ↗</a></h3>
       <p>${esc(text)}</p>
       <div class="example-tags"><code>${esc(path)}</code>${diagnostic ? '<strong>Intentional diagnostic</strong>' : ''}${host === 'score' || host === 'rank' ? '<span>CPU model</span>' : ''}${mode === 'dataset' ? '<span>RDF data</span>' : ''}</div>
    </section>`)
  }
  return filtered(groups, 'examples')
}
