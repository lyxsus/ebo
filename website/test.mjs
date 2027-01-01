import { version } from './assets.mjs'
import { builtins } from './builtins.mjs'
import { find } from './search.mjs'
import { chart, figures, graph, posts, readPost } from './blog.mjs'
import { job, meanings, move, operator, plain, ranked, ranks, selfMoves, starts } from './grammar.mjs'
import { calculate, files as grammarFiles, run } from './grammar-build.mjs'
import { scenes } from './visual-programs.mjs'
import { tryEdit } from './example-edits.mjs'
import { expectedError } from './tours.mjs'
import { files, demos, edits } from './catalog.mjs'
import { execute } from './probe.mjs'
import { readFileSync, readdirSync, existsSync } from 'node:fs'
import assert from 'node:assert/strict'
import { createHash } from 'node:crypto'
import { runInNewContext } from 'node:vm'

const read = (f) => readFileSync('dist/' + f, 'utf8')
const w = {}
runInNewContext(read('lessons.js'), { window: w })
const html = readdirSync('dist').filter((f) => f.endsWith('.html'))
const release = JSON.parse(read('version.json'))
assert.match(release.version, /^\d+\.\d+\.\d+/)
assert.match(read('contact.html'), /mailto:lyxsus@gmail\.com/)
assert.match(read('contact.html'), /Sergei Antoninko/)
for (const page of html) {
  assert(read(page).includes('name="ebo-version" content="' + release.version + '"'), page)
  assert(read(page).includes('v' + release.version + ' · ' + release.channel), page)
  assert(read(page).includes('href="contact.html"'), page)
}
const internalLabels = /[Rr]oadmap|ROADMAP|[Mm]ilestone|(?<!Apple )\bM[1-9]\d?\b/
for (const file of ['lessons.js', 'samples.js'])
  assert.doesNotMatch(read(file), internalLabels, file)
for (const key of ['migration', 'roadmap']) assert(!html.includes(key + '.html'), key)
let links = 0
for (const page of html) {
  const body = read(page)
  assert.doesNotMatch(body.replace(/<[^>]*>/g, ''), internalLabels, page)
  assert.match(body, /<h1[ >]/, page)
  for (const [, source] of body.matchAll(
    /class="source-link" href="https:\/\/github.com\/lyxsus\/ebo\/blob\/main\/([^"]+)"/g,
  ))
    assert(existsSync('../' + source), page + ' missing page source ' + source)
  for (const [, url] of body.matchAll(/(?:href|src)="([^"]+)"/g)) {
    if (/^(https?:|mailto:)/.test(url)) continue
    const [path, hash] = url.split('#')
    const [file] = path.split('?')
    if (/\.(js|css)$/.test(file)) assert.equal(path, file + version)
    assert(existsSync('dist/' + (file || page)), page + ' ' + url)
    if (file === 'playground.html' && hash && !['settings-help', 'models', 'main'].includes(hash)) {
      const [kind, name, pos] = hash.split('/')
      if (kind === 'call') assert(demos[builtins()[name].demo], url)
      else if (kind === 'viz') assert.equal(Number(pos), scenes[name].initial, url)
      else if (kind === 'lesson') assert(Object.hasOwn(w.lessons, name + '/' + pos), url)
      else assert(Object.hasOwn(demos, hash), url)
    } else if (hash) assert(read(file || page).includes('id="' + hash + '"'), page + ' ' + url)
    links++
  }
}
runInNewContext(read('search.js'), { window: w })
assert.equal(w.pages.length, html.length - 1)
for (const [k] of w.pages) assert(html.includes(k + '.html'))
for (const [query, target] of [
  ['std::diff', 'std.html#std-diff'],
  ['std::nn::prelude', 'std.html#std-nn'],
  ['std::tensor', 'std.html#std-tensor'],
  ['std::types::UInt45', 'std.html#std-types'],
  ['std::nn::linear', 'functions.html#fn-linear'],
  ['std::diff::prelude::gradient()', 'functions.html#fn-gradient'],
  ['std::rdf::project', 'functions.html#fn-project'],
  ['std::collections::map', 'functions.html#fn-map'],
  ['std::live::map', 'functions.html#fn-live::map'],
  ['std::live::prelude::map()', 'functions.html#fn-live::map'],
  ['std::tensor::matmul', 'functions.html#fn-matmul'],
  ['CPU model', 'playground.html#models'],
  ['Scorer + gradients', 'playground.html#models'],
  ['Live ranker', 'playground.html#models'],
  ['Playground settings', 'playground.html#settings-help'],
  ['KV cache', 'transformers.html#what-goes-in-the-kv-cache'],
  ['toFloat32()', 'functions.html#fn-toFloat32'],
  ['Float32()', 'functions.html#fn-Float32'],
]) {
  assert.equal(find(w.pages, query)[0]?.url, target, query)
  const [page, anchor] = target.split('#')
  assert(read(page).includes('id="' + anchor + '"'), query)
}
console.log(html.length + ' pages, ' + links + ' local references checked')

