// Figures in which a reader changes copies of Ebo's own lexer and parser.
import lexer from '../crates/ebo-runtime/src/lang/lexer.ebo'
import parser from '../crates/ebo-runtime/src/lang/parser.ebo'
import write from './blog/reads-itself/write.ebo'
import tree from './blog/reads-itself/tree.ebo'
import dialect from './blog/reads-itself/dialect.ebo'
import itself from './blog/reads-itself/itself.ebo'
import * as g from './grammar.mjs'

const files = {
  'lexer.ebo': lexer,
  'parser.ebo': parser,
  'write.ebo': write,
  'tree.ebo': tree,
  'dialect.ebo': dialect,
  'itself.ebo': itself,
}
const query = new URL(document.currentScript.src).search
const quote = JSON.stringify
const original = g.ranks(parser)

// One worker answers one program at a time.
let worker
let turn = Promise.resolve()
function send(args) {
  return new Promise((resolve) => {
    let timer
    const finish = (report) => {
      clearTimeout(timer)
      if (report.stop) {
        worker?.terminate()
        worker = undefined
      }
      resolve(report)
    }
    const limit = (ms, error) => {
      clearTimeout(timer)
      timer = setTimeout(() => finish({ error, stop: true }), ms)
    }
    try {
      worker ??= new Worker('worker.js' + query)
    } catch (e) {
      return finish({ error: 'Could not start Ebo: ' + e.message })
    }
    worker.onmessage = ({ data }) =>
      data.started ? limit(15000, 'This took more than 15 seconds, so it was stopped.') : finish(data)
    worker.onerror = (e) => finish({ error: e.message || 'Could not start Ebo.', stop: true })
    limit(120000, 'Ebo did not load. Check your connection and try again.')
    worker.postMessage(args)
  })
}
async function run(args) {
  const mine = turn.then(() => send(args))
  turn = mine
  const report = await mine
  if (report.error) throw Error(report.error)
  return { value: report.json.values[args.select], output: g.shown(report.output) }
}

// Run the newest state of a figure, and skip those in between.
function latest(root, work) {
  let wanted = 0
  let busy = false
  return async () => {
    wanted++
    if (busy) return
    busy = true
    root.classList.add('busy')
    for (let done = 0; done !== wanted; ) {
      done = wanted
      await work(() => done === wanted)
    }
    root.classList.remove('busy')
    busy = false
  }
}
const soon = (f) => {
  let timer
  return () => {
    clearTimeout(timer)
    timer = setTimeout(f, 250)
  }
}
const first = (message) => message.split('\n')[0]

function ranksOf(root, changed) {
  const list = root.querySelector('ol')
  const reset = root.querySelector('.reset')
  let rows = original
  const set = (next, focus) => {
    rows = next
    list.innerHTML = g.ladder(rows, original)
    reset.disabled = rows.every((r, i) => r.kind === original[i].kind)
    if (focus) {
      const buttons = [...list.querySelectorAll(`[data-kind="${focus.kind}"] button`)]
      ;(buttons.find((b) => b.dataset.by === focus.by && !b.disabled) || buttons.find((b) => !b.disabled)).focus()
    }
    changed()
  }
  list.addEventListener('click', ({ target }) => {
    const button = target.closest('button')
    if (!button) return
    const { kind } = button.closest('li').dataset
    const from = rows.findIndex((r) => r.kind === kind)
    set(g.move(rows, from, from + +button.dataset.by, original), { kind, by: button.dataset.by })
  })
  list.addEventListener('pointerdown', (event) => {
    const item = event.target.closest('li')
    // A finger on a row scrolls the page, unless it holds the grip.
    const free = event.pointerType !== 'touch' || event.target.closest('.grip')
    if (!item || !free || event.target.closest('button') || event.button) return
    event.preventDefault()
    const items = [...list.children]
    const middles = items.map((li) => li.getBoundingClientRect()).map((b) => b.top + b.height / 2)
    const at = items.indexOf(item)
    const step = items[1].offsetTop - items[0].offsetTop
    let to = at
    item.classList.add('held')
    const drag = (e) => {
      const dy = e.clientY - event.clientY
      const y = middles[at] + dy
      to = middles.filter((m, i) => i !== at && m < y).length
      items.forEach((li, i) => {
        const shift = i === at ? dy : i > at && i <= to ? -step : i < at && i >= to ? step : 0
        li.style.transform = `translateY(${shift}px)`
      })
    }
    const stop = (e) => {
      list.removeEventListener('pointermove', drag)
      list.removeEventListener('pointerup', stop)
      list.removeEventListener('pointercancel', stop)
      if (e.type === 'pointerup' && to !== at) {
        const last = rows.length - 1
        return set(g.move(rows, last - at, last - to, original))
      }
      item.classList.remove('held')
      items.forEach((li) => (li.style.transform = ''))
    }
    list.setPointerCapture(event.pointerId)
    list.addEventListener('pointermove', drag)
    list.addEventListener('pointerup', stop)
    list.addEventListener('pointercancel', stop)
  })
  reset.onclick = () => set(original)
  return { rows: () => rows, set }
}

