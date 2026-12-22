const stages = {
  embedded: [
    'Input vectors',
    'The model has looked up each token. GPT-2 also adds its position vector here.',
  ],
  stack: [
    'After the blocks',
    'Attention mixes information from the available positions. The feed-forward layer then updates each position.',
  ],
  hidden: [
    'Final normalization',
    'This vector goes into the output projection. Its four coordinates are features. Only the next stage gives one score per token.',
  ],
}

// Inspect the tensors produced by either of the four-ID teaching models.
// Softmax is a display calculation. It never feeds back into the Ebo program.
export function decoderView(parent, { prompt, cached, json }) {
  if (!prompt || !json?.values) return false
  const names = Object.keys(json.values)
  const stage = names.length === 1 && Object.hasOwn(stages, names[0]) ? names[0] : null
  const scores = json.values[stage || 'logits']
  if (
    !Array.isArray(prompt) ||
    !prompt.length ||
    prompt.length > 8 ||
    !prompt.every((id) => Number.isInteger(id) && id >= 0 && id < 4) ||
    scores?.kind !== 'tensor' ||
    scores.shape.length !== 2 ||
    scores.shape[0] !== (cached ? 1 : prompt.length) ||
    scores.shape[1] !== 4 ||
    scores.truncated ||
    scores.preview.length !== scores.shape[0] * 4 ||
    !scores.preview.every(Number.isFinite)
  )
    return false

  const box = document.createElement('details')
  box.className = 'token-scores'
  box.open = true
  box.innerHTML = `<summary>${stage ? stages[stage][0] + ' · ' + stage : 'Token scores · logits'}</summary>
    <div class="positions" role="group" aria-label="Input position"><span>Position</span></div>
    <p class="prediction" aria-live="polite"></p>
    <table>
      <caption class="sr">${stage ? 'Feature values at the selected position' : 'Scores for each possible next ID'}</caption>
      <thead><tr>${(stage ? ['Feature', 'Value', '− / +'] : ['ID', 'Logit', 'Softmax']).map((name) => '<th scope="col">' + name + '</th>').join('')}</tr></thead>
      <tbody></tbody>
    </table>
    ${
      stage
        ? '<p class="score-note">' +
          stages[stage][1] +
          ' Bars extend from zero, scaled to this vector.</p><a href="transformers.html#look-inside-a-block">Follow the four stages →</a>'
        : '<p class="score-note">Greedy decoding picks the highest logit. The bars show probabilities at temperature 1, before any filters.</p><a href="transformers.html#choose-the-next-id">How a score becomes a choice →</a>'
    }`
  const controls = box.querySelector('.positions')
  const body = box.querySelector('tbody')
  const label = box.querySelector('.prediction')
  const offset = prompt.length - scores.shape[0]
  function show(index) {
    const start = index * 4
    const row = scores.preview.slice(start, start + 4)
    const scale = Math.max(...row.map(Math.abs)) || 1
    const max = Math.max(...row)
    const pick = stage ? -1 : row.indexOf(max)
    const masses = stage ? [] : row.map((n) => Math.exp(n - max))
    const sum = masses.reduce((a, b) => a + b, 0)
    const prefix = prompt.slice(0, offset + index + 1)
    const tie = row.lastIndexOf(max) !== pick
    label.textContent = stage
      ? 'Input ID ' + prefix.at(-1) + ' at position ' + prefix.length
      : 'After [' + prefix.join(', ') + '] → ID ' + pick + (tie ? ' (first tied ID)' : '')
    controls.querySelectorAll('button').forEach((button, i) => {
      button.setAttribute('aria-pressed', String(i === index))
    })
    body.replaceChildren()
    row.forEach((score, id) => {
      const tr = body.insertRow()
      const th = document.createElement('th')
      th.scope = 'row'
      th.textContent = id
      tr.append(th)
      if (id === pick) tr.classList.add('winner')
      const value = tr.insertCell()
      value.textContent = Math.abs(score) < 1000 ? score.toFixed(3) : score.toExponential(2)
      value.title = String(score)
      const share = tr.insertCell()
      const track = document.createElement('span')
      track.setAttribute('aria-hidden', 'true')
      if (stage) {
        track.className = score < 0 ? 'signed negative' : 'signed'
        track.style.setProperty('--share', (50 * Math.abs(score)) / scale + '%')
        share.append(track)
      } else {
        const percent = (100 * masses[id]) / sum
        track.style.setProperty('--share', percent + '%')
        share.append(track, percent.toFixed(1) + '%')
      }
    })
  }
  if (scores.shape[0] > 1) {
    for (let i = 0; i < prompt.length; i++) {
      const button = document.createElement('button')
      button.type = 'button'
      button.textContent = i + 1
      button.setAttribute('aria-label', 'Position ' + (i + 1) + ', input ID ' + prompt[i])
      button.onclick = () => show(i)
      controls.append(button)
    }
  } else {
    controls.textContent = (cached ? 'Final position ' : 'Position ') + prompt.length
  }
  show(scores.shape[0] - 1)
  parent.append(box)
  return true
}
