import { version } from './assets.mjs'
import { builtins } from './builtins.mjs'
import { find } from './search.mjs'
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
  ['CPU model', 'playground.html#models'],
  ['Scorer + gradients', 'playground.html#models'],
  ['Live ranker', 'playground.html#models'],
  ['Playground settings', 'playground.html#settings-help'],
  ['KV cache', 'transformers.html#what-goes-in-the-kv-cache'],
  ['float32()', 'functions.html#fn-float32'],
  ['Float32()', 'functions.html#fn-Float32'],
]) {
  assert.equal(find(w.pages, query)[0]?.url, target, query)
  const [page, anchor] = target.split('#')
  assert(read(page).includes('id="' + anchor + '"'), query)
}
console.log(html.length + ' pages, ' + links + ' local references checked')

for (const name of Object.keys(scenes))
  assert(read('visuals.html').includes('data-scene="' + name + '"'))
const api = Object.entries(builtins()).filter(([, v]) => v.group)
for (const [k, v] of api) {
  assert(read('functions.html').includes('id="fn-' + k + '"'), k)
  assert.equal(find(w.pages, k)[0]?.url, 'functions.html#fn-' + k, k)
  if (k !== 'binaryResource') assert(demos[v.demo], k)
}
console.log(api.length + ' function and language form entries checked')
let inline = 0
for (const page of html) {
  const content = read(page)
  for (const [, key, encoded] of content.matchAll(
    /data-lesson="([^"]+)" data-program="([^"]+)"/g,
  )) {
    const args = JSON.parse(decodeURIComponent(encoded))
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
  const r = await execute({ ...sample, data: key === 'review' ? files['review.ttl'] : null })
  if (expectedError(key)) {
    assert(r.error, key)
    bad++
  } else {
    assert(!r.trap && !r.error, key + ': ' + (r.trap || r.error))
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
      source: sample.source + '\nlastRow = logits[length(tokens) - 1].',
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
for (const patch of [{}, {
  payload: Array.from({ length: 16 }, (_, i) => 100 + i),
  events: [3, 2, 1, 0, 3],
}, { state: [3, 2], events: [1, 3, 2] }]) {
  const input = { ...JSON.parse(demos.skill.source), ...patch }
  assert.deepEqual(transferReplay(table, input), (await replay(patch)).json.reference.steps)
}
table[0][1][0] ^= 1
assert.equal(check(table), 0)
