const $ = (id) => document.getElementById(id)
function text(id, content) {
  const el = $(id)
  el.replaceChildren()
  for (const [i, part] of content.split('`').entries()) {
    if (i % 2 === 0) el.append(part)
    else {
      const code = document.createElement('code')
      code.textContent = part
      el.append(code)
    }
  }
}
export function walkthrough(apply) {
  const button = $('walk-toggle'),
    body = $('walk-body'),
    action = $('apply-edit'),
    link = $('walk-link')
  button.onclick = () => {
    body.hidden = !body.hidden
    button.setAttribute('aria-expanded', String(!body.hidden))
    button.querySelector('span').textContent = body.hidden ? '↓' : '↑'
  }
  action.onclick = apply
  return {
    show(tour) {
      if (!tour) throw Error('Missing example walkthrough')
      text('walk-title', tour.title)
      for (const key of ['lead', 'read', 'result', 'edit']) text('walk-' + key, tour[key])
      $('diagnostic-label').hidden = !tour.diagnostic
      action.hidden = !tour.patch
      action.disabled = false
      link.hidden = !tour.link
      if (tour.link) {
        link.href = tour.link
        link.textContent = tour.linkText + ' ↗'
      }
      $('edit-status').textContent = ''
    },
    edited(applied = false) {
      action.disabled = true
      $('edit-status').textContent = action.hidden
        ? ''
        : applied
          ? 'Edit applied. Reset to compare.'
          : 'Reset to try the suggested edit.'
    },
  }
}
