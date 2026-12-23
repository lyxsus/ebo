// After building dist, run node browser-dbpedia.mjs [webkit|chromium].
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
  p.setDefaultTimeout(145000)
  const requests = [], errors = []
  const endpoint = 'https://dbpedia.org/sparql'
  const remote = (url) => new URL(url).hostname === 'dbpedia.org'
  p.on('request', (req) => { if (remote(req.url())) requests.push(req) })
  p.on('pageerror', (err) => errors.push(err.message))
  const query = (city) =>
    `SELECT DISTINCT ?country WHERE { <http://dbpedia.org/resource/${city}> <http://dbpedia.org/ontology/country> ?country .  } LIMIT 5`
  const fetchButton = p.locator('#dbpedia-fetch')
  const result = p.locator('#dbpedia-result')
  const ready = async (city, count) => {
    await fetchButton.waitFor()
    await p.waitForFunction((q) => document.querySelector('#dbpedia-query')?.textContent.trim() === q, query(city))
    assert.equal(requests.length, count)
  }
  const live = async (city, country, count) => {
    await ready(city, count)
    const [response] = await Promise.all([
      p.waitForResponse((r) => remote(r.url())),
      fetchButton.click(),
    ])
    assert.equal(response.status(), 200)
    const request = requests[count]
    assert.equal(request.method(), 'GET')
    const headers = await request.allHeaders()
    assert(!headers.cookie && !headers.authorization && !headers.referer)
    const url = new URL(request.url())
    assert.equal(url.origin + url.pathname, endpoint)
    assert.equal(url.searchParams.get('query'), query(city))
    assert.equal(url.searchParams.get('format'), 'application/sparql-results+json')
    const rows = (await response.json()).results.bindings
    assert(rows.length > 0 && rows.length <= 5)
    assert(rows.some((row) => row.country.value === 'http://dbpedia.org/resource/' + country))
    await result.filter({ hasText: country }).waitFor()
    const text = await result.innerText()
    assert(text.includes('Observed country: ' + 'http://dbpedia.org/resource/' + country))
    assert(text.includes(country === 'Germany' ? 'Dispatch available' : 'Manual review'))
    assert(text.includes(country === 'Germany' ? 'local proof verified: true' : 'urn:delivery:Maintenance'))
    assert((await p.innerText('#dbpedia-live')).includes(endpoint))
    assert.equal(requests.length, count + 1)
    console.log(city, rows.map((row) => row.country.value))
  }

  await p.goto(base + 'dbpedia.html')
  assert.equal(requests.length, 0)
  await p.locator('a[href="playground.html#dbpedia/live.ebo"]').first().click()
  await live('Berlin', 'Germany', 0)
  await p.getByText('Replay checkpoint', { exact: true }).click()
  await p.waitForFunction(() => document.querySelector('#result').textContent === 'Replay verified')
  assert.equal(requests.length, 1)
  await p.click('#walk-toggle')
  await p.click('#apply-edit')
  await live('Paris', 'France', 1)

  await p.route(endpoint + '?**', (route) => route.abort('failed'))
  await p.click('#run')
  await ready('Paris', 2)
  await fetchButton.click()
  await p.locator('#dbpedia-error').waitFor()
  assert.equal(requests.length, 3)
  assert(await fetchButton.isEnabled())
  assert(await result.isHidden() || !(await result.innerText()).includes('France'))
  // Simulated transport limits, kept distinct from the two real queries.
  await p.route(endpoint + '?**', (route) => route.fulfill({
    status: 200,
    contentType: 'application/sparql-results+json',
    headers: { 'access-control-allow-origin': '*' },
    body: ' '.repeat(32769),
  }))
  await fetchButton.click()
  await p.locator('#dbpedia-error').filter({ hasText: '32 KiB' }).waitFor()
  assert.equal(requests.length, 4)
  const editor = p.locator('#source .cm-content')
  const original = await p.evaluate(() => window.catalog.demos['dbpedia/live.ebo'].source)
  await editor.focus()
  await editor.press('ControlOrMeta+a')
  await p.keyboard.insertText(original.replace('dbo::country', 'dbo::capital'))
  await p.click('#run')
  await p.waitForFunction(() => document.querySelector('#result').textContent === 'Request blocked')
  assert.equal(await fetchButton.count(), 0)
  assert.equal(requests.length, 4)
  assert.deepEqual(errors, [])
  console.log('Live DBpedia queries, replay and blocked delivery passed', base)
} finally {
  server.close()
  await browser.close()
}
