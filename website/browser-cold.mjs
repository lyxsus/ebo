// After building dist, run node browser-cold.mjs [webkit|chromium].
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { createServer } from 'node:http'
import { setTimeout as delay } from 'node:timers/promises'
import { chromium, webkit } from 'playwright-core'

let cold = true
const modules = ['ebo.wasm', 'ebo-lsp.wasm']
const blocked = new Set()
const loads = new Set()
const server = createServer(async (req, res) => {
  const name = req.url.slice(1).split('?')[0]
  if (!/^[\w.-]+$/.test(name)) return res.writeHead(404).end()
  const type = name.split('.').pop()
  const mime = { js: 'text/javascript', css: 'text/css', html: 'text/html', wasm: 'application/wasm' }
  if (type === 'wasm') {
    loads.add(name)
    if (blocked.has(name)) return res.writeHead(503, { 'Cache-Control': 'no-store' }).end()
    if (cold) await delay(16000) // Exceed both old watchdogs before sending any WASM.
  }
  try {
    const bytes = readFileSync('dist/' + name)
    res.writeHead(200, { 'Content-Type': mime[type] || 'application/octet-stream', 'Cache-Control': 'no-store' })
    res.end(bytes)
  } catch {
    res.writeHead(404).end()
  }
})
const browser = process.argv[2] === 'webkit'
  ? await webkit.launch({ executablePath: process.env.WEBKIT_EXECUTABLE_PATH })
  : await chromium.launch({ channel: 'chrome', chromiumSandbox: true })
try {
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve))
  const p = await browser.newPage()
  const errors = []
  p.on('pageerror', (err) => errors.push(err.message))
  p.setDefaultTimeout(60000) // WebKit may serialize the two delayed responses.
  await p.goto('http://127.0.0.1:' + server.address().port + '/dbpedia.html')
  await p.locator('a[href="playground.html#lesson/dbpedia/1"]').click()
  const check = async (hub = 'berlinHub') => {
    await p.waitForFunction(() => document.querySelector('#result')?.textContent === 'Evaluated' &&
      document.querySelector('#source .language-status')?.textContent === 'No issues')
    assert.equal(await p.inputValue('#mode'), 'checked')
    assert.equal(await p.inputValue('#host'), 'none')
    assert.equal(await p.inputValue('#select'), 'result')
    const text = await p.textContent('#inspect')
    assert(text.includes('urn:delivery:' + hub))
    assert(text.includes('http://dbpedia.org/resource/Germany'))
  }
  await check()
  assert.deepEqual(loads, new Set(modules))
  console.log('Both WASM downloads delayed 16 seconds, lesson and diagnostics passed')
  cold = false
  loads.clear()
  await p.click('#run')
  await check()
  assert.deepEqual(loads, new Set(['ebo.wasm']))

  // A reload alone could hide a stuck worker or lost edits. Retry in place
  // after failing either download separately and both together.
  for (const failures of [['ebo.wasm'], ['ebo-lsp.wasm'], modules]) {
    for (const name of failures) blocked.add(name)
    loads.clear()
    await p.reload()
    await p.waitForFunction(([runtime, tools]) => {
      const status = document.querySelector('#source .language-status')?.textContent
      const result = document.querySelector('#result')?.textContent
      return (runtime ? result === 'Couldn’t run' && document.querySelector('#meta').textContent.includes('503')
        : result === 'Evaluated') && (tools ? status?.includes('503') : status === 'No issues')
    }, modules.map((name) => blocked.has(name)))
    assert.deepEqual(loads, new Set(modules))
    assert.match(await p.textContent('#run'), /Run/)
    if (blocked.has('ebo.wasm')) assert.equal(await p.textContent('#inspect'), '')
    else assert.match(await p.textContent('#inspect'), /urn:delivery:berlinHub/)

    const editor = p.locator('#source .cm-content')
    const original = await p.evaluate(() => window.lessons['dbpedia/1'].source)
    await editor.focus()
    await editor.press('ControlOrMeta+a')
    await p.keyboard.insertText(original.replaceAll('berlinHub', 'retryHub'))
    assert.equal(await p.textContent('#result'), 'Edited · run again')
    assert.match(await editor.textContent(), /retryHub/)
    // The edit starts a new language request, even during the outage.
    if (blocked.has('ebo-lsp.wasm'))
      await p.locator('#source .language-status').filter({ hasText: '503' }).waitFor()
    loads.clear()
    blocked.clear()
    await editor.press('End')
    await p.keyboard.insertText(' ')
    await p.click('#run')
    await check('retryHub')
    assert.doesNotMatch(await p.textContent('#inspect'), /urn:delivery:berlinHub/)
    assert.deepEqual(loads, new Set(failures.includes('ebo-lsp.wasm') ? modules : ['ebo.wasm']))
    console.log('503 and same-page retry with edited source passed:', failures.join(', '))
  }
  await p.reload()
  await check()
  assert.deepEqual(errors, [])
  console.log('Offline DBpedia lesson, repeat and reload recovery passed')
} finally {
  server.close()
  await browser.close()
}