function rank(root) {
  const input = root.querySelector('input')
  const picture = root.querySelector('.tree')
  const reads = root.querySelector('.reads code')
  const answer = root.querySelector('output')
  const show = (text, value, failed) => {
    reads.textContent = text
    answer.textContent = value
    root.classList.toggle('failed', failed)
  }
  const update = latest(root, async (current) => {
    const changed = { ...files, 'parser.ebo': g.ranked(parser, table.rows()) }
    try {
      const { value } = await run(g.job(changed, 'tree.ebo', { source: quote(input.value) }))
      if (!current()) return
      if (value.errors.length) {
        picture.replaceChildren()
        return show('', 'The parser stops: ' + value.errors[0], true)
      }
      picture.innerHTML = g.drawTree(value.tree)
      const said = await run(g.plain('...std::prelude.\nresult = ' + value.text + '.')).then(
        ({ output }) => [output, false],
        (e) => [first(e.message).replace(/^\S+ \[\w+\] /, ''), true],
      )
      if (current()) show(value.text, ...said)
    } catch (e) {
      if (current()) show('', first(e.message), true)
    }
  })
  const table = ranksOf(root, update)
  input.oninput = soon(update)
  root.querySelector('.chips').onclick = ({ target }) => {
    if (!target.matches('button')) return
    input.value = target.textContent
    update()
  }
}

function operator(root) {
  const symbol = root.querySelector('[name=symbol]')
  const meaning = root.querySelector('select')
  const program = root.querySelector('textarea')
  const added = root.querySelector('.added code')
  const becomes = root.querySelector('.becomes code')
  const answer = root.querySelector('output')
  const show = (text, value, failed) => {
    becomes.textContent = text
    answer.textContent = value
    root.classList.toggle('failed', failed)
  }
  const update = latest(root, async (current) => {
    const sign = symbol.value
    if (!g.symbolRule.test(sign)) return show('', 'Use one to three of ! % & * + - / < = > ? @ ^ | ~', true)
    const changed = g.operator(files, sign, g.starts[meaning.value].rank)
    added.textContent = g.added(changed.lines)
    try {
      const values = { symbol: quote(sign), meaning: g.meanings[meaning.value].ebo, source: quote(program.value) }
      const { value } = await run(g.job(changed.files, 'dialect.ebo', values))
      if (!current()) return
      if (value.count) {
        const where = value.errors[0] ? 'Line ' + (g.lineOf(program.value, value.errors[0].at) + 1) + ': ' : ''
        return show('', where + (value.errors[0]?.message ?? 'the program ends too early'), true)
      }
      const said = await run(g.plain(value.text)).then(
        ({ output }) => [output, false],
        (e) => [first(e.message), true],
      )
      if (current()) show(value.text, ...said)
    } catch (e) {
      if (current()) show('', first(e.message), true)
    }
  })
  let sign = symbol.value
  symbol.oninput = () => {
    // Keep the program in step with the symbol that it uses.
    if (g.symbolRule.test(symbol.value)) {
      program.value = program.value.replaceAll(' ' + sign + ' ', () => ' ' + symbol.value + ' ')
      sign = symbol.value
    }
    later()
  }
  const later = soon(update)
  program.oninput = later
  meaning.onchange = () => {
    const start = g.starts[meaning.value]
    symbol.value = sign = start.symbol
    program.value = start.source
    update()
  }
}

function self(root) {
  const light = root.querySelector('.light')
  const broken = root.querySelector('.broken')
  const explicit = root.querySelector('.explicit')
  let written = false
  let before
  const show = (state, title, text, lines = '') => {
    light.dataset.state = state
    light.querySelector('b').textContent = title
    light.querySelector('p').textContent = text
    broken.hidden = !lines
    broken.firstChild.textContent = lines
    explicit.hidden = written || !['different', 'broken'].includes(state)
  }
  const read = async (parserFile, source) =>
    (await run(g.job({ ...files, 'parser.ebo': parserFile }, 'itself.ebo', { source: quote(source) }, 'reading'))).value
  const update = latest(root, async (current) => {
    const changed = g.ranked(parser, table.rows())
    try {
      let source = changed
      if (written)
        source = (await run(g.job(files, 'itself.ebo', { source: quote(changed) }, 'explicit'))).value
      before ??= {}
      before[written] ??= (await read(parser, source)).shape
      const now = await read(changed, source)
      if (!current()) return
      const tokens = now.tokens.toLocaleString('en')
      if (now.count) {
        const lines = source.split('\n')
        const examples = now.errors.slice(0, 3).map(({ at, message }) => {
          const n = g.lineOf(source, at)
          return `${n + 1}  ${lines[n].trim()}\n   ${message}`
        })
        const errors = now.count + (now.count === 1 ? ' error' : ' errors')
        return show('broken', 'It can’t read itself', errors + ' in its own source. The first ones:', examples.join('\n\n'))
      }
      if (now.shape !== before[written])
        return show('different', 'It misreads itself', 'No errors, but some lines are now grouped another way. Nothing warns you.')
      show(
        'same',
        'It reads itself',
        written
          ? `All ${tokens} tokens, and every group is written out. The order of the rows no longer matters.`
          : `All ${tokens} tokens of parser.ebo, grouped as before.`,
      )
    } catch (e) {
      if (current()) show('broken', 'It stopped', first(e.message))
    }
  })
  const table = ranksOf(root, () => {
    written = false
    update()
  })
  root.querySelector('.chips').onclick = ({ target }) => {
    if (!target.matches('button')) return
    const [, kind, below] = g.selfMoves[target.dataset.move]
    const rest = original.filter((r) => r.kind !== kind)
    table.set(
      g.move(original, original.findIndex((r) => r.kind === kind), rest.findIndex((r) => r.kind === below), original),
    )
  }
  explicit.onclick = () => {
    written = true
    update()
  }
}

const wire = { rank, operator, self }
for (const root of document.querySelectorAll('[data-grammar]')) wire[root.dataset.grammar](root)
