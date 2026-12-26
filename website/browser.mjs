import { checkVisuals } from './browser-viz.mjs'
import { files } from './catalog.mjs'
import { checkEditor } from './browser-tools.mjs'
import { chromium } from 'playwright-core'
import { strict as assert } from 'node:assert'
import { createServer } from 'node:http'
import { readFileSync } from 'node:fs'
const server = createServer((req, res) => {
  const f = req.url.split('?')[0].slice(1) || 'index.html'
  if (!/^(?:[\w.-]+|(?:programs|shop)\/[a-z-]+\.ebo)$/.test(f)) {
    res.writeHead(404).end()
    return
  }
  try {
    const bytes = readFileSync('dist/' + f)
    res.setHeader(
      'Content-Type',
      {
        js: 'text/javascript',
        html: 'text/html',
        css: 'text/css',
        wasm: 'application/wasm',
        svg: 'image/svg+xml',
        woff2: 'font/woff2',
      }[f.split('.').pop()] || 'text/plain',
    )
    res.end(bytes)
  } catch {
    res.writeHead(404).end()
  }
})
await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve))
const args = process.argv.slice(2)
const sweep = process.env.SWEEP || args.includes('--sweep')
const base = args.find((arg) => arg !== '--sweep') || 'http://127.0.0.1:' + server.address().port + '/'
const browser = await chromium.launch({ channel: 'chrome', headless: true, chromiumSandbox: true })
try {
  const p = await browser.newPage()
  const chooseExample = async (id) => {
    const toggle = p.locator('#example-toggle')
    if (await toggle.isVisible()) await toggle.click()
    await p.fill('#example-search', '')
    const item = p.locator(`#example [data-example-id="${id}"]`)
    const group = item.locator('xpath=ancestor::details[1]')
    if (await group.count() && !(await group.evaluate((el) => el.open))) {
      await group.locator('summary').click()
    }
    await item.click()
    assert.equal(await p.getAttribute('#example', 'data-active'), id)
  }
  const requests = new Map()
  p.on('request', (req) => {
    const url = new URL(req.url())
    if (url.href.startsWith(base)) requests.set(url.pathname.split('/').pop(), url.search)
  })
  const pageErrors = []
  p.on('pageerror', (e) => {
    console.error('Page error', p.url(), e)
    pageErrors.push(`${p.url()} ${e.stack || e.message}`)
  })
  p.on('console', (m) => {
    if (m.type() === 'error') console.log(m.text())
  })
  const result = async (expected) => {
    await p.waitForFunction(() => document.querySelector('#result').textContent !== 'Running…')
    console.log(await p.locator('#result').innerText(), await p.locator('#meta').innerText())
    assert.equal(await p.locator('#result').innerText(), expected)
  }
  await p.goto(base)
  assert.equal(await p.innerText('#price'), '$83.50')
  await p.locator('#reserved').press('ArrowRight')
  assert.equal(await p.innerText('#price'), '$93.00')
  assert.equal(await p.innerText('#balance'), 'Over budget')
  await p.getByText('Read the program →', { exact: true }).click()
  await p.waitForURL('**/programs.html#restock-the-pantry')
  assert.equal(await p.locator('a.source-file').count(), 7)
  const [download] = await Promise.all([
    p.waitForEvent('download'),
    p.locator('a[download][href="programs/invoice.ebo"]').click(),
  ])
  assert.equal(readFileSync(await download.path(), 'utf8'), files['programs/invoice.ebo'])
  const confirm = p.locator('[data-lesson="programs/7"]')
  await confirm.locator('[data-run]').click()
  await confirm.locator('#observation').waitFor()
  assert.equal(await confirm.locator('#observation').inputValue(), '12')
  await confirm.locator('.go').click()
  await confirm.locator('code').filter({ hasText: /2475/ }).waitFor()
  await confirm.locator('.go').click()
  await confirm.locator('.inline-session strong').waitFor()
  assert.match(await confirm.locator('.inline-session strong').innerText(), /2475/)
  await confirm.locator('[data-checkpoint="2"]').click()
  await confirm.locator('#observation').fill('false')
  await confirm.locator('.go').click()
  await confirm.locator('[data-checkpoint="4"]').waitFor()
  assert.match(await confirm.locator('.inline-session strong').innerText(), /"cents":0/)
  await p.goto(base + 'playground.html#transformers/qwen3-affine.ebo')
  await p.waitForSelector('.prediction')
  assert.equal(await p.inputValue('#file'), 'transformers/qwen3-affine.json')
  assert.match(await p.innerText('#inspect .prediction'), /ID 3/)
  console.log('Order preview, exact download, interactive confirmation and affine Q4 passed')
  await checkVisuals(p, base)
  await p.goto(base + 'examples.html')
  await p.click('#find')
  const search = p.locator('#search input')
  for (const [term, anchor] of [
    ['Float32', 'functions.html#fn-Float32'],
    ['toFloat32()', 'functions.html#fn-toFloat32'],
    ['KV cache', 'transformers.html#what-goes-in-the-kv-cache'],
    ['CPU model', 'playground.html#models'],
  ]) {
    await search.fill(term)
    await p.locator('#hits a').first().waitFor()
    assert.equal(await p.locator('#hits a').first().getAttribute('href'), anchor)
  }
  await search.press('Enter')
  await p.waitForURL('**/playground.html#models')
  await p.locator('#models').waitFor()
  await p.goto(base + 'examples.html')
  const examples = p.locator('[data-filter] input')
  await examples.fill('framePullback')
  assert(await p.locator('#example-neural-messages-ebo').isVisible())
  await p.locator('#example-neural-messages-ebo a').click()
  await result('Evaluated')
  await p.click('#walk-toggle')
  assert.match(await p.innerText('#walk-edit'), /zero sensitivities/)
  await p.goto(base + 'functions.html')
  const filter = p.locator('[data-filter] input')
  await filter.fill('snapshot')
  assert(await p.locator('#fn-snapshot').isVisible())
  assert(!(await p.locator('#fn-exp').isVisible()))
  await filter.fill('')
  await p.locator('[data-filter] select').selectOption('std::text')
  assert(await p.locator('#module-text #fn-replace').isVisible())
  assert(!(await p.locator('#module-rdf').isVisible()))
  await p.locator('[data-filter] select').selectOption('')
  await p.locator('#fn-snapshot a[href="playground.html#call/snapshot"]').click()
  await p.waitForFunction(() => document.querySelector('#result')?.textContent === 'Evaluated')
  assert.match(await p.innerText('#hint'), /fixed view/)
  assert.match(await p.innerText('#inspect'), /7 rows/)
  console.log('Filtered function lookup and example transfer passed')

  for (const name of ['subscribe', 'start']) {
    await p.goto(base + 'playground.html#call/' + name)
    await p.locator(`#example[data-active="call/${name}"]`).waitFor({ state: 'attached' })
    await result('Evaluated')
    assert.match(await p.innerText('#inspect'), /total = 2/)
  }
  if (await p.locator('#apply-edit').isHidden()) await p.click('#walk-toggle')
  await p.click('#apply-edit')
  await result('Evaluated')
  assert.match(await p.innerText('#inspect'), /total = 3/)
  await p.click('#walk-toggle')
  console.log('Subscription reference links and handler preview passed')

  await p.goto(base + 'playground.html')
  await p.locator('#example[data-active="review"]').waitFor({ state: 'attached' })
  await result('7 answers')
  assert.match(await p.locator('#meta').innerText(), /9 witnesses · 2/)
  await p.click('#walk-toggle')
  assert.match(await p.innerText('#walk-read'), /reviewer/)
  await p.click('#apply-edit')
  await result('7 answers')
  assert.match(await p.innerText('#meta'), /8 witnesses · 1/)
  assert.equal(await p.inputValue('#file'), 'review.ttl')
  assert(await p.locator('#fixture[open]').isVisible())
  await p.click('#restore')
  await result('7 answers')
  await p.locator('#fixture summary').click()
  const ttl = p.locator('#data .cm-content')
  const setEditor = async (editor, text) => {
    await editor.focus()
    await editor.press(process.platform === 'darwin' ? 'Meta+a' : 'Control+a')
    await p.keyboard.insertText(text)
  }
  await setEditor(
    ttl,
    (await ttl.innerText()).replace(
      ':b1 :author :bo ; :topic :graphs, :logic',
      ':b1 :author :bo ; :topic :graphs',
    ),
  )
  await p.locator('#run').click()
  await result('7 answers')
  assert.match(await p.locator('#meta').innerText(), /8 witnesses · 1/)
  await setEditor(
    ttl,
    (await ttl.innerText()).replace(':b1 :author :bo ; :topic :graphs .', ':b1 :author :bo .'),
  )
  await p.locator('#run').click()
  await result('6 answers')
  assert.match(await p.locator('#meta').innerText(), /7 witnesses · 0/)
  await p.click('#restore')
  await result('7 answers')
  assert.match(await p.locator('#meta').innerText(), /9 witnesses · 2/)
  await chooseExample('scalar')
  await result('true')
  assert.match(await p.locator('#meta').innerText(), /31 proof/)
  await setEditor(p.locator('#source .cm-content'), 'x = 9. x * x.')
  await p.click('#run')
  await result('81')
  assert(await p.isDisabled('#apply-edit'))
  await chooseExample('invalid')
  await result('Couldn’t run')
  assert.match(await p.locator('#meta').innerText(), /ExpectedInt|integer|type/i)
  assert(await p.locator('#diagnostic-label').isVisible())
  await p.click('#apply-edit')
  await result('7')
  await chooseExample('skill')
  await p.waitForSelector('#transfer:not([hidden])')
  await p.waitForFunction(() =>
    document.querySelector('#transfer output').textContent.includes('24/24'),
  )
  await p.click('[data-new]')
  await p.waitForFunction(() =>
    document.querySelector('#transfer output').textContent.includes('5/5'),
  )
  await p.click('[data-break]')
  assert.match(await p.innerText('#transfer output'), /Rejected at row 0/)
  await p.click('[data-reset]')
  await result('Replay verified')
  assert.match(await p.innerText('#meta'), /24 events · direct dispatch · 544/)
  assert.match(await p.innerText('#inspect'), /Final state \[0, 3\]/)
  assert(await p.locator('#fixture').isHidden())
  await p.click('#apply-edit')
  await result('Replay verified')
  assert.match(await p.innerText('#meta'), /sequential dispatch · 32/)
  await p.click('#restore')
  await result('Replay verified')
  assert.match(await p.innerText('#meta'), /direct dispatch/)
  await p.click('#walk-toggle')
  await chooseExample('queries/shortlist.ebo')
  await result('Evaluated')
  assert.match(await p.innerText('#inspect'), /2 rows/)
  assert.match(await p.innerText('#host-note'), /No model/)
  await p.click('a[href="playground.html#settings-help"]')
  await p.waitForSelector('#settings-help')
  assert.equal(await p.getAttribute('#example', 'data-active'), 'queries/shortlist.ebo')
  await p.click('a[href="playground.html#ui/live.ebo"]')
  await p.waitForFunction(() => document.querySelector('#host').value === 'rank')
  await result('Evaluated')
  assert.equal(await p.inputValue('#host'), 'rank')
  assert.match(await p.innerText('#host-note'), /eligib/)
  await chooseExample('neural/fit.ebo')
  assert.match(await p.innerText('#host-note'), /weights/)

  await result('Evaluated')
  assert.match(await p.innerText('#inspect'), /losses/)
  for (const name of ['gpt2', 'qwen3']) {
    await chooseExample('transformers/' + name + '.ebo')
    await result('Evaluated')
    assert.equal(await p.inputValue('#host'), name)
    assert.equal(await p.inputValue('#file'), 'transformers/' + name + '.json')
    await p.locator('#source .language-bar').getByText('No issues').waitFor({ timeout: 6000 })
    assert.equal(await p.locator('#source .cm-lintRange-error').count(), 0)
    assert.match(await p.innerText('#inspect'), /logits/)
    assert.equal(await p.innerText('#meta'), '1 binding · 0 observations · 1 module')
    const scores = p.locator('#inspect .token-scores')
    const winner = name === 'gpt2' ? '0' : '3'
    assert.equal(await scores.locator('.winner th').innerText(), winner)
    assert.equal(await scores.locator('.prediction').innerText(), 'After [0, 1, 2] → ID ' + winner)
    assert.equal(await scores.locator('tbody tr').count(), 4)
    const full = await scores.locator('tbody').innerText()
    const stages = p.locator('#stages')
    for (const stage of ['embedded', 'stack', 'hidden']) {
      await stages.getByText(stage, { exact: true }).click()
      await result('Evaluated')
      assert.equal(await p.inputValue('#select'), stage)
      assert.match(await scores.locator('.prediction').innerText(), /Input ID 2 at position 3/)
      assert.equal(await scores.locator('.signed').count(), 4)
      assert.equal(await scores.locator('.winner').count(), 0)
      if (stage === 'hidden') {
        const viewport = p.viewportSize()
        await p.setViewportSize({ width: 320, height: 720 })
        assert(
          await scores.evaluate(
            (box) =>
              box.scrollWidth <= box.clientWidth &&
              [...box.querySelectorAll('th, td')].every(
                (cell) => cell.clientHeight < 2 * parseFloat(getComputedStyle(cell).lineHeight),
              ),
          ),
        )
        await p.setViewportSize(viewport)
      }
    }
    await stages.getByText('logits', { exact: true }).click()
    await result('Evaluated')
    assert.equal(await scores.locator('tbody').innerText(), full)
    await scores.getByRole('button', { name: 'Position 1, input ID 0' }).click()
    assert.match(await scores.locator('.prediction').innerText(), /^After \[0\] →/)
    const first = await scores.locator('tbody').innerText()
    assert.notEqual(first, full)
    assert.match(first, name === 'gpt2' ? /1\.282/ : /-0\.129/)
    await scores.getByRole('button', { name: 'Position 3, input ID 2' }).click()
    assert.equal(await scores.locator('tbody').innerText(), full)
    await p.locator('#fixture summary').click()
    const input = p.locator('#data .cm-content')
    const checkpoint = files['transformers/' + name + '.json']
    await setEditor(input, checkpoint.replace('[0, 1, 2]', '[0, 1, 3]'))
    await p.locator('#run').click()
    await result('Evaluated')
    assert.match(await scores.locator('.prediction').innerText(), /\[0, 1, 3\]/)
    assert.notEqual(await scores.locator('tbody').innerText(), full)
    await scores.getByRole('button', { name: 'Position 1, input ID 0' }).click()
    assert.equal(await scores.locator('tbody').innerText(), first)
    await p.locator('#fixture summary').click()
    await chooseExample('transformers/' + name + '-cached.ebo')
    await result('Evaluated')
    assert.match(await p.innerText('#inspect'), /Token scores/)
    assert.match(await p.innerText('#host-note'), /final position/)
    assert.equal(await scores.locator('.positions').innerText(), 'Final position 3')
    assert.equal(await scores.locator('tbody').innerText(), full)
    await chooseExample('transformers/' + name + '-int8.ebo')
    await result('Evaluated')
    assert.match(await p.innerText('#inspect'), /Token scores/)
    assert.match(await p.innerText('#host-note'), /Int8/)
    assert.equal(await scores.locator('.winner th').innerText(), winner)
    assert.notEqual(await scores.locator('tbody').innerText(), full)
  }
  await chooseExample('transformers/greedy.ebo')
  assert(await p.locator('#stages').isHidden())
  const version = requests.get('play.js')
  assert.match(version, /^\?v=[a-f0-9]{16}$/)
  for (const name of ['samples.js', 'lsp-worker.js', 'worker.js', 'ebo.wasm', 'ebo-lsp.wasm'])
    assert.equal(requests.get(name), version, name)
  await result('Evaluated')
  const generated = (await p.innerText('#inspect')).match(/^generated = (\[.*\])$/m)
  assert(generated, 'Missing generated token IDs')
  assert.deepEqual(JSON.parse(generated[1]), [0, 1, 2, 3, 0, 1, 2, 3])
  await chooseExample('data.ebo')
  await p.waitForFunction(() => document.querySelector('#result').innerText.includes('triples'))
  await chooseExample('review.ebo')
  await result('Evaluated')
  await checkEditor(p, p.locator('#source'), setEditor)
  await setEditor(
    p.locator('#source .cm-content'),
    'lib = src::"./queries/library.ebo".\nresult = lib::',
  )
  await p.locator('#source .cm-content').press('Control+Space')
  await p
    .locator('.cm-completionLabel')
    .filter({ hasText: 'works' })
    .first()
    .waitFor({ timeout: 5000 })
  await p.keyboard.press('Escape')
  await p.goto(base + 'labs.html')
  const snip = p.locator('.snippet').first()
  assert(await snip.locator('.tok-keyword').count())
  await snip.locator('[data-run]').click()
  await snip.locator('.inline-result details').first().waitFor()
  assert.match(await snip.innerText(), /5 rows/)
  await setEditor(snip.locator('.cm-content'), 'answer = 12 * 7.')
  await snip.locator('[data-run]').click()
  await snip.locator('.inline-result details').first().waitFor()
  assert.match(await snip.innerText(), /84/)
  await checkEditor(p, snip, setEditor)
  await snip.locator('[data-edit]').click()
  assert.equal(await snip.locator('.cm-editor').count(), 0)
  await p.goto(base + 'intro.html')
  const first = p.locator('[data-lesson="intro/1"]')
  const lesson = await first.locator('pre code').textContent()
  const runBook = async (book) => {
    await first.locator('[data-run]').click()
    const output = first.locator('.inline-result details[open] > pre').first()
    await output.waitFor()
    const text = await output.innerText()
    assert.match(text, /books · 1 row · 1 witness/)
    const binding = text.split('\n').find((line) => line.trim().startsWith('?book'))
    assert.equal(binding?.trim(), '?book = ::' + book)
  }
  await runBook('atlas')
  assert(lesson.includes('ada likes maps.'))
  const edited = lesson.replace('ada likes maps.', 'ada likes music.')
  await setEditor(first.locator('.cm-content'), edited)
  await runBook('songs')
  await first.getByRole('button', { name: 'Reset', exact: true }).click()
  await first.locator('.cm-content').waitFor({ state: 'detached' })
  await runBook('atlas')
  console.log('First query, edit and reset passed: atlas → songs → atlas')
  await setEditor(first.locator('.cm-content'), 'answer = 12 * 7.')
  await first.locator('.open-example').click()
  await p.waitForURL('**/playground.html#lesson/intro/1')
  await result('Edited · run again')
  assert.match(await p.innerText('#source .cm-content'), /12 \* 7/)
  await p.click('#run')
  await result('Evaluated')
  assert.match(await p.innerText('#inspect'), /84/)
  await p.click('#restore')
  await result('Evaluated')
  assert.match(await p.innerText('#inspect'), /atlas/)
  await p.click('#walk-toggle')
  assert.equal(await p.locator('#walk-link').getAttribute('href'), 'intro.html#lesson-1')
  await p.click('#walk-link')
  await p.waitForURL('**/intro.html#lesson-1')
  await p.goto(base + 'overview.html#lesson-1')
  const hidden = p.locator('[data-lesson="overview/1"]')
  await hidden.waitFor({ state: 'visible' })
  await hidden.locator('.open-example').click()
  await p.waitForURL('**/playground.html#lesson/overview/1')
  await result('6 triples')
  console.log('Transferred edits, reset, return and direct links to folded programs passed')
  for (const width of [320, 390, 820, 1280]) {
    await p.setViewportSize({ width, height: 850 })
    for (const name of [
      'index',
      'intro',
      'install',
      'playground',
      'labs',
      'examples',
      'programs',
      'std',
      'modules',
      'functions',
      'syntax',
      'packages',
      'paths',
      'keyed-features',
      'affine',
      'overview',
      'visuals',
    ]) {
      await p.goto(base + name + '.html')
      await p.evaluate(() => document.fonts.ready)
      assert(
        await p.evaluate(() => document.documentElement.scrollWidth <= innerWidth),
        name + width,
      )
      if (name === 'std') {
        const filter = p.getByRole('searchbox', { name: 'Find an export', exact: true })
        await filter.fill('std::diff::gradient')
        const link = p.locator('#std-diff a[href="functions.html#fn-gradient"]')
        assert(await link.isVisible())
        assert.equal(await p.locator('.std-group:visible').count(), 1)
        await link.click()
        const button = p.locator('#fn-gradient [data-import]')
        assert.match(await button.getAttribute('data-import'), /^\{ gradient \} = std::diff\.$/)
        await button.click()
        await p.waitForFunction(
          () => document.querySelector('#fn-gradient [data-import]').textContent !== 'Copy import',
        )
        assert(['Copied', '{ gradient } = std::diff.'].includes(await button.innerText()))
      }
      if (name === 'index') {
        await p.click('button:text-is("Researcher")')
        assert.equal(await p.innerText('.finding strong'), '5 triples')
        await p.click('#find')
        await p.fill('#search input', 'subclass')
        await p.locator('#hits a').first().waitFor({ timeout: 8000 })
        assert(await p.locator('#hits a').count())
      }
    }
  }
  if (sweep) {
    const visited = []
    await p.setViewportSize({ width: 1280, height: 900 })
    await p.goto(base + 'playground.html#main')
    const expected = await p.evaluate(() => Object.keys(window.lessons))
    assert(expected.length >= 117)
    await p.goto(base + 'overview.html')
    const pages = await p
      .locator('#book a')
      .evaluateAll((links) => links.map((a) => a.getAttribute('href').split('.')[0]))
    assert(pages.length >= 49)
    // Articles have runnable lessons too, but are outside the book sidebar.
    for (const slug of new Set([...pages, ...expected.map((id) => id.split('/')[0])])) {
      await p.goto(base + slug + '.html')
      const snippets = p.locator('.snippet[data-program]')
      const n = await snippets.count()
      if (!n) continue
      for (let i = 0; i < n; i++) {
        const node = snippets.nth(i)
        await node.evaluate((n) => {
          const note = n.closest('details.note')
          if (note) note.open = true
        })
        await node.locator('[data-run]').click()
        await node.locator('.inline-result > div').waitFor()
        const status = await node.locator('.inline-result > div').innerText()
        assert(!(await node.locator('.failure').count()), slug + ' ' + status)
        assert(await node.locator('.cm-content').count(), slug)
        await node
          .locator('.language-status:not(:text("Checking…")):not(:text("Loading language tools…"))')
          .first()
          .waitFor({ timeout: 6000 })
        assert.equal(
          await node.locator('.language-status').innerText(),
          'No issues',
          slug + ' lesson ' + (i + 1),
        )
        assert(await node.locator('button:text-is("Format")').count())
        await node.locator('[data-edit]').click()
        visited.push(await node.getAttribute('data-lesson'))
        if (visited.length % 25 === 0) console.log(visited.length, 'of', expected.length, 'snippets')
      }
    }
    assert.deepEqual(visited.sort(), expected.sort(), 'Every published lesson must run exactly once')
    console.log(visited.length + ' browser snippets passed')
  }
  // On a phone the result is below the source, so Run brings it into view.
  await p.setViewportSize({ width: 390, height: 844 })
  await p.goto(base + 'playground.html#review.ebo')
  await result('Evaluated')
  await p.click('#run')
  await result('Evaluated')
  assert((await p.locator('#result').boundingBox()).y < 844)
  await p.setViewportSize({ width: 1280, height: 900 })
  await p.goto(base + 'playground.html#training/session.ebo')
  await p.waitForSelector('#observation')
  for (const width of [320, 720, 721, 1024, 1440]) {
    await p.setViewportSize({ width, height: 850 })
    assert((await p.locator('#select').boundingBox()).width >= 150)
    assert.equal(await p.inputValue('#select'), 'answer')
    assert(await p.evaluate(() => document.documentElement.scrollWidth <= innerWidth))
  }
  assert.equal(await p.inputValue('#observation'), '[1.5, 2]')
  assert((await p.locator('#observation').boundingBox()).height < 150)
  for (const invalid of ['   ', '[1,']) {
    await p.fill('#observation', invalid)
    assert(await p.isDisabled('#session .go'))
  }
  await p.fill('#observation', '[1.5, 2]')
  await p.click('#session .go')
  await p.waitForFunction(() => document.querySelector('#observation')?.value === '4')
  await p.click('#session .go')
  await p.waitForSelector('#session strong')
  assert.equal(await p.innerText('#session strong'), 'answer = [3.5,4,4]')
  const node = (n) => p.locator('[data-checkpoint="' + n + '"]')
  await node(2).click()
  await p.fill('#observation', '3')
  await p.click('#session .go')
  await node(4).waitFor()
  assert.equal(await p.innerText('#session strong'), 'answer = [3.5,3,3]')
  assert.equal(await node(2).locator('..').locator(':scope > ul > li').count(), 2)
  await p.click('#session summary')
  await node(3).click()
  assert.equal(await p.innerText('#session strong'), 'answer = [3.5,4,4]')
  assert.deepEqual(JSON.parse(await p.innerText('#session pre')).result, [3.5, 4, 4])
  await p.getByText('Replay checkpoint', { exact: true }).click()
  await p.waitForFunction(() => document.querySelector('#result').textContent === 'Replay verified')
  assert.equal(await p.locator('[data-checkpoint]').count(), 4)
  assert.deepEqual(pageErrors, [], 'Uncaught browser exceptions')
  console.log('Passed', base)
} finally {
  await browser.close()
  server.close()
}
