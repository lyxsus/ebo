import './build.mjs'
import { files, demos } from './catalog.mjs'
import { execute } from './probe.mjs'
import { readFileSync, readdirSync, existsSync } from 'node:fs'
import assert from 'node:assert/strict'
import { runInNewContext } from 'node:vm'

const read = (f) => readFileSync('dist/' + f, 'utf8')
const html = readdirSync('dist').filter((f) => f.endsWith('.html'))
let links = 0
for (const page of html) {
  const body = read(page)
  assert.match(body, /<h1[ >]/, page)
  for (const [, url] of body.matchAll(/(?:href|src)="([^"]+)"/g)) {
    if (/^(https?:|mailto:)/.test(url)) continue
    const [file, hash] = url.split('#')
    assert(existsSync('dist/' + (file || page)), page + ' ' + url)
    if (file === 'playground.html' && hash) assert(Object.hasOwn(demos, hash), url)
    else if (hash) assert(read(file || page).includes('id="' + hash + '"'), page + ' ' + url)
    links++
  }
}
const w = {}
runInNewContext(read('search.js'), { window: w })
assert.equal(w.pages.length, html.length - 2)
for (const [k] of w.pages) assert(html.includes(k + '.html'))
console.log(html.length + ' pages, ' + links + ' local references checked')

const elements = new Map()
const el = (key) => {
  if (!elements.has(key))
    elements.set(key, {
      value: '',
      click() {
        this.onclick()
      },
      replaceChildren(...nodes) {
        this.children = nodes
      },
    })
  return elements.get(key)
}
const toggles = [
  ...read('index.html')
    .split('<pre')[1]
    .split('</pre>')[0]
    .matchAll(/<button>(\w+)<\/button>/g),
].map(([, textContent]) => ({ textContent }))
const document = {
  documentElement: { dataset: {} },
  querySelector: (s) => (s === '#menu' ? null : el(s)),
  querySelectorAll: () => toggles,
  createElement: () => ({}),
  addEventListener() {},
}
runInNewContext(read('app.js'), {
  document,
  window: w,
  localStorage: { getItem: () => null },
  matchMedia: () => ({ matches: false }),
})
assert.equal(el('output').textContent, '6 triples')
for (const t of toggles) t.onclick()
assert.equal(el('output').textContent, '0 triples')
toggles[0].onclick()
assert.equal(el('output').textContent, '1 triple')
el('#reset').onclick()
assert.equal(el('output').textContent, '6 triples')
el('input').value = 'subclass'
el('input').oninput()
assert(el('#hits').children.some((r) => r.href === 'intro.html'))
console.log('Diagram toggles, reset and guide search passed in a simulated DOM')

let inline = 0
for (const page of html) {
  const content = read(page)
  for (const [, encoded] of content.matchAll(/data-program="([^"]+)"/g)) {
    const args = JSON.parse(decodeURIComponent(encoded))
    const result = await execute(args)
    assert(result.summary, page + ': ' + JSON.stringify(result).slice(0, 350))
    inline++
  }
}
assert(inline >= 45)
console.log(inline + ' rendered Ebo blocks evaluated in WASM')
let good = 0,
  bad = 0
for (const [key, sample] of Object.entries(demos)) {
  const r = await execute({ ...sample, data: key === 'review' ? files['review.ttl'] : null })
  if (key === 'invalid' || /^(invalid\/|queries\/remote|compiler\/processes)/.test(key)) {
    assert(r.error, key)
    bad++
  } else {
    assert(!r.trap && !r.error, key + ': ' + (r.trap || r.error))
    good++
  }
}

console.log(good + ' catalog successes and ' + bad + ' expected diagnostics')
