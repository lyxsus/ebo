import { callers } from './callers.mjs'
import { stories } from './stories.mjs'
import { referenceExamples } from './reference-examples.mjs'
import { teachingInputs } from './decoder-inputs.mjs'
import { readFileSync, readdirSync } from 'node:fs'
const read = (p) => readFileSync(p, 'utf8')
const root = '../examples/'
export const files = Object.fromEntries(
  readdirSync(root, { recursive: true })
    .filter((k) => /\.(ebo|ttl|rows)$|^(neural\/(scorer|pool)|ui\/ranker)\.json$/.test(k))
    .sort()
    .map((k) => [k, read(root + k)]),
)
// Explain the program without assuming familiarity with development history.
files['compiler/represent.ebo'] = files['compiler/represent.ebo'].replace(
  'The same count consumer as M10, with actual bit packing.',
  'Pack the count summary into bits and measure its size.',
)
files['https://example.org/people.ebo'] = files['names/people.ebo']
for (const model of ['gpt2', 'qwen3', 'qwen3-affine']) {
  files['transformers/' + model + '.json'] = JSON.stringify(teachingInputs(model), null, 2).replace(
    /\[\n([^\[\]]+)\]/g,
    (_, xs) => '[' + xs.trim().split(/,\s*/).join(', ') + ']',
  )
}
const data = new Set([
  'scopes/package.ebo',
  'data.ebo',
  'names/defaults.ebo',
  'neural/frame.ebo',
  'ui/cards.ebo',
  'ui/hypotheses.ebo',
])
export function sample(path) {
  if (path.startsWith('programs/'))
    return {
      path,
      mode: path === 'programs/confirm.ebo' ? 'session' : 'checked',
      select: 'result',
      host: 'none',
      source: files[path],
    }
  if (/^training\/(higher|fit|adapters|causal|affine|batched)\.ebo$/.test(path))
    return { path, mode: 'checked', select: 'test', source: files[path] }
  if (path === 'features/resume.ebo' || path === 'dbpedia/live.ebo')
    return { path, mode: 'session', select: 'result', source: files[path] }
  if (['training/session.ebo', 'training/resident.ebo'].includes(path))
    return { path, mode: 'session', select: 'answer', source: files[path] }
  // Both four-bit programs use the same packed weights and a fresh KV cache.
  if (path === 'transformers/qwen3-cached-4bit.ebo')
    return { mode: 'program', host: 'qwen3-affine', path, source: files[path], select: 'logits' }
  const decoder = path.match(
    /^transformers\/((?:gpt2|qwen3)(?:-(?:cached|int8|affine))?)\.ebo$/,
  )?.[1]
  if (decoder)
    return { mode: 'program', host: decoder, path, source: files[path], select: 'logits' }
  const mode = path === 'quickstart/server-data.ebo' || data.has(path) || path.startsWith('data/') ? 'dataset' : 'program'
  const host = /neural\/(device|fit|messages)\./.test(path)
    ? 'score'
    : /ui\/live|compiler\/pipeline/.test(path)
      ? 'rank'
      : 'none'
  return {
    mode,
    host,
    path,
    source: files[path],
    select: path.startsWith('names/cycle-')
      ? 'Fellow'
      : path === 'expressions.ebo'
        ? 'roots'
        : path === 'transformers/greedy.ebo'
          ? 'generated'
          : '',
  }
}
export const examples = Object.keys(files)
  .filter((p) => p.endsWith('.ebo') && !p.startsWith('https:'))
  .map(sample)
// Support files for lessons outside examples/. Keep their relative imports intact.
for (const path of ['docs/semantic.ebo', 'docs/semantic-rules.ebo', 'integration/scoped/pricing.ebo'])
  files[path] = read('../' + path)