const draft = '---\ntitle: A & B\ndate: 2026-02-28\nsummary: Two letters.\ndraft: true\n---\nText.\n'
assert.equal(readPost('a-b.md', draft).key, 'blog-a-b')
assert.equal(readPost('a-b.md', draft).draft, true)
assert.equal(readPost('a-b.md', draft.replace('draft: true\n', '')).draft, false)
assert.throws(() => readPost('a-b.md', draft.replace('02-28', '02-30')), /YYYY-MM-DD/)
assert.throws(() => readPost('a-b.md', draft.replace('summary: Two letters.\n', '')), /add a summary/)
assert.throws(() => readPost('a-b.md', draft.replace('draft:', 'drafts:')), /unknown field/)
assert(posts().every((post) => !post.draft))
for (const post of posts(process.env.DRAFTS === '1')) {
  assert(html.includes(post.key + '.html') && read('blog.html').includes(post.key + '.html'), post.key)
  assert.doesNotMatch(read(post.key + '.html'), /<pre><code>[^<]*digraph/, post.key)
}
const bars = '{"data":{"values":[{"n":"<a>","v":2}]},"mark":"bar","encoding":{"x":{"field":"v"},"y":{"field":"n"}}}'
const drawn = await chart(bars, 'test')
assert.match(drawn.drawing, /class="wide"><svg[\s\S]*class="narrow"><svg/)
assert.match(drawn.drawing, /<title>v: 2; n: &lt;a/)
assert.match(drawn.data, /<td>&lt;a&gt;<\/td>/)
assert.match(graph('digraph { a -> b }').drawing, /^<svg[\s\S]*class="edge"/)
await assert.rejects(figures('test', '```chart\n{}\n```'), /write a caption/)
await assert.rejects(figures('test', '```graph Arrows\ndigraph { a -> }\n```'), /graph "Arrows"/)
console.log('Blog headers, drafts and figures checked')

// The figures that change copies of Ebo's lexer and parser.
{
  const base = ranks(grammarFiles['parser.ebo'])
  assert.equal(ranked(grammarFiles['parser.ebo'], base), grammarFiles['parser.ebo'])
  const read = async (parser, source, select = 'reading') =>
    (await run(job({ ...grammarFiles, 'parser.ebo': parser }, 'itself.ebo', { source: JSON.stringify(source) }, select))).value
  const original = grammarFiles['parser.ebo']
  const same = (await read(original, original)).shape
  const explicit = await read(original, original, 'explicit')
  const written = (await read(original, explicit)).shape
  const states = []
  for (const [, kind, below] of selfMoves) {
    const at = (rows, k) => rows.findIndex((r) => r.kind === k)
    const parser = ranked(original, move(base, at(base, kind), at(base.filter((r) => r.kind !== kind), below), base))
    const now = await read(parser, parser)
    states.push(now.count ? 'broken' : now.shape === same ? 'same' : 'different')
    assert.equal((await read(parser, explicit)).shape, written, kind)
  }
  assert.deepEqual(states, ['same', 'broken', 'different'])
  const star = ranked(original, move(base, 5, 4, base))
  const { value } = await run(job({ ...grammarFiles, 'parser.ebo': star }, 'tree.ebo', { source: '"2 + 3 * 4"' }))
  assert.equal(await calculate(value.text), '20')
  for (const [key, answer] of Object.entries({ apply: '12', remainder: '3', max: '7', both: '[1, 2, 3, 4]' })) {
    const { symbol, rank, source } = starts[key]
    const values = { symbol: JSON.stringify(symbol), meaning: meanings[key].ebo, source: JSON.stringify(source) }
    const { value } = await run(job(operator(grammarFiles, symbol, rank).files, 'dialect.ebo', values))
    assert.equal((await run(plain(value.text))).output, answer, key)
  }
  console.log('Changed copies of the parser checked')
}

