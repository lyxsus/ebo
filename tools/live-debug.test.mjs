import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { runInNewContext } from 'node:vm'

const shell = readFileSync(new URL('live-debug.html', import.meta.url), 'utf8')
const snapshot = { name: 'Example', cases: [{ name: 'Test', cells: [], phase: 'complete', result: 17 }] }
const exported = shell.replace('/*DATA*/ null', JSON.stringify(snapshot))

function open(source, protocol = 'file:') {
  const elements = {}
  const getElementById = (id) => (elements[id] ??= {})
  const calls = []
  runInNewContext(source.split('<script>')[1].split('</script>')[0], {
    location: { protocol, pathname: '/viewer', hash: '#test' },
    history: { replaceState: (_a, _b, path) => calls.push(path) },
    document: { getElementById, querySelectorAll: () => [] },
    fetch: async (path, options) => {
      calls.push([path, options.headers.Authorization])
      return { ok: true, json: async () => snapshot }
    },
    setTimeout: () => calls.push('poll'),
  })
  return { elements, calls }
}
test('local viewer does not rewrite file URLs or fetch and can import JSON or replay HTML as data', async () => {
  const { elements, calls } = open(shell)
  assert.equal(elements.offline.hidden, false)
  const choose = (text) => elements.replay.onchange({ target: { files: [{ text: async () => text }] } })
  await choose(shell)
  assert.match(elements.note.textContent, /Could not read/)
  await choose(exported + '<script>throw Error()</script>')
  assert.equal(elements.title.textContent, 'Example')
  assert.match(elements.detail.innerHTML, /17/)
  await choose(JSON.stringify({ ...snapshot, name: 'Other', cases: [{ ...snapshot.cases[0], feedbackCount: 2 }] }))
  assert.equal(elements.title.textContent, 'Other')
  assert.match(elements.detail.innerHTML, /Outcome feedback · 2 records/)
  assert.deepEqual(calls, [])
})
test('self-contained exports render offline and the served viewer retains authenticated polling', async () => {
  const file = open(exported)
  assert.equal(file.elements.mode.textContent, 'REPLAY')
  assert.deepEqual(file.calls, [])
  const server = open(shell, 'http:')
  await new Promise((resolve) => setImmediate(resolve))
  assert.deepEqual(server.calls, ['/viewer', ['/snapshot', 'Bearer test'], 'poll'])
  assert.equal(server.elements.title.textContent, 'Example')
})
