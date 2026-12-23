import { esc } from './library.mjs'
import { builtins } from './builtins.mjs'

// Only the descriptions live here. The interpreter supplies names and origins.
const topics = {
  xml: 'Ordered XML documents and mixed text',
  csv: "Quoted delimited rows",
  encoding: "UTF-8 encoding and SHA-256 digests",
  json: "Portable records and lists",
  path: "Slash-separated file names and extensions",
  text: "Unicode text operations, regular expressions and integer parsing",
  prelude: 'Common types, collections, queries and control flow',
  types: 'Named types and integer widths',
  binary: 'Read, reshape and encode bytes and tensors',
  collections: 'Order, take and locate values',
  columns: 'Whole-column arithmetic, sorting, ranges and stored texts',
  diff: 'Derivatives, Jacobians and Hessian actions',
  discovery: 'Discover, place and verify execution plans',
  logic: 'Inference rules, evidence and checked code',
  math: 'Scalar math, decompositions and solving',
  nn: 'Neural layers, quantization, training and checkpoints',
  random: 'Seeded streams, samples and shuffles',
  rdf: 'Graphs, patterns, validation, updates and evidence',
  relations: 'Edges, inversion and reachability',
  session: 'Request typed observations',
  tensor: 'Keyed axes, features and contractions',
  ui: 'Keyed cards, selection, ranking and changes',
}
const id = (path) => path.replaceAll('::', '-')

export function standardLibrary({ revision, scopes }) {
  if (!scopes?.std || !scopes.host || !revision) throw Error('Missing linker namespaces')
  const api = builtins()
  const modules = Object.keys(topics).map((name) => 'std::' + name)
  if (modules.length !== Object.keys(scopes.std).length || modules.some((p) => !scopes[p]))
    throw Error('Update the standard library descriptions for ' + Object.keys(scopes.std))
  const paths = [...modules, 'host']
  const members = new Map()
  const origins = new Map()
  for (const path of paths) {
    const names = Object.keys(scopes[path]).filter((key) => scopes[path][key].name)
    const natural = new Intl.Collator('en', { numeric: true })
    members.set(path, [...names].sort(natural.compare))
    const prelude = scopes[path].prelude?.scope
    if (prelude && names.some((name) => !scopes[prelude][name]))
      throw Error('The prelude of ' + path + ' must open all of its names')
    for (const name of names) {
      const target = scopes[path][name].name
      if (!Object.hasOwn(api, target) && !Object.hasOwn(scopes['std::types'], target))
        throw Error('Missing reference entry for ' + path + '::' + name)
      if (!origins.has(target)) origins.set(target, [])
      origins.get(target).push(path)
    }
  }
  for (const [key, item] of Object.entries(api))
    if (item.type === 'function' && !origins.has(key))
      throw Error('No explicit import path for ' + key)

  // Include aliases and their nested preludes in search and filtering. The
  // canonical path stays the one to copy into a program.
  const aliases = new Map(paths.map((path) => [path, []]))
  for (const path of paths) {
    for (const [name, { scope }] of Object.entries(scopes[path])) {
      if (!scope) continue
      const alias = path + '::' + name
      if (alias === scope) aliases.get(path).push(alias)
      else {
        aliases.get(scope).push(alias)
        if (scopes[scope].prelude) aliases.get(scope).push(alias + '::prelude')
      }
    }
  }
  const qualify = (path, key) => [path, ...aliases.get(path)].map((p) => p + '::' + key)

  function tree() {
    const branch = (path) =>
      `<a href="#${id(path)}"><code>${path.slice(5)}</code><span>${topics[path.slice(5)]}</span></a>`
    return `<nav class="std-tree" aria-label="Standard library structure">
      <div><strong>std</strong><span>${modules.length} namespaces · ${esc(revision)}</span></div>
      ${modules.map(branch).join('')}</nav>`
  }

  function directory(sections) {
    const group = (path) => {
      const label = path === 'host' ? 'Host declarations' : topics[path.slice(5)]
      const children = Object.entries(scopes[path]).filter(([, entry]) => entry.scope)
      const notes = children.map(([name, { scope }]) => {
        const local = path + '::' + name
        if (local === scope) return `<code>...${local}.</code> opens the names below.`
        return `<code>${local}</code> points to <a href="#${id(scope)}">${scope}</a>.`
      })
      if (path === 'host')
        notes.push(
          'This root sits alongside <code>std</code>. Importing a name gives no permission to use a host resource.',
        )
      const terms = [...aliases.get(path)]
      sections.push([id(path), path, label + ' ' + members.get(path).join(' '), null, terms])
      const links = members.get(path).map((key) => {
        const entry = api[key]
        const fn = entry?.type === 'function'
        const hint = fn ? entry.detail : '{ ' + key + ' } = ' + path + '.'
        const spellings = qualify(path, key)
        if (!fn) terms.push(...spellings)
        const tag = fn ? `a href="functions.html#fn-${key}"` : 'span'
        return `<${tag} data-group="${path}" data-item="${spellings.join(' ')}" title="${esc(hint)}"><code>${key}</code></${fn ? 'a' : 'span'}>`
      })
      return `<section class="std-group" id="${id(path)}" data-category>
        <h3><a href="#${id(path)}">${path}</a><small>${links.length} names</small></h3>
        <p>${label}. ${notes.join(' ')}</p>
        <div class="std-members">${links.join('')}</div></section>`
    }
    return `<div data-filter class="std-browser"><div class="filter">
      <input type="search" aria-label="Find an export" placeholder="Find an export, e.g. gradient" spellcheck="false">
      <select aria-label="Namespace"><option value="">All namespaces</option>${paths.map((p) => `<option>${p}</option>`).join('')}</select>
      <button>Clear</button><output role="status"></output></div>
      ${paths.map(group).join('')}</div>`
  }

  function imports(name) {
    const paths = origins.get(name)
    if (!paths) return ''
    // project is also a sealed root. A projection opens its callable without rebinding the root.
    const statement = name === 'project' ? '...std::rdf::{project}.' : `{ ${name} } = ${paths[0]}.`
    return `<div class="import-paths">Available from ${paths
      .map((path) => `<a href="std.html#${id(path)}"><code>${path}</code></a>`)
      .join(' ')}
      <button type="button" data-import="${statement}" aria-label="Copy import for ${name}">Copy import</button></div>`
  }
  return { tree, directory, imports, origins, qualify }
}