for (const name of Object.keys(scenes))
  assert(read('visuals.html').includes('data-scene="' + name + '"'))
const api = Object.entries(builtins()).filter(([, v]) => v.group)
for (const [k, v] of api) {
  assert(read('functions.html').includes('id="fn-' + k + '"'), k)
  assert.equal(find(w.pages, k)[0]?.url, 'functions.html#fn-' + k, k)
  if (k !== 'binaryResource') assert(demos[v.demo], k)
}
const functionsPage = read('functions.html')
const moduleOf = (id) => functionsPage.slice(0, functionsPage.indexOf(id)).split('id="module-').at(-1).split('"')[0]
assert.equal(moduleOf('id="fn-replace"'), 'text')
assert.equal(moduleOf('id="fn-linear"'), 'nn')
assert(functionsPage.includes('<option>std::text</option>'))
console.log(api.length + ' function and language form entries checked')
const { scopes, revision } = await execute({ mode: 'standard', source: '', files: {} })
assert(read('std.html').includes(revision))
assert.equal(scopes.std.host, undefined)
assert(!scopes['std::nn'].exp && scopes['std::nn::prelude'].exp)
async function checkImports(declarations, expression = '42') {
  const result = await execute({
    mode: 'checked',
    files: {},
    source: declarations + '\nresult = ' + expression + '.',
    select: 'result',
  })
  assert(result.json, result.error || result.trap)
  return result.json.values.result
}
for (const [scope, exports] of Object.entries(scopes)) {
  const projection = 'subset = ' + scope + '::{' + Object.keys(exports).join(', ') + '}.'
  assert.equal(await checkImports(projection), 42, scope)
}
const copies = [...read('functions.html').matchAll(/data-import="([^"]+)"/g)].map((m) => m[1])
assert.equal(copies.length, api.filter(([, entry]) => entry.type === 'function').length)
assert.equal(await checkImports(copies.join('\n')), 42)
assert.deepEqual(
  await checkImports(
    '...std::rdf::{project}.',
    'project(pattern(?x, ?y) { ?x <urn:name> ?y. }, ?x)',
  ),
  { columns: ['?x'], kind: 'pattern' },
)
console.log(
  Object.keys(scopes).length +
    ' scopes projected and ' +
    copies.length +
    ' copyable imports checked',
)
let inline = 0
for (const page of html) {
  const content = read(page)
  for (const [, key, encoded] of content.matchAll(
    /data-lesson="([^"]+)" data-program="([^"]+)"/g,
  )) {
    const args = JSON.parse(decodeURIComponent(encoded))
    assert.doesNotMatch(args.source, /\b(?:import|reexport)\s*\(/, key)
    const { tour, ...lesson } = w.lessons[key]
    assert.equal(JSON.stringify(lesson), JSON.stringify(args), key)
    assert(
      tour.title &&
        tour.link.startsWith(page + '#') &&
        content.includes('id="' + tour.link.split('#')[1] + '"'),
      key,
    )
    const result = await execute(args)
    assert(
      result.summary || result.artifact?.instructions,
      page + ': ' + JSON.stringify(result).slice(0, 350),
    )
    inline++
  }
}
assert(inline >= 117)
assert.equal(inline, Object.keys(w.lessons).length)
console.log(inline + ' rendered Ebo blocks evaluated in WASM')
let good = 0,
  bad = 0
for (const [key, sample] of Object.entries(demos)) {
  assert.doesNotMatch(sample.source, /\b(?:import|reexport)\s*\(/, key)
  const r = await execute({ ...sample, data: key === 'review' ? files['review.ttl'] : null })
  if (expectedError(key)) {
    assert(r.error, key)
    bad++
  } else {
    assert(!r.trap && !r.error, key + ': ' + (r.trap || r.error))
    if (key === 'logic/context.ebo') assert.deepEqual(r.json.values.denied, [true, true])
    good++
  }
}

console.log(good + ' catalog successes and ' + bad + ' expected diagnostics')
assert.equal(edits.length, Object.keys(demos).length)
for (const [key, expect] of edits) {
  const demo = demos[key]
  const { project, source } = tryEdit(demo, files)
  const result = await execute({
    ...demo,
    files: project,
    source,
    data: key === 'review' ? project['review.ttl'] : null,
  })
  assert(!result.trap && !result.error, key + ': ' + (result.error || result.trap))
  assert(
    ((result.output || '') + JSON.stringify(result)).replace(/\s+/g, ' ').includes(expect),
    key + ' edited result should contain ' + expect,
  )
}
console.log(edits.length + ' walkthrough edits checked against browser WASM')

// Pinned independently with the native ebo-skill-verify --simulate fixture.
const replay = (patch) =>
  execute({
    mode: 'skill',
    source: JSON.stringify({ ...JSON.parse(demos.skill.source), ...patch }),
  })
for (const [uses, dispatch, size] of [
  [8, 'direct', 544],
  [1, 'sequential', 32],
]) {
  const { plan, reference } = (await replay({ uses })).json
  assert.equal(plan.dispatch, dispatch)
  assert.equal(plan.payloadBytes, size)
  assert.equal(plan.recordsChecked, 64)
  assert.equal(plan.coordinatesChecked, 1024)
  assert.deepEqual(reference.finalState, [0, 3])
  assert.equal(
    createHash('sha256').update(JSON.stringify(reference.steps)).digest('hex'),
    '09bda3ab866a770d227f24129a87f55c5c9f84e2687dda94b8a07dd8f04ed1e0',
  )
}
assert.match((await replay({ bytes: 31 })).error, /smallest searched controller needs 32/)
assert.match((await replay({ events: [4] })).error, /invalid event/)
assert.match((await replay({ uses: 0 })).error, /positive reuse/)
assert.deepEqual((await replay({ events: [0] })).json.reference.finalState, [0, 1])
console.log('Both plans matched the native 24-event trace, one-step edit and refusals checked')

for (const name of ['gpt2', 'qwen3']) {
  const sample = demos['transformers/' + name + '.ebo']
  const path = 'transformers/' + name + '.json'
  const checkpoint = JSON.parse(files[path])
  const predict = (tokens) =>
    execute({ ...sample, files: { ...files, [path]: JSON.stringify({ ...checkpoint, tokens }) } })
  const first = (await predict([0, 1, 2])).json.values.logits
  const other = (await predict([0, 1, 3])).json.values.logits
  assert.deepEqual(first.shape, [3, 4])
  assert.deepEqual(first.preview.slice(0, 8), other.preview.slice(0, 8))
  assert.notDeepEqual(first.preview.slice(8), other.preview.slice(8))
  assert.match((await predict([4])).error, /0 and 3/)
  const cached = demos['transformers/' + name + '-cached.ebo']
  for (const tokens of [[0], [2, 1], [0, 1, 2], [3, 1, 0, 3, 1, 1, 2, 1]]) {
    const ordinary = await predict(tokens)
    assert.deepEqual(ordinary.prompt, tokens)
    assert.equal(ordinary.cached, false)
    assert.equal(ordinary.json.values.logits.truncated, false)
    assert.equal(ordinary.json.values.logits.preview.length, 4 * tokens.length)
    const incremental = await execute({
      ...cached,
      files: { ...files, [path]: JSON.stringify({ ...checkpoint, tokens }) },
    })
    assert(!incremental.error && !incremental.trap, incremental.error || incremental.trap)
    assert.deepEqual(incremental.prompt, tokens)
    assert.equal(incremental.cached, true)
    const full = await execute({
      ...sample,
      source: sample.source + '\nlastRow = logits[count(tokens) - 1].',
      select: 'lastRow',
      files: { ...files, [path]: JSON.stringify({ ...checkpoint, tokens }) },
    })
    const prefix = full.json.values.lastRow.preview
    assert.deepEqual(ordinary.json.values.logits.preview.slice(-4), prefix)
    assert.equal(prefix.length, 4)
    const row = incremental.json.values.logits
    assert.deepEqual(row.shape, [1, 4])
    for (const [i, score] of prefix.entries())
      assert(Math.abs(row.preview[i] - score) < 1e-5, name + ' cached position ' + tokens.length)
  }
  const rounded = (await execute(demos['transformers/' + name + '-int8.ebo'])).json.values.logits
  assert.deepEqual(rounded.shape, [1, 4])
  const original = first.preview.slice(-4)
  assert.notDeepEqual(original, rounded.preview)
  assert.equal(
    rounded.preview.indexOf(Math.max(...rounded.preview)),
    original.indexOf(Math.max(...original)),
  )
  const change = (await execute({ ...sample, source: tryEdit(sample, files).source })).json.values
    .logits
  if (name === 'gpt2') assert.notDeepEqual(first, change)
  else assert.deepEqual(first, change)
}
{
  const example = demos['transformers/gpt2.ebo']
  const path = 'transformers/gpt2.json'
  const input = JSON.parse(files[path])
  const last = async (select, tokens) => {
    const output = await execute({
      ...example,
      select,
      files: { ...files, [path]: JSON.stringify({ ...input, tokens }) },
    })
    return output.json.values[select].preview.slice(-4)
  }
  for (const [stage, first] of Object.entries({
    embedded: -0.375,
    stack: -0.537,
    hidden: -0.754,
    logits: 0.929,
  })) {
    const original = await last(stage, [0, 1, 2])
    const changed = await last(stage, [3, 1, 2])
    assert.equal(+original[0].toFixed(3), first, stage)
    if (stage === 'embedded') assert.deepEqual(original, changed)
    else assert.notDeepEqual(original, changed)
  }
}
console.log('Both mini decoders preserve earlier scores on a future token edit')

// Drive the same JSON boundary used by the playground worker.
{
  const program = demos['training/session.ebo']
  const start = await execute(program)
  const resume = (state, value, permit) => {
    const { pending } = JSON.parse(state.checkpoint)
    return execute({
      ...program,
      action: 'resume',
      checkpoint: state.checkpoint,
      request: pending.id,
      permit: permit ?? pending.channel,
      value,
    })
  }
  assert((await resume(start, '[1]')).error)
  assert((await resume(start, '[1,2]', 'human')).error)
  const middle = await resume(start, '[1.5,2]')
  assert.equal(JSON.parse(middle.checkpoint).pending.payload, 3.5)
  assert((await resume(middle, '3.5')).error)
  for (const n of [4, 3]) {
    const { checkpoint } = await resume(middle, String(n))
    const state = JSON.parse(checkpoint)
    assert.deepEqual(state.result, [3.5, n, n])
    assert.equal(state.receipts.length, 2)
    const replay = { ...program, checkpoint, action: 'replay' }
    assert.equal((await execute(replay)).checkpoint, checkpoint)
    assert((await execute({ ...replay, source: program.source.replace(' + ', ' - ') })).error)
    assert((await execute({ ...replay, checkpoint: checkpoint.replace('1.5', '1.6') })).error)
  }
  console.log('Typed replies, grants, branching, replay and stale checkpoints checked')
}

const { extract, check, replay: transferReplay } = await import('./transfer.mjs')
const table = extract()
assert.equal(table.length, 64)
assert.equal(check(table), -1)
for (const patch of [
  {},
  {
    payload: Array.from({ length: 16 }, (_, i) => 100 + i),
    events: [3, 2, 1, 0, 3],
  },
  { state: [3, 2], events: [1, 3, 2] },
]) {
  const input = { ...JSON.parse(demos.skill.source), ...patch }
  assert.deepEqual(transferReplay(table, input), (await replay(patch)).json.reference.steps)
}
table[0][1][0] ^= 1
assert.equal(check(table), 0)
// Single-file programs are downloadable sources, not reconstructed snippets.
const programs = Object.values(w.lessons).filter((l) => l.path.startsWith('programs/'))
assert.equal(programs.length, 7)
for (const example of programs) {
  assert.equal(example.source, files[example.path])
  assert.equal(read(example.path), files[example.path])
  assert(read('programs.html').includes('href="' + example.path + '" download'))
}
const shop = demos['shop/checkout.ebo']
for (const module of ['checkout', 'prelude', 'shipping']) {
  const path = 'shop/' + module + '.ebo'
  assert.equal(read(path), files[path])
  assert(read('modules.html').includes('href="' + path + '" download'))
}
assert.equal((await execute(shop)).json.values.result.total, 5150)
assert.deepEqual(
  (await execute({ ...shop, source: shop.source.replace('quantity: 3', 'quantity: 4') })).json
    .values.result,
  { shipping: 0, subtotal: 5100, total: 5100 },
)
const rates = 'shop/shipping.ebo'
const lower = { ...files, [rates]: files[rates].replace('threshold = 5000', 'threshold = 4700') }
assert.equal((await execute({ ...shop, files: lower })).json.values.result.total, 4700)
assert.match(
  (await execute({ ...shop, source: shop.source + '\nleak = src::shipping::threshold.' })).error,
  /private binding/,
)
async function answer(name, before, after) {
  const sample = demos['programs/' + name + '.ebo']
  const source = before ? sample.source.replace(before, after) : sample.source
  const report = await execute({ ...sample, source })
  assert(report.json, report.error || report.trap)
  return report.json.values.result
}
assert.equal((await answer('restock')).totalCents, 8350)
assert.deepEqual(await answer('invoice'), { rides: 2, customer: 'Zoe', dueCents: 1250 })
assert.deepEqual(await answer('dispatch'), ['urn:repair:lee'])
assert.deepEqual((await answer('outage')).after, ['urn:build:booking', 'urn:build:http'])
assert.deepEqual((await answer('supplier', 'freight: 9', 'freight: 10')).best, [
  'urn:supply:elm',
  'urn:supply:pine',
])
assert.deepEqual((await answer('calibrate')).corrected, [20.99609375, 23.99609375])
async function conversation(path, replies, edited = false) {
  const sample = demos[path + '.ebo']
  const source = edited ? tryEdit(sample, files).source : sample.source
  const program = { ...sample, source }
  let response = await execute(program)
  for (const value of replies) {
    const { pending } = JSON.parse(response.checkpoint)
    response = await execute({
      ...program,
      action: 'resume',
      checkpoint: response.checkpoint,
      request: pending.id,
      permit: pending.channel,
      value: JSON.stringify(value),
    })
    assert(response.checkpoint, response.error || response.trap)
  }
  return JSON.parse(response.checkpoint)
}
assert.equal((await conversation('programs/confirm', [12, true], true)).result.record.cents, 1375)
assert.equal((await conversation('programs/confirm', [12, false])).result.record.items, 0)
const payroll = await conversation('features/resume', [4800])
assert.equal(Buffer.from(payroll.result.tensor.base64, 'base64').readFloatLE(4), 4800)
const targets = [2, 4, 6, 8, 10]
assert.equal((await conversation('training/resident', [targets, targets, targets])).result[0], 3)
assert.equal((await conversation('training/resident', [targets], true)).result[0], 1)
const updated = await conversation('transformers/adapter-feedback', [1], true)
assert(updated.result[1] > updated.result[0])
const q4 = demos['transformers/qwen3-affine.ebo']
const logits = (await execute(q4)).json.values.logits
assert.deepEqual(logits.shape, [1, 4])
assert.equal(logits.preview.indexOf(Math.max(...logits.preview)), 3)
const cachedQ4 = await execute(demos['transformers/qwen3-cached-4bit.ebo'])
assert.equal(cachedQ4.cached, true)
assert.deepEqual(cachedQ4.json.values.logits, logits)
const path = 'transformers/qwen3-affine.json'
const packed = JSON.parse(files[path])
packed.weights['model.embed_tokens.weight'].values[0] = 0.5
assert.match(
  (await execute({ ...q4, files: { ...files, [path]: JSON.stringify(packed) } })).error,
  /32-bit word/,
)
console.log('Downloads, edited decisions, four new sessions and native Q4 format checked')

// Exercise the real Ebo program with controlled SPARQL replies. No network in CI.
const cityReply = (countries) => JSON.stringify({
  head: { vars: ['country'] },
  results: { bindings: countries.map((country) => ({ country })) },
})
const iri = (name) => ({ type: 'uri', value: 'http://dbpedia.org/resource/' + name })
for (const edited of [false, true]) {
  const names = ['France', 'Germany']
  const state = await conversation('dbpedia/live', [cityReply(names.map(iri))], edited)
  const city = edited ? 'Paris' : 'Berlin'
  const report = state.result.record
  assert.equal(report.decision, 'Manual review')
  assert.deepEqual(report.observations.map(x => x.record.country.iri), names.map(name => iri(name).value))
  const [france, germany] = report.observations.map(x => x.record)
  assert.equal(germany.decision, 'Dispatch available')
  assert.deepEqual(germany.routes, [{ record: { hub: { iri: 'urn:delivery:berlinHub' }, proofVerified: true } }])
  assert.deepEqual(france.routes, [])
  assert.equal(france.localFacts[0].record.status.iri, 'urn:delivery:Maintenance')
  const { channel, payload } = state.receipts[0].request
  assert.equal(channel, 'https://dbpedia.org/sparql')
  assert.equal(payload.edge.subject, iri(city).value)
  assert.equal(payload.select,
    `SELECT DISTINCT ?country WHERE { <${iri(city).value}> <http://dbpedia.org/ontology/country> ?country .  } LIMIT 5`)
}
assert.deepEqual((await conversation('dbpedia/live', [cityReply([])])).result.record, { decision: 'Manual review', observations: [] })
const duplicate = (await conversation('dbpedia/live', [cityReply([iri('Germany'), iri('Germany')])])).result.record
assert.equal(duplicate.observations.length, 1)
assert.equal(duplicate.decision, 'Dispatch available')
const unknown = (await conversation('dbpedia/live', [cityReply([iri('A')])])).result.record
assert.equal(unknown.decision, 'Manual review')
assert.deepEqual(unknown.observations[0].record.localFacts, [])
const france = (await conversation('dbpedia/live', [cityReply([iri('France')])])).result.record
assert.equal(france.decision, 'Manual review')
const liveDemo = demos['dbpedia/live.ebo']
const revised = {
  ...liveDemo,
  source: liveDemo.source.replace('dbr::Berlin', 'dbr::Paris').replace('parisHub status Maintenance', 'parisHub status Active'),
}
const revisedStart = await execute(revised)
const revisedRequest = JSON.parse(revisedStart.checkpoint).pending
const revisedEnd = await execute({
  ...revised, action: 'resume', checkpoint: revisedStart.checkpoint,
  request: revisedRequest.id, permit: revisedRequest.channel, value: JSON.stringify(cityReply([iri('France')])),
})
const revisedState = JSON.parse(revisedEnd.checkpoint)
assert.equal(revisedState.result.record.decision, 'Dispatch available')
assert.deepEqual(revisedState.result.record.observations[0].record.routes, [
  { record: { hub: { iri: 'urn:delivery:parisHub' }, proofVerified: true } },
])
const revisedReplay = await execute({ ...revised, action: 'replay', checkpoint: revisedEnd.checkpoint })
assert.deepEqual(JSON.parse(revisedReplay.checkpoint).result, revisedState.result)
assert.doesNotMatch(liveDemo.source, /SELECT|observe\(|parseJson|LIMIT/)
const other = await execute({
  ...liveDemo,
  source: liveDemo.source.replace('dbo::country', 'dbo::capital').replaceAll('?country', '?place'),
})
const compiled = JSON.parse(other.checkpoint).pending.payload
assert.match(compiled.select, /SELECT DISTINCT \?place WHERE .*ontology\/capital>/)
assert.equal(compiled.edge.variable, 'place')
const waiting = await execute(liveDemo)
const { pending } = JSON.parse(waiting.checkpoint)
for (const text of [
  'bad JSON',
  cityReply([{ type: 'literal', value: 'Germany' }]),
  cityReply([{ type: 'uri', value: 'bad IRI' }]),
  cityReply(Array(6).fill(iri('Extra'))),
]) {
  const bad = await execute({
    ...liveDemo, action: 'resume', checkpoint: waiting.checkpoint,
    request: pending.id, permit: pending.channel, value: JSON.stringify(text),
  })
  assert(bad.error && !bad.checkpoint)
}
console.log('DBpedia queries, empty and multiple results, invalid terms and row bounds checked')
