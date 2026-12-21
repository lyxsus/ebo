import './filter.js'
import { wireVisual } from './visuals.mjs'
const $ = (s) => document.querySelector(s)
const theme = (t) => (document.documentElement.dataset.theme = t)
theme(
  localStorage.getItem('theme') ||
    (matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light'),
)
$('#theme').onclick = () =>
  localStorage.setItem(
    'theme',
    theme(document.documentElement.dataset.theme === 'dark' ? 'light' : 'dark'),
  )
const input = $('input')
input.oninput = () => {
  const q = input.value.toLowerCase().trim()
  const results = window.pages.filter(([k, t, s]) => t.toLowerCase().includes(q) || s.includes(q))
  const calls = Object.entries(window.catalog.builtins)
    .filter(([key, entry]) => q && entry.group && key.toLowerCase().includes(q))
    .slice(0, 8)
  $('#hits').replaceChildren(
    ...calls.map(([key]) => {
      const a = document.createElement('a')
      a.href = 'functions.html#fn-' + key
      a.textContent = key + ' · Built-in reference'
      a.onclick = () => $('dialog').close()
      return a
    }),
    ...results.map(([k, t]) => {
      const a = document.createElement('a')
      a.href = k + '.html'
      a.textContent = t
      return a
    }),
  )
  if (!results.length && !calls.length) $('#hits').textContent = 'No matching guides'
}
$('#find').onclick = () => {
  $('dialog').showModal()
  input.oninput()
  input.focus()
}
document.addEventListener('keydown', (e) => {
  if (
    e.key === '/' &&
    !$('dialog').open &&
    !e.target.isContentEditable &&
    !e.target.matches('input,textarea,select')
  ) {
    e.preventDefault()
    $('#find').click()
  }
})
if ($('#menu')) {
  $('#menu').onclick = (e) =>
    e.target.setAttribute('aria-expanded', e.target.getAttribute('aria-expanded') !== 'true')
  const active = $('[aria-current]')
  if (active.offsetTop > innerHeight - 130) $('aside').scrollTop = active.offsetTop - 150
}
document.querySelectorAll('.visual').forEach((el) => wireVisual(el, window.sceneData))
