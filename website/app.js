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
  $('#hits').replaceChildren(
    ...results.map(([k, t]) => {
      const a = document.createElement('a')
      a.href = k + '.html'
      a.textContent = t
      return a
    }),
  )
  if (!results.length) $('#hits').textContent = 'No matching guides'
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
if ($('#diagram')) {
  const buttons = [...document.querySelectorAll('.demo pre button')]
  function draw() {
    let count = 0
    const nodes = buttons.map((b, i) => {
      const y = 20 + i * 36,
        on = b.ariaPressed === 'true'
      if (on) count++
      return (
        '<g opacity="' +
        (on ? 1 : 0.23) +
        '">' +
        (on
          ? '<path d="M62 110 C138 110 101 ' +
            y +
            ' 184 ' +
            y +
            ' H300" stroke="#b49fdf" fill="none"/>'
          : '') +
        '<rect x="156" y="' +
        (y - 13) +
        '" width="93" height="26" fill="#312944"/><text x="202" y="' +
        (y + 5) +
        '" fill="#eddffb">' +
        ['type', 'employer', 'topic'][i >> 1] +
        '</text><rect x="285" y="' +
        (y - 14) +
        '" width="128" height="28" rx="14" fill="#564b72"/><text x="349" y="' +
        (y + 5) +
        '">' +
        b.textContent +
        '</text></g>'
      )
    })
    $('#diagram').innerHTML =
      nodes.join('') +
      '<circle cx="42" cy="110" r="25" fill="#e1ceff"/><text x="42" y="115" fill="#312944">bo</text>'
    $('output').textContent = count + ' triple' + (count === 1 ? '' : 's')
  }
  buttons.forEach(
    (b) =>
      (b.onclick = () => {
        b.ariaPressed = String(b.ariaPressed !== 'true')
        draw()
      }),
  )
  $('#reset').onclick = () => {
    buttons.forEach((b) => (b.ariaPressed = 'true'))
    draw()
  }
  $('#reset').click()
}