const ns = ':: = <https://example.org/review/>.\n'
const context = ns + 'ctx = snapshot(load("../review.ttl"), infer: subclass).\n'
const before = (path, token) => files[path].split(token)[0]
const pageDir = {
  semantic: 'docs',
  'scoped-execution': 'integration/scoped',
  modules: 'queries',
  execution: 'compiler',
  distributed: 'compiler',
  live: 'ui',
  neural: 'neural',
  interactive: 'ui',
  'verified-compiler': 'logic',
}
export function snippet(page, src) {
  const dir = pageDir[page] || 'guide'
  let path = dir + '/example.ebo',
    mode = 'program',
    host = 'none',
    prefix = '',
    suffix = ''
  if (page === 'console')
    suffix = '\nresult = line(console((args: [], interactive: false))::state, "Hello").'
  if (page === 'remote' && src.includes('pub walk(')) suffix = '\nresult = walk(3).'
  if (page === 'live-steering') {
    // Give the quoted query a local example with no live execution privileges.
    prefix =
      '...std::prelude.\n' +
      'ctx = (execution: (runs: [(name: "demo", phase: "done", provenance: [0, 1])])).\n' +
      'result = '
    suffix = '.'
  }
  if (src.startsWith('::') && src.includes('load("./review.ttl")')) path = 'example.ebo'
  if (src.startsWith('onTopic(t)')) {
    prefix = context
    suffix =
      '\nsameRows = match(ctx, same).\notherRows = match(ctx, ' +
      (src.includes('apart =') ? 'apart' : 'separate') +
      ').'
  }
  if (page === 'higher' && src.startsWith('loss(p,d)'))
    prefix = before('training/batched.ebo', 'loss(p, d)')
  if (page === 'affine' && src.startsWith('q = quantize')) {
    prefix = 'W: Float32[1, 64] = [map(i => (i - 16) / 64, arange(64))].\n'
    suffix = '\nvalues = toList(simulate(W)).'
  }
  if (page === 'adapters' && !src.startsWith('W ='))
    prefix = before('training/adapters.ebo', 'p0 =')
  if (page === 'training' && !src.startsWith('p0 =')) {
    prefix = before('training/fit.ebo', 'mid =')
    if (src.startsWith('outgoing')) {
      prefix = before('training/fit.ebo', 'restart =')
      src = src.replace('observe("restart", Bytes)', 'saved')
    }
  }
  if (page === 'planning' && src.startsWith('onTopic ='))
    prefix = context + 'reviewers = [bo, cy, di, eli].\ntopics = [graphs, logic].\n'
  if (page === 'reasoning' && src.startsWith('ctx ='))
    prefix = before('reasoning/contracts.ebo', 'ctx =')
  if (page === 'representation') prefix = ns
  if (page === 'distributed')
    prefix = before('compiler/distributed.ebo', 'pub sites =') + 'currentView = plans::ctx.\n'
  if (page === 'execution')
    prefix =
      before('compiler/execute.ebo', 'pub pair =') + 'one = remove(ctx, graph { b1 topic logic. }).\n'
  if (page === 'interactive') prefix = before('ui/assignment.ebo', 'allowed =')
  if (page === 'live') {
    if (src.startsWith('enough')) {
      path = 'queries/example.ebo'
      prefix = before('queries/shortlist.ebo', 'enough(')
      suffix = '\nrows = match(ctx, eligible(::q, 2)).'
    }
    if (src.startsWith('features'))
      prefix =
        ns +
        '...std::rdf::prelude.\n...std::ui::prelude.\npolicy = src::"../queries/shortlist.ebo".\ns = snapshot(load("../review.ttl"), infer: subclass, incremental: true, complete: [::author, ::employer]).\nw = watch(s, policy::eligible(::q, 2)).\n'
  }
  if (page === 'logic') {
    prefix = before('logic/rules.ebo', 'inherit:') + 'source = snapshot(load("../review.ttl")).\n'
    if (src.startsWith('roots'))
      prefix +=
        'inherit = rule([[?x, rdf::type, ?a], [?a, rdfs::subClassOf, ?b]], [?x, rdf::type, ?b]).\nresult = derive(source, theory([inherit])).\nproof = evidenceFor(result, [bo, rdf::type, Researcher]).\n'
  }
  if (page === 'neural' || page === 'accelerator') host = 'score'
  if (page === 'checked-discovery') {
    if (src.startsWith('employers')) prefix = ns + 'keys = [west, lab, east, north].\n'
    if (src.startsWith('expected')) prefix = before('compiler/observations.ebo', 'expected =')
  }
  if (page === 'overview') {
    if (src.startsWith('staff'))
      prefix = ns + 'g = graph { bo: Researcher { employer lab }. lab: Organization. }.\n'
    if (src.includes('bo: Researcher, Reviewer')) mode = 'dataset'
    if (src.includes('math = linearAlgebra')) {
      path = 'names/example.ebo'
    }
    if (src.includes('weights = solve'))
      prefix = ns + 'M = matrix([[1, 0], [0, 1]]).\ntarget = vec([3, 4]).\n'
    if (src.includes('rules = src::rules'))
      path = 'logic/example.ebo'
  }
  return {
    path,
    mode,
    host,
    ...(page === 'semantic' ? { select: 'result' } : {}),
    source: prefix + src + suffix,
    setup: !!(prefix || suffix),
  }
}

