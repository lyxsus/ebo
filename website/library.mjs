import { builtins } from './builtins.mjs'
import { demos } from './catalog.mjs'
export const esc = (s) =>
  s
    .replaceAll('&', '&amp;')
    .replaceAll('<', '&lt;')
    .replaceAll('>', '&gt;')
    .replaceAll('"', '&quot;')
export const anchor = (name) => 'fn-' + name
function filter(kind, category, options, body) {
  return `<div data-filter><div class="filter">
    <input type="search" aria-label="Filter ${kind}" placeholder="Find a ${kind === 'functions' ? 'function, e.g. snapshot' : 'program'}…" autocomplete="off">
    <select aria-label="Category"><option value="">All ${category}</option>${options.map((g) => `<option>${g}</option>`).join('')}</select>
    <button>Clear</button><output role="status"></output></div>
    ${body}</div>`
}
// Inside a module, functions stay together by subject.
function moduleSection(name, subjects, about) {
  const many = subjects.size > 1
  const lists = [...subjects].map(
    ([subject, items]) =>
      `<div data-category>${many ? `<p class="subject">${subject}</p>` : ''}${items.join('')}</div>`,
  )
  return `<section data-category class="module" id="${about.id}"><h2>${name}</h2>
    <p>${esc(about.text)}</p>${lists.join('')}</section>`
}
export function library(kind, sections, standard) {
  if (kind === 'examples') return exampleLibrary(sections)
  const modules = new Map()
  const api = builtins()
  for (const [key, item] of Object.entries(api)) {
    if (!item.group) continue
    const { detail, info, options, group, guide, demo } = item
    const module = item.module ?? group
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
    if (!modules.has(module)) modules.set(module, new Map())
    const subjects = modules.get(module)
    if (!subjects.has(group)) subjects.set(group, [])
    const code = detail
      .split(' / ')
      .map((t) => `<code>${esc(t)}</code>`)
      .join(' or ')
    subjects.get(group)
      .push(`<section class="entry" id="${id}" data-group="${module}" data-item="${key} ${group} ${names}"><h3><a href="#${id}">${key}</a></h3>
      <div class="signature">${code}</div>
      ${labels ? `<div class="named">Labels ${options.map((o) => '<code>' + o + ':</code>').join(' ')}</div>` : ''}
      <p>${esc(info)}</p>
      ${standard.imports(key)}
      <div class="entry-links">${demo ? `<a href="playground.html#call/${key}">Try ${key} ↗</a>` : ''}<a href="${guide}.html">Guide →</a></div>
    </section>`)
  }
  // The words of the language come first, then the modules in name order.
  const names = [...modules.keys()].sort(
    (a, b) => a.startsWith('std::') - b.startsWith('std::') || (a < b ? -1 : 1),
  )
  const body = names.map((name) => moduleSection(name, modules.get(name), standard.about(name)))
  const links = names.map((name) => `<a href="#${standard.about(name).id}">${name}</a>`)
  const nav = `<nav class="module-links" aria-label="Modules">${links.join('')}</nav>`
  return filter(kind, 'modules', names, nav + body.join(''))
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
  const body = [...groups].map(
    ([name, items]) => `<section data-category><h2>${name}</h2>${items.join('')}</section>`,
  )
  return filter('examples', 'topics', [...groups.keys()], body.join(''))
}
