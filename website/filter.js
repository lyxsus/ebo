function filterList(list) {
  const decodeHash = () => location.hash.slice(1)
  const input = list.querySelector('input'),
    filter = list.querySelector('select')
  const items = [...list.querySelectorAll('[data-item]')]
  function update() {
    const words = input.value.toLowerCase().trim().split(/\s+/)
    let n = 0
    for (const node of items) {
      const text = (node.textContent + ' ' + node.dataset.item).toLowerCase()
      node.hidden =
        (filter.value !== '' && node.dataset.group !== filter.value) ||
        !words.every((w) => text.includes(w))
      if (!node.hidden) n++
    }
    for (const section of list.querySelectorAll('[data-category]'))
      section.hidden = !section.querySelector('[data-item]:not([hidden])')
    list.querySelector('output').textContent = n
      ? n + ' of ' + items.length
      : 'No matches. Try fewer words.'
  }
  input.oninput = filter.onchange = update
  list.querySelector('button').onclick = () => {
    input.value = filter.value = ''
    update()
    input.focus()
  }
  window.addEventListener('hashchange', () => {
    if (list.contains(document.getElementById(decodeHash()))) {
      input.value = filter.value = ''
      update()
      document.getElementById(decodeHash()).scrollIntoView()
    }
  })
  update()
}
document.querySelectorAll('[data-filter]').forEach(filterList)
