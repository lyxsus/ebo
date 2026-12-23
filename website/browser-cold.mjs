// After building dist, run node browser-cold.mjs [webkit|chromium].
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { createServer } from 'node:http'
import { setTimeout as delay } from 'node:timers/promises'
import { chromium, webkit } from 'playwright-core'

let mode = 'cold'
const loads = new Set()
const server = createServer(async (req, res) => {
  const name = req.url.slice(1).split('?')[0]
  if (!/^[\w.-]+$/.test(name)) return res.writeHead(404).end()
  const type = name.split('.').pop()
  const mime = { js: 'text/javascript', css: 'text/css', html: 'text/html', wasm: 'application/wasm' }
  if (type === 'wasm') {
    if (mode === 'error') return res.writeHead(503).end()
    if (mode === 'cold') {
      loads.add(name)
      await delay(16000) // Exceed both old watchdogs before sending any WASM.
    }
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
  p.setDefaultTimeout(60000) // WebKit may serialize the two delayed responses.
  await p.goto('http://127.0.0.1:' + server.address().port + '/dbpedia.html')
  await p.locator('a[href="playground.html#lesson/dbpedia/1"]').click()
  const check = async () => {
    await p.waitForFunction(() => document.querySelector('#inspect')?.textContent.includes('Germany') &&
      document.querySelector('.language-status')?.textContent === 'No issues')
    assert.equal(await p.inputValue('#mode'), 'checked')
    assert.equal(await p.inputValue('#host'), 'none')
    assert.equal(await p.inputValue('#select'), 'result')
    assert.match(await p.textContent('#inspect'), /urn:delivery:berlinHub/)
    assert.match(await p.textContent('#inspect'), /http:\/\/dbpedia.org\/resource\/Germany/)
  }
  await check()
  assert.deepEqual(loads, new Set(['ebo.wasm', 'ebo-lsp.wasm']))
  mode = 'warm'
  await p.click('#run')
  await check()
  mode = 'error'
  await p.reload()
  await p.waitForFunction(() => document.querySelector('#meta')?.textContent.includes('503') &&
    document.querySelector('.language-status')?.textContent.includes('503'))
  const editor = p.locator('.cm-content').first()
  await editor.click()
  await p.keyboard.insertText('manualEdit')
  assert.match(await editor.textContent(), /manualEdit/)
  mode = 'warm'
  await p.reload()
  await check()
  console.log('DBpedia cold load, repeat, 503 and recovery passed')
} finally {
  server.close()
  await browser.close()
}
