import { nextSteps } from './stories.mjs'
import { readFileSync } from 'node:fs'
export const groups = {
  dbpedia: 'Live DBpedia',
  quickstart: "Quickstart",
  start: 'Start here',
  programs: 'Complete programs',
  shop: 'Checkout in three files',
  scopes: 'Packages and namespaces',
  paths: 'Graph traversal',
  features: 'Keyed features',
  stories: 'Everyday puzzles',
  data: 'Facts and datasets',
  ontology: 'Ontologies and schemas',
  names: 'Names and modules',
  queries: 'Patterns and queries',
  reasoning: 'Inference and validation',
  math: 'Expressions and mathematics',
  ui: 'Interactive views',
  training: 'Training and observations',
  neural: 'Neural computation',
  binary: 'Binary tensors',
  transformers: 'Transformer programs',
  logic: 'Rules and proofs',
  compiler: 'Inside the compiler',
  ref: 'Built-in recipes',
  invalid: 'Fix a mistake',
}
export const expectedError = (k) =>
  k === 'invalid' || /^(invalid\/|queries\/remote|compiler\/processes)/.test(k)
export function tours(demos, files) {
  const touched = new Set(),
    checks = []
  for (const block of readFileSync('tours.txt', 'utf8').trim().split(/^## /m).filter(Boolean)) {
    const [head, lead, read, result, edit, change, ...rest] = block.trim().split('\n')
    const name = head.split(' ')[0],
      title = head.slice(name.length + 1)
    const key = Object.hasOwn(demos, name) ? name : name + '.ebo'
    const demo = demos[key]
    if (
      !demo ||
      touched.has(key) ||
      !change?.startsWith('> ') ||
      rest.length ||
      !title ||
      ![lead, read, result, edit].every((line) => line.length > 35)
    )
      throw Error('Check walkthrough for ' + name)
    const [before, after, expect, path] = change
      .slice(2)
      .split(' ~~ ')
      .map((s) => s.replaceAll('\\n', '\n'))
    const text = path ? files[path] : demo.source
    if (!text?.includes(before) || before === after || !expect)
      throw Error('Check edit for ' + key + ': ' + before)
    const group = groups[key.includes('/') ? key.split('/')[0] : 'start']
    if (!group) throw Error('Missing category for ' + name)
    const next = key.startsWith('stories/') && nextSteps[key.slice(8)]
    if (next && !demos[next[0]]) throw Error('Missing follow-up for ' + key)
    demo.tour = {
      ...(next ? { link: 'playground.html#' + next[0], linkText: next[1] } : {}),
      title,
      ...(key === 'dbpedia/live.ebo'
        ? { link: 'dbpedia.html', linkText: 'Understand the delivery rule' }
        : {}),
      ...(key.startsWith('transformers/')
        ? { link: 'transformers.html', linkText: 'Run with local weights' }
        : {}),
      lead,
      read,
      result,
      edit,
      group,
      diagnostic: expectedError(key),
      patch: { before, after, path },
    }
    touched.add(key)
    checks.push([key, expect])
  }
  return checks
}

// Derive the diagram explanation from the guide and the actual selected state.
// Changing a slider must also change the expected result in the playground.
import { pictures } from './diagrams.mjs'
import { scenes } from './visual-programs.mjs'
export function visualTours(data) {
  const guide = readFileSync('guides/visuals.md', 'utf8').split(/^## /m)
  const clean = (s) =>
    s
      .trim()
      .replace(/\[([^\]]+)\]\([^)]+\)/g, '$1')
      .replaceAll('**', '')
  return Object.fromEntries(
    Object.entries(scenes).map(([key, scene]) => {
      const marker = '<!--visual:' + key + '-->'
      const section = guide.find((x) => x.includes(marker))
      const [a, b] = section.slice(section.indexOf('\n')).split(marker)
      const states = data[key].map((_, i) => {
        const view = pictures[key](i, data[key][i])
        return view.result + ' · ' + view.caption
      })
      const id = scene.title
        .toLowerCase()
        .replace(/[^a-z0-9 ]/g, '')
        .replaceAll(' ', '-')
      return [
        key,
        {
          title: scene.title,
          lead: clean(a),
          read: clean(b),
          states,
          edit: scene.hint,
          link: 'visuals.html#' + id,
          linkText: 'Open the diagram',
        },
      ]
    }),
  )
}
