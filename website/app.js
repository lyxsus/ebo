import './filter.js'
import { wireVisual } from './visuals.mjs'
import { find } from './search.mjs'
const $ = (s) => document.querySelector(s)
const all = (s) => [...document.querySelectorAll(s)]
const theme = $('#theme')
const buildQuery = new URL(document.currentScript.src).search
function themeLabel() {
  const dark = document.documentElement.dataset.theme === 'dark'
  theme.setAttribute('aria-label', 'Use ' + (dark ? 'light' : 'dark') + ' theme')
  theme.title = theme.getAttribute('aria-label')
}
themeLabel()
theme.onclick = () => {
  const t = document.documentElement.dataset.theme === 'dark' ? 'light' : 'dark'
  document.documentElement.dataset.theme = t
  try {
    localStorage.setItem('theme', t)
  } catch {}
  themeLabel()
}

const search = $('#search')
const input = search.querySelector('input')
const results = $('#hits')
let ready
function requestIndex() {
  ready ??= new Promise((ok, fail) => {
    const script = document.createElement('script')
    script.src = 'search.js' + buildQuery
    script.onload = ok
    script.onerror = fail
    document.head.append(script)
  })
  return ready
}
function showHits() {
  if (!window.pages) return
  const matches = find(window.pages, input.value)
  results.replaceChildren()
  $('#found').textContent = input.value.trim()
    ? matches.length
      ? 'Search results'
      : 'No results. Try “witness”, “solve” or a file name.'
    : 'Start reading'
  for (const { url, title, shelf, context } of matches) {
    const a = document.createElement('a')
    a.href = url
    for (const [tag, value] of [
      ['span', shelf],
      ['strong', title],
      ['p', context],
    ]) {
      if (!value) continue
      const elem = document.createElement(tag)
      elem.textContent = value
      a.append(elem)
    }
    a.onclick = () => search.close()
    results.append(a)
  }
  results.scrollTop = 0
}
$('#find').onclick = async () => {
  search.showModal()
  input.focus()
  input.select()
  try {
    await requestIndex()
    showHits()
  } catch {
    ready = null
    $('#found').textContent = 'Could not load the index. Close and try again.'
  }
}
input.oninput = showHits
search.addEventListener('keydown', (event) => {
  const links = [...results.querySelectorAll('a')]
  if (event.key === 'Enter' && event.target === input) {
    event.preventDefault()
    links[0]?.click()
  }
  if (['ArrowUp', 'ArrowDown'].includes(event.key)) {
    event.preventDefault()
    const list = [input, ...links]
    const pos = list.indexOf(document.activeElement)
    list[(pos + list.length + (event.key === 'ArrowDown' ? 1 : -1)) % list.length].focus()
  }
})
document.addEventListener('keydown', (e) => {
  if (e.key === 'Escape') closeMenu()
  if (
    !search.open &&
    !e.isComposing &&
    ((e.key === '/' && !e.target.isContentEditable && !e.target.matches('input,textarea,select')) ||
      ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 'k' && !e.target.isContentEditable))
  ) {
    e.preventDefault()
    $('#find').click()
  }
})
search.onclick = (e) => {
  if (e.target === search) {
    const b = search.getBoundingClientRect()
    if (e.clientX < b.left || e.clientX > b.right || e.clientY < b.top || e.clientY > b.bottom)
      search.close()
  }
}

const menu = $('#menu'),
  side = $('.sidebar')
function closeMenu() {
  if (menu) menu.setAttribute('aria-expanded', 'false')
}
if (menu) {
  menu.onclick = () =>
    menu.setAttribute('aria-expanded', String(menu.getAttribute('aria-expanded') !== 'true'))
  const current = side.querySelector('[aria-current]')
  if (current) side.scrollTop = Math.max(0, current.offsetTop - 145)
  side.onclick = (e) => {
    if (e.target.closest('a')) closeMenu()
  }
}
function reveal() {
  const anchor = document.getElementById(decodeHash())
  if (!anchor) return
  const folded = anchor.closest('details.note')
  if (folded) {
    folded.open = true
    requestAnimationFrame(() => anchor.scrollIntoView({ block: 'start' }))
  }
}
function decodeHash() {
  try {
    return decodeURIComponent(location.hash.slice(1))
  } catch {
    return ''
  }
}
reveal()
window.addEventListener('hashchange', reveal)
const rail = all('.outline a')
const anchors = rail.map((a) => document.getElementById(a.hash.slice(1)))
if (rail.length) {
  let frame
  const update = () => {
    frame = 0
    let position = -1
    for (const [i, h] of anchors.entries()) if (h?.getBoundingClientRect().top <= 132) position = i
    rail.forEach((a, i) =>
      i === position
        ? a.setAttribute('aria-current', 'location')
        : a.removeAttribute('aria-current'),
    )
  }
  update()
  window.addEventListener(
    'scroll',
    () => {
      if (!frame) frame = requestAnimationFrame(update)
    },
    { passive: true },
  )
}
all('.jump a').forEach((a) =>
  a.addEventListener('click', () => (a.closest('details').open = false)),
)
all('.visual').forEach((el) => wireVisual(el, window.sceneData))
const cafe = $('.ticket[data-orders]')
if (cafe) {
  const orders = JSON.parse(cafe.dataset.orders)
  const money = (cents) => '$' + (cents / 100).toFixed(2)
  function updateBill() {
    const reserved = $('#reserved').valueAsNumber
    const { coffee, totalCents, withinBudget } = orders[reserved]
    $('#bags').value = reserved
    $('#coffee-qty').textContent = coffee.units + ' × coffee'
    $('#coffee-cost').textContent = money(coffee.cents)
    $('#price').textContent = money(totalCents)
    $('#balance').textContent = withinBudget ? 'Within budget' : 'Over budget'
    cafe.classList.toggle('over', !withinBudget)
  }
  $('#reserved').addEventListener('input', updateBill)
  updateBill()
}