const controller = JSON.parse(read('../crates/ebo-cli/tests/fixtures/e183/demo.json'))
export const demos = {
  record: {
    path: 'record.ebo',
    mode: 'dataset',
    label: 'Six triples',
    source: ns + 'bo: Researcher, Reviewer { employer lab, west; topic graphs, logic }.',
  },
  ...stories,
  review: {
    path: 'review.ebo',
    mode: 'review',
    source: files['review.ebo'],
    label: 'Reviewer evidence',
  },
  scalar: {
    path: 'logic/scalar.ebo',
    mode: 'scalar',
    source: files['logic/scalar.ebo'],
    label: 'Verified arithmetic',
  },
  invalid: { path: 'error.ebo', mode: 'scalar', source: 'x = true.\nx + 3.', label: 'Type error' },
  pool: {
    path: 'neural/pool.json',
    mode: 'attention',
    source: files['neural/pool.json'],
    label: 'Distributed attention',
  },
  skill: {
    path: 'controller.json',
    mode: 'skill',
    source:
      '{\n' +
      Object.entries({ uses: 8, bytes: 544, ...controller })
        .map(([key, value]) => '  "' + key + '": ' + JSON.stringify(value).replaceAll(',', ', '))
        .join(',\n') +
      '\n}',
    label: 'Replay a verified skill',
  },
}
files[demos.skill.path] = demos.skill.source
for (const s of examples) {
  if (s.path === 'compiler/processes.ebo')
    s.note =
      'Design example. The native runtime does not implement these physical processes. Run to inspect the diagnostic.'
  if (s.path === 'queries/remote.ebo')
    s.note = 'Intentional offline import failure. No network access is granted.'
  if (s.path.startsWith('invalid/'))
    s.note = 'Intentional syntax error. Try fixing it and run again.'
  if (s.select)
    s.note =
      'This example selects ' +
      s.select +
      '. Clear the selection to inspect the whole module and its diagnostics.'
  const extra = callers[s.path]
  demos[s.path] = extra
    ? {
        ...s,
        source: s.source.trimEnd() + '\n\n# Playground caller\n' + extra.trim() + '\n',
        note: 'The playground adds a short caller at the bottom of the file.',
        ...(s.path === 'transformers/adapter-feedback.ebo'
          ? { mode: 'session', select: 'result' }
          : {}),
        ...(s.path === 'training/meta-controller.ebo' ? { select: 'result' } : {}),
      }
    : s
}
for (const [key, demo] of Object.entries(referenceExamples(files))) demos['ref/' + key] = demo

import { tours } from './tours.mjs'
export const edits = tours(demos, files)
