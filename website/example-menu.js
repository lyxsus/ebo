// One set of controls moves between a sticky rail and a native modal drawer.
export function exampleMenu(demos, onChange) {
  const menu = document.getElementById('example')
  const dock = document.getElementById('example-dock')
  const drawer = document.getElementById('example-drawer')
  const toggle = document.getElementById('example-toggle')
  const list = document.getElementById('example-list')
  const search = document.getElementById('example-search')
  const count = document.getElementById('example-count')
  const empty = document.getElementById('example-empty')
  const groups = new Map()
  const entries = new Map()
  let active, expanded

  function add(key, group, title, path, diagnostic = false) {
    if (!groups.has(group)) {
      const section = document.createElement('details')
      const heading = document.createElement('summary')
      const size = document.createElement('span')
      heading.append(group, size)
      section.append(heading)
      list.append(section)
      groups.set(group, { section, size, rows: [] })
    }
    const { section, rows } = groups.get(group)
    const button = document.createElement('button')
    button.type = 'button'
    button.dataset.exampleId = key
    button.textContent = title
    button.title = path || key
    if (diagnostic) {
      button.className = 'diagnostic'
      button.setAttribute('aria-label', title + ' (intentional diagnostic)')
    }
    button.onclick = () => {
      closeDrawer()
      // Keep edits when the current example is chosen again. Reset is explicit.
      const changed = key !== menu.dataset.active
      select(key)
      if (!changed) return
      onChange(key)
    }
    section.append(button)
    rows.push({ button, text: [group, title, path, key].join(' ').toLowerCase() })
    entries.set(key, { section, button })
  }
  for (const [key, { tour, path }] of Object.entries(demos))
    add(key, tour.group, tour.title, path, tour.diagnostic)

  function reveal() {
    if (!active || !list.clientHeight || !active.button.offsetHeight) return
    const bounds = list.getBoundingClientRect()
    const row = active.button.getBoundingClientRect()
    if (row.top < bounds.top || row.bottom > bounds.bottom)
      list.scrollTop += row.top - bounds.top - list.clientHeight / 3
  }

  function filter() {
    const terms = search.value.trim().toLowerCase().split(/\s+/).filter(Boolean)
    if (terms.length && !expanded)
      expanded = new Set([...groups.values()].filter((g) => g.section.open).map((g) => g.section))
    let total = 0
    for (const { section, size, rows } of groups.values()) {
      let matches = 0
      for (const { button, text } of rows) {
        button.hidden = !terms.every((term) => text.includes(term))
        if (!button.hidden) matches++
      }
      size.textContent = matches
      section.hidden = !matches
      if (terms.length) section.open = !!matches
      else if (expanded) section.open = expanded.has(section)
      total += matches
    }
    if (!terms.length) expanded = undefined
    count.textContent = terms.length ? total + ' of ' + entries.size : entries.size
    empty.hidden = total !== 0
    if (terms.length) list.scrollTop = 0
    else reveal()
  }
  function select(key) {
    active?.button.removeAttribute('aria-current')
    active = entries.get(key)
    menu.dataset.active = key
    active.button.setAttribute('aria-current', 'true')
    active.section.open = true
    search.value = ''
    expanded?.add(active.section)
    filter()
  }
  search.oninput = filter

  function closeDrawer() {
    if (!drawer.open) return
    drawer.close()
    dock.append(menu)
    toggle.setAttribute('aria-expanded', 'false')
    if (toggle.offsetWidth) toggle.focus({ preventScroll: true })
    else search.focus({ preventScroll: true })
  }
  toggle.onclick = () => {
    drawer.append(menu)
    toggle.setAttribute('aria-expanded', 'true')
    drawer.showModal()
    search.focus()
    reveal()
  }
  document.getElementById('example-close').onclick = closeDrawer
  drawer.oncancel = (event) => {
    event.preventDefault()
    closeDrawer()
  }
  drawer.onclick = (event) => {
    if (event.target === drawer) closeDrawer()
  }
  window.addEventListener('resize', () => {
    if (drawer.open && !toggle.offsetWidth) closeDrawer()
    else if (!drawer.open && menu.contains(document.activeElement) && toggle.offsetWidth)
      toggle.focus({ preventScroll: true })
  })

  menu.addEventListener('keydown', (event) => {
    if (event.isComposing) return
    const { key, target } = event
    if (drawer.open) event.stopPropagation()
    if (key === 'Escape' && search.value) {
      event.preventDefault()
      search.value = ''
      filter()
      search.focus()
    } else if (key === 'Enter' && target === search) {
      event.preventDefault()
      const first = list.querySelector('details[open] button:not([hidden])')
      first?.click()
    } else if (key === 'ArrowDown' || key === 'ArrowUp') {
      event.preventDefault()
      const items = [search, ...list.querySelectorAll(
        'details:not([hidden]) summary, details[open] button:not([hidden])',
      )]
      const index = items.indexOf(target)
      const next = key === 'ArrowDown' ? index + 1 : index - 1
      items[(next + items.length) % items.length].focus()
    } else if (
      drawer.open &&
      ((key === '/' && target !== search) ||
        ((event.metaKey || event.ctrlKey) && key.toLowerCase() === 'k'))
    ) {
      event.preventDefault()
      search.focus()
    }
  })
  return {
    add,
    select,
    get value() {
      return menu.dataset.active
    },
  }
}
