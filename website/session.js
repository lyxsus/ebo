export function sessions(root, send, panel, result, meta) {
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
      selected = history.push({ raw: response.checkpoint, parent }) - 1
    }
    draw(response.action === 'replay')
  }
  function draw(verified = false) {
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
    const list = add('select', '')
    list.setAttribute('aria-label', 'Checkpoint')
    history.forEach(({ raw, parent }, i) => {
      const s = JSON.parse(raw)
      list.add(
        new Option(
          '#' +
            (i + 1) +
            (parent === null ? ' · Start' : ' from #' + (parent + 1)) +
            ' · ' +
            (s.pending?.channel ?? 'Complete'),
          i,
        ),
      )
    })
    list.selectedIndex = selected
    list.onchange = () => {
      selected = list.selectedIndex
      draw()
    }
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
      input.placeholder =
        q.channel === 'camera' ? '[1.5, 2]' : q.channel === 'human' ? '4' : 'Enter a JSON value'
      const resume = add('button', 'Allow once and resume')
      resume.className = 'go'
      resume.onclick = () =>
        send({
          action: 'resume',
          checkpoint: raw,
          permit: q.channel,
          request: q.id,
          value: input.value,
        })
    } else add('strong', state.target + ' = ' + JSON.stringify(state.result))
    add('button', 'Replay checkpoint').onclick = () => send({ action: 'replay', checkpoint: raw })
    panel(root, 'Inspect checkpoint', raw)
  }
  return { show, reset }
}
