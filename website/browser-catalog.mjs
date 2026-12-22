// After building dist, run node browser-catalog.mjs [webkit|chromium].
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { createServer } from 'node:http'
import { chromium, webkit } from 'playwright-core'

const mime = {
  js: 'text/javascript', css: 'text/css', html: 'text/html', wasm: 'application/wasm',
  svg: 'image/svg+xml', woff2: 'font/woff2',
}
const server = createServer((req, res) => {
  const name = req.url.slice(1).split('?')[0]
  if (!/^[\w.-]+$/.test(name)) return res.writeHead(404).end()
  try {
    const bytes = readFileSync('dist/' + name)
    res.writeHead(200, { 'Content-Type': mime[name.split('.').pop()] || 'application/octet-stream' })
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
  const base = process.argv[3] || 'http://127.0.0.1:' + server.address().port + '/'
  const p = await browser.newPage({ viewport: { width: 1536, height: 850 } })
  if (process.argv[3]) p.setDefaultTimeout(145000)
  const errors = []
  p.on('pageerror', (err) => errors.push(err.message))
  const search = p.locator('#example-search')
  const toggle = p.locator('#example-toggle')
  const item = (id) => p.locator(`#example [data-example-id="${id}"]`)
  const selected = async (id) => {
    assert.equal(await p.getAttribute('#example', 'data-active'), id)
    assert.equal(await p.locator('#example [aria-current="true"]').count(), 1)
    assert.equal(await item(id).getAttribute('aria-current'), 'true')
  }
  const focused = (id) => p.waitForFunction((id) => document.activeElement.id === id, id)
  await p.goto(base + 'dbpedia.html')
  await p.click('a[href="playground.html#lesson/dbpedia/1"]')
  await p.waitForFunction(() => document.querySelector('#inspect')?.textContent.includes('Germany'))
  await selected('lesson/dbpedia/1')
  assert(await search.isVisible())
  assert(await toggle.isHidden())
  assert.equal(await p.locator('#example select').count(), 0)
  const keys = await p.evaluate(() => Object.keys(window.catalog.demos))
  const buttons = await p.locator('#example [data-example-id]').evaluateAll((els) =>
    els.map((el) => el.dataset.exampleId),
  )
  assert.deepEqual(buttons.sort(), [...keys, 'lesson/dbpedia/1'].sort())
  const list = p.locator('#example-list')
  const before = await p.evaluate(() => scrollY)
  assert(await list.evaluate((el) => {
    el.scrollTop = 0
    el.scrollTop = 200
    return el.scrollTop > 0
  }))
  assert.equal(await p.evaluate(() => scrollY), before)
  const scalar = item('scalar')
  const group = scalar.locator('xpath=ancestor::details[1]')
  if (!(await group.evaluate((el) => el.open))) await group.locator('summary').click()
  assert(await scalar.isVisible())
  await group.locator('summary').click()
  assert(await scalar.isHidden())
  await search.fill('Inference and validation')
  assert(await p.locator('#example [data-example-id]:visible').count() > 1)
  assert(await scalar.isHidden())
  await search.fill('no-such-example-99999')
  assert.equal(await p.locator('#example [data-example-id]:visible').count(), 0)
  await search.fill('Can you trust the answer 42')
  assert(await scalar.isVisible())
  await search.press('Escape')
  assert.equal(await search.inputValue(), '')
  assert(await scalar.isHidden())
  await search.fill('Can you trust the answer 42')
  await search.press('ArrowDown')
  await p.keyboard.press('ArrowDown')
  assert(await scalar.evaluate((el) => document.activeElement === el))
  await search.press('Enter')
  await p.waitForFunction(() => document.querySelector('#result').textContent === 'true')
  await selected('scalar')
  await p.click('#run')
  await p.waitForFunction(() => document.querySelector('#meta').textContent.includes('31 proof'))
  assert.equal(new URL(p.url()).hash, '#scalar')
  await p.locator('#source .cm-content').click()
  await p.keyboard.insertText('edited')
  await scalar.click()
  assert.match(await p.textContent('#source .cm-content'), /edited/)
  await p.goto(base + 'playground.html#queries/shortlist.ebo')
  await p.reload()
  await item('queries/shortlist.ebo').waitFor()
  await selected('queries/shortlist.ebo')

  await p.click('#theme')
  await p.setViewportSize({ width: 390, height: 844 })
  await toggle.click()
  await focused('example-search')
  await search.fill('Can you trust the answer 42')
  await search.press('Escape')
  assert.equal(await search.inputValue(), '')
  assert(await search.isVisible())
  await search.press('Escape')
  await focused('example-toggle')
  assert(await search.isHidden())
  await toggle.click()
  await p.click('#example-close')
  await focused('example-toggle')
  await toggle.click()
  await search.fill('Can you trust the answer 42')
  await scalar.click()
  await search.waitFor({ state: 'hidden' })
  await selected('scalar')
  await p.waitForFunction(() => document.querySelector('#result').textContent === 'true')
  assert(await p.evaluate(() => document.documentElement.scrollWidth <= innerWidth))
  await toggle.click()
  await p.setViewportSize({ width: 1280, height: 800 })
  await p.waitForFunction(() => !document.querySelector('#example-drawer').open)
  await selected('scalar')
  assert(await search.isVisible())
  assert.deepEqual(errors, [])
  console.log('Catalog search, grouping, deep links, selection, execution and mobile focus passed')
} finally {
  server.close()
  await browser.close()
}
