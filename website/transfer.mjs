import kernel from '../crates/ebo-cli/tests/fixtures/e183/kernel.json' with { type: 'json' }
import bank from '../crates/ebo-cli/tests/fixtures/e183/bank.json' with { type: 'json' }

const maps = new Map(bank.rows.map(({ id, indices }) => [id, indices]))
const tags = Array.from({ length: 16 }, (_, i) => i)

// This fixture only rearranges slots. Distinct tags reveal every source index.
function observe(row, input) {
  const { actions, next } = kernel.rows[row]
  let output = input
  for (const a of actions) output = maps.get(kernel.identifiers[a]).map((i) => output[i])
  return [next.slice(), output]
}

export function extract() {
  return kernel.rows.map((_, i) => observe(i, tags))
}

export function replay(table, { state, payload, events }) {
  return events.map((event) => {
    const [next, route] = table[16 * state[0] + 4 * state[1] + event]
    state = next
    payload = route.map((i) => payload[i])
    return [state, payload]
  })
}

export function check(table) {
  for (let i = 0; i < kernel.rows.length; i++) {
    const expected = observe(i, tags)
    if (JSON.stringify(table[i]) !== JSON.stringify(expected)) return i
  }
  return -1
}

export function transfer(root, editor, run) {
  const table = extract()
  const status = root.querySelector('output')
  const preset = editor.state.doc.toString()
  const select = (text) => {
    editor.dispatch({ changes: { from: 0, to: editor.state.doc.length, insert: text } })
    run()
  }
  root.querySelector('[data-new]').onclick = () => {
    const input = JSON.parse(preset)
    input.payload = tags.map((i) => 100 + i)
    input.events = [3, 2, 1, 0, 3]
    select(JSON.stringify(input, null, 2))
  }
  root.querySelector('[data-reset]').onclick = () => select(preset)
  root.querySelector('[data-break]').onclick = () => {
    const altered = structuredClone(table)
    altered[0][1][0] ^= 1
    status.textContent = 'Rejected at row ' + check(altered) +
      ' · state [0, 0], event 0. A source slot changed. The original table is intact.'
  }
  return (reference) => {
    const input = JSON.parse(editor.state.doc.toString())
    if (input.payload.some((x) => !Number.isSafeInteger(x))) {
      status.textContent = 'Use safe integers for the browser comparison.'
      return
    }
    const steps = replay(table, input)
    if (check(table) !== -1 || JSON.stringify(steps) !== JSON.stringify(reference.steps)) {
      status.textContent = 'Rejected · extracted table and Ebo disagree.'
      return
    }
    status.textContent = '64 rows extracted · ' + steps.length + '/' + steps.length +
      ' steps match Ebo. Final payload [' + reference.finalPayload.join(', ') + ']'
  }
}
