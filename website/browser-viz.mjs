import { strict as assert } from 'node:assert'
import { scenes } from './visual-programs.mjs'
export async function checkVisuals(p, base) {
  await p.goto(base)
  const deck = p.locator('.deck')
  const finding = deck.locator('.finding strong')
  const picker = deck.locator('select')
  await deck.getByLabel('Next diagram').click()
  assert.equal(await picker.inputValue(), 'books')
  await deck.getByLabel('Previous diagram').click()
  assert.equal(await picker.inputValue(), 'record')
  for (const key of Object.keys(scenes)) {
    await picker.selectOption(key)
    const control = deck.locator('.controls button,.controls input').first()
    const slide = (await control.getAttribute('type')) === 'range'
    if (slide) await control.press('ArrowRight')
    else await deck.locator('.controls button').last().click()
    const href = await deck.locator('.open-state').getAttribute('href')
    assert.notEqual(href, 'playground.html#viz/' + key + '/' + scenes[key].initial)
    if (key === 'record') assert.equal(await finding.innerText(), '5 triples')
    await deck.locator('[data-reset]').click()
    assert.equal(
      await deck.locator('.open-state').getAttribute('href'),
      'playground.html#viz/' + key + '/' + scenes[key].initial,
    )
    if (key === 'record') assert.equal(await finding.innerText(), '6 triples')
  }
  await p.goto(base + 'visuals.html')
  const proof = p.locator('[data-scene=proof]')
  await proof.getByText('logic', { exact: true }).first().click()
  assert.match(await proof.innerText(), /7 pairs · 8 witnesses/)
  await proof.locator('.open-state').click()
  await p.waitForFunction(() => document.querySelector('#result')?.textContent === 'Evaluated')
  assert.match(await p.innerText('#inspect'), /7 rows · 8 witnesses/)
  await p.goto(base + 'playground.html#viz/rank/2')
  await p.waitForFunction(() => document.querySelector('#result')?.textContent === 'Evaluated')
  assert.match(await p.innerText('#inspect'), /1 eligible/)
  console.log('Diagram gallery, controls, reset and two state transfers passed')
}
