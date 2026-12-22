export function sessions(root, send, panel, result, meta, inspect) {
  const history = []
  let selected = -1
  function reset() {
    history.length = 0
    selected = -1
    root.replaceChildren()
  }
  function show(response) {
    if (response.action !== 'replay') {
      const parent = response.action === 'start' ? null : selected
      const state = JSON.parse(response.checkpoint)
      const last = state.receipts.at(-1)
      const preview = (value) => {
        const text = JSON.stringify(value)
        return text.length > 42 ? text.slice(0, 39) + '…' : text
      }
      const via = last ? last.request.channel + ' ← ' + preview(last.value) : 'Start'
      const outcome = state.pending
        ? 'Waiting for ' + state.pending.channel
        : state.target + ' = ' + preview(state.result)
      selected = history.push({ raw: response.checkpoint, parent, via, outcome }) - 1
    }
    draw(response.action === 'replay')
  }
  function draw(verified = false, focus = false) {
    const open = root.querySelector('details')?.open
    root.replaceChildren()
    const { raw } = history[selected]
    const state = JSON.parse(raw)
    const q = state.pending
    result.textContent = verified ? 'Replay verified' : q ? 'Waiting for ' + q.channel : 'Complete'
    meta.textContent = state.target + ' · ' + state.receipts.length + ' replies recorded'
    function add(tag, text) {
      const el = document.createElement(tag)
      el.textContent = text
      root.append(el)
      return el
    }
    add('b', 'Session history')
    const tree = add('ul', '')
    tree.className = 'history'
    tree.setAttribute('aria-label', 'Session checkpoints')
    const children = new Map()
    const path = new Set()
    for (let i = selected; i !== null; i = history[i].parent) path.add(i)
    let active
    history.forEach(({ parent, via, outcome }, i) => {
      const item = document.createElement('li')
      if (path.has(i)) item.className = 'on-path'
      const node = document.createElement('button')
      node.dataset.checkpoint = i + 1
      const number = document.createElement('span')
      number.textContent = '#' + (i + 1)
      const title = document.createElement('span')
      title.textContent = via
      const detail = document.createElement('span')
      detail.textContent = outcome
      node.append(number, title, detail)
      if (i === selected) {
        node.setAttribute('aria-current', 'step')
        active = node
      }
      node.onclick = () => {
        if (selected === i) return
        selected = i
        inspect.replaceChildren()
        draw(false, true)
      }
      const branch = document.createElement('ul')
      children.set(i, branch)
      item.append(node, branch)
      const container = parent === null ? tree : children.get(parent)
      container.append(item)
    })
    add('b', 'Checkpoint #' + (selected + 1))
    for (const { request, value } of state.receipts)
      add('code', request.channel + ' ← ' + JSON.stringify(value))
    if (q) {
      const label = add(
        'label',
        q.channel +
          ' · ' +
          q.contract.dtype +
          (q.contract.shape ? JSON.stringify(q.contract.shape) : '') +
          ' · JSON reply',
      )
      if (q.payload != null) add('code', 'Request payload · ' + JSON.stringify(q.payload))
      const input = add('textarea', '')
      label.htmlFor = input.id = 'observation'
      input.rows = 2
      const sample =
        q.channel === 'quantity' && q.contract.dtype === 'Int'
          ? '12'
          : q.channel === 'confirm' && q.contract.dtype === 'Bool'
            ? 'true'
            : q.channel === 'payroll'
              ? '4800'
              : q.channel === 'labels' && JSON.stringify(q.contract.shape) === '[5]'
                ? '[2, 4, 6, 8, 10]'
                : q.channel === 'label' && q.contract.dtype === 'Int'
                  ? '1'
                  : q.channel === 'camera' &&
                      q.contract.dtype === 'Float32' &&
                      JSON.stringify(q.contract.shape) === '[2]'
                    ? '[1.5, 2]'
                    : q.channel === 'human' && q.contract.dtype === 'Int' && !q.contract.shape
                      ? '4'
                      : ''
      input.value = sample
      input.placeholder = 'Enter a JSON value'
      const help = add('small', '')
      help.id = 'reply-help'
      help.setAttribute('aria-live', 'polite')
      input.setAttribute('aria-describedby', help.id)
      const resume = add('button', 'Allow once and resume')
      resume.className = 'go'
      function validate() {
        const value = input.value.trim()
        let message = ''
        if (!value) message = 'Enter a reply before resuming.'
        else {
          try {
            JSON.parse(value)
          } catch {
            message = 'Check the JSON syntax. Use double quotes for strings.'
          }
        }
        help.textContent =
          message || (sample ? 'Edit the sample or resume with the value shown.' : '')
        input.setAttribute('aria-invalid', String(Boolean(message)))
        resume.disabled = Boolean(message)
        return !message
      }
      input.oninput = validate
      validate()
      resume.onclick = () =>
        validate() &&
        send({
          action: 'resume',
          checkpoint: raw,
          permit: q.channel,
          request: q.id,
          value: input.value,
        })
    } else add('strong', state.target + ' = ' + JSON.stringify(state.result))
    add('button', 'Replay checkpoint').onclick = () => send({ action: 'replay', checkpoint: raw })
    panel(root, 'Inspect checkpoint', raw, open)
    if (focus) active.focus({ preventScroll: true })
    tree.scrollTop =
      active.getBoundingClientRect().top -
      tree.getBoundingClientRect().top -
      tree.clientHeight / 2 +
      active.offsetHeight / 2
  }
  return { show, reset }
}
