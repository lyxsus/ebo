import { readFileSync } from 'node:fs'
import assert from 'node:assert/strict'
import { runInNewContext } from 'node:vm'
import { createServer } from './lsp-adapter.mjs'
import { files, examples } from './catalog.mjs'

const send = await createServer(readFileSync('dist/ebo-lsp.wasm'))
let revision = 0
const edit = (source, path = 'test.ebo', project = files) =>
  send({ method: 'analyze', revision: ++revision, path, source, files: project })
const ask = (method, line = 0, character = 0) =>
  send({ revision, method, position: { line, character } })

const window = {}
runInNewContext(readFileSync('dist/lessons.js', 'utf8'), { window })
for (const [key, { source, path }] of Object.entries(window.lessons)) {
  assert.deepEqual(edit(source, path).diagnostics, [], key)
}
console.log(
  'No unexpected diagnostics in ' + Object.keys(window.lessons).length + ' guide examples',
)
const source = '# Count boxes\nboxes=7. y=boxes*2.'
assert.deepEqual(
  edit(source).hints.map((h) => h.label),
  [': Int', ': Int'],
)
assert.equal(ask('inlayHint').length, 2)
assert.match(ask('hover', 1, 12).contents.value, /Count boxes/)
const formatted = ask('formatting')[0].newText
assert.equal(formatted, '# Count boxes\nboxes = 7.\ny = boxes * 2.\n')
edit(formatted)
assert.deepEqual(ask('formatting'), [])
assert.equal(edit('x = .').diagnostics[0].code, 'S001')
assert.equal(ask('formatting'), null)
const bad = 's = "🌻". x: Int = false.'
const diag = edit(bad).diagnostics[0]
assert.equal(diag.code, 'T001')
assert.equal(diag.range.start.character, bad.indexOf('Int'))
assert.equal(edit('x: Int = 8.').hints.length, 0)
assert.deepEqual(ask('analyze').diagnostics, [])
const partial = 'm = src::"./queries/library.ebo".\nresult = m::'
edit(partial)
assert(ask('completion', 1, 12).some((c) => c.label === 'works'))
const project = { 'helper.ebo': '# Answer from a module\npub number = 42.' }
const client = 'h = src::helper.\nout = h::number.'
edit(client, 'main.ebo', project)
assert.match(ask('hover', 1, 10).contents.value, /Answer from a module/)
project['helper.ebo'] = 'pub number = false.'
edit(client, 'main.ebo', project)
assert.match(ask('hover', 1, 10).contents.value, /Bool/)
assert(edit(client, 'main.ebo', {}).diagnostics.some((d) => d.code === 'M001'))
assert.equal(edit('g = load("./not-open.ttl").').diagnostics.length, 0)
assert.deepEqual(edit('out = transpose(Float32[[1, 2]], 0, 1).').diagnostics, [])
assert.deepEqual(edit('out = transpose(m).').diagnostics, [])
assert(edit('out = transpose(m, 0).').diagnostics.some((d) => d.code === 'P001'))
for (const { source, path } of examples) {
  const report = edit(source, path)
  assert(Array.isArray(report.diagnostics), path)
  assert(Array.isArray(report.hints), path)
  if (path.startsWith('invalid/')) assert(report.diagnostics.length, path)
  else {
    if (path === 'queries/remote.ebo')
      assert.deepEqual(
        report.diagnostics.map((d) => d.code),
        ['M001'],
      )
    // A design sketch: it calls functions that Ebo does not have.
    else if (path === 'compiler/processes.ebo')
      assert(report.diagnostics.length && report.diagnostics.every((d) => d.code === 'M003'))
    else assert.deepEqual(report.diagnostics, [], path + ' has unexpected editor diagnostics')
    assert(Array.isArray(ask('formatting')), path)
  }
}
console.log(
  'Language server passed across ' +
    examples.length +
    ' documents, edits, imports and UTF-16 positions',
)
// A project import can be read and edited with the same origins as a run.
const projectFiles = {
  'app/package.ebo': files['scopes/package.ebo'],
  'app/lib.ebo': '# Read the meter\npub reading = 42. hidden = 6.',
}
const clientCode = 'source = project::lib.\nresult = source::reading.'
assert.deepEqual(edit(clientCode, 'app/main.ebo', projectFiles).diagnostics, [])
assert.match(ask('hover', 1, 19).contents.value, /Read the meter/)
assert(
  edit(clientCode.replace('reading', 'hidden'), 'app/main.ebo', projectFiles).diagnostics.length,
)
assert(
  edit(clientCode.replace('project::lib', 'src::"../outside.ebo"'), 'app/main.ebo', {
    ...projectFiles,
    'outside.ebo': 'pub reading = 99.',
  }).diagnostics.length,
)
console.log('Project navigation, privacy and root enforcement checked')
const peopleFiles = { ...projectFiles, 'app/people.ebo': 'bo: Researcher. hidden = 1.' }
const peopleCode = 'm = src::people.\nresult = m::'
edit(peopleCode, 'app/main.ebo', peopleFiles)
const members = ask('completion', 1, 12).map((entry) => entry.label)
assert(members.includes('bo') && members.includes('Researcher') && !members.includes('hidden'))
assert(edit(peopleCode + 'Reseacher.', 'app/main.ebo', peopleFiles).diagnostics.length)

const shapeFiles = {
  ...projectFiles,
  'app/people.ebo': '...std::rdf::prelude. shape Person { title: String }. bo: Person { title "Bo" }.',
}
const shapeClient = '...std::rdf::prelude. m = src::people. data = snapshot(m, shapes: schema(m)). p = view(m::Person, data[m::bo]).\nresult = p::'
edit(shapeClient, 'app/main.ebo', shapeFiles)
assert(ask('completion', 1, 12).some((entry) => entry.label === 'title'))
