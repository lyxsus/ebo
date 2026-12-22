import { scenes, sceneNames, sceneLink } from './visual-programs.mjs'
import { pictures } from './diagrams.mjs'

// All markup comes from the local guide catalogue and verified fixture values.
const id = (i) => String(i + 1).padStart(2, '0')
function figure(name, i, data) {
  const { controls, svg, result, caption } = pictures[name](i, data[name][i])
  return `<div class="controls">${controls}</div>
    <svg viewBox="0 0 380 202" class="drawing" aria-hidden="true">${svg}</svg>
    <div class="finding" role="status"><strong>${result}</strong><span>${caption}</span></div>`
}
export function visual(name, data, deck = false) {
  const scene = scenes[name],
    index = sceneNames.indexOf(name)
  const selector = deck
    ? `<label><span class="sr">Choose a diagram</span><select class="scene-name">${sceneNames.map((key, j) => `<option value="${key}" ${key === name ? 'selected' : ''}>${id(j)} / ${scenes[key].title}</option>`).join('')}</select></label>
    <button data-dir="-1" aria-label="Previous diagram">←</button><button data-dir="1" aria-label="Next diagram">→</button>`
    : `<strong>${scene.title}</strong>`
  return `<section class="visual ${deck ? 'deck' : ''}" data-scene="${name}" aria-label="Interactive diagram">
    <div class="switcher">${selector}</div>
    <p class="question">${scene.hint}</p>
    <div class="figure">${figure(name, scene.initial, data)}</div>
    <div class="viz-actions"><button data-reset>Reset ↺</button>${deck ? `<a class="lesson" href="${scene.guide}.html">Read guide</a>` : ''}<a class="open-state" href="playground.html#${sceneLink(name, scene.initial)}">${scene.action || 'Edit in Ebo'} ↗</a></div>
  </section>`
}

export function wireVisual(el, data) {
  const $ = (s) => el.querySelector(s)
  const select = $('.scene-name')
  let name = el.dataset.scene
  let i = scenes[name].initial
  const change = (next, focus) => {
    const switched = name !== el.dataset.scene
    i = next
    const active = [...el.querySelectorAll('.controls button')].indexOf(focus)
    const html = figure(name, i, data)
    const template = document.createElement('template')
    template.innerHTML = html
    const part = (s) => template.content.querySelector(s)
    if (focus?.type === 'range') {
      focus.nextElementSibling.textContent = focus.value
      // Keep pointer capture on the slider, but rebase the other controls
      // on its new value. Otherwise pressing a button undoes the last drag.
      const nextButtons = template.content.querySelectorAll('.controls button')
      el.querySelectorAll('.controls button').forEach((button, index) => {
        button.dataset.set = nextButtons[index].dataset.set
      })
    } else {
      $('.controls').replaceWith(part('.controls'))
      if (active >= 0)
        el.querySelectorAll('.controls button')[active].focus({ preventScroll: true })
    }
    $('.drawing').replaceWith(part('.drawing'))
    $('.finding').replaceChildren(...part('.finding').childNodes)
    $('.open-state').href = 'playground.html#' + sceneLink(name, i)
    if (switched) {
      el.dataset.scene = name
      select.value = name
      $('.question').textContent = scenes[name].hint
      $('.lesson').href = scenes[name].guide + '.html'
      $('.open-state').textContent = (scenes[name].action || 'Edit in Ebo') + ' ↗'
    }
  }
  const choose = (key) => {
    name = key
    change(scenes[key].initial)
  }
  if (select) select.onchange = () => choose(select.value)
  el.addEventListener('click', (e) => {
    const button = e.target.closest('button')
    if (!button) return
    const { set, reset, dir } = button.dataset
    if (set !== undefined) change(+set, button)
    if (reset !== undefined) change(scenes[name].initial)
    if (dir)
      choose(
        sceneNames[
          (sceneNames.indexOf(name) + sceneNames.length + Number(dir)) % sceneNames.length
        ],
      )
  })
  el.addEventListener('input', (e) => {
    const target = e.target
    if (target.type === 'range') {
      const previous = Number(target.nextElementSibling.textContent)
      change(i + (+target.value - previous) * Number(target.dataset.step), target)
    }
  })
  return choose
}
