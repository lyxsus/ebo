import { autocompletion, startCompletion } from '@codemirror/autocomplete'
import { lintGutter, nextDiagnostic, setDiagnostics } from '@codemirror/lint'
import {
  Decoration,
  EditorView,
  WidgetType,
  hoverTooltip,
  keymap,
  ViewPlugin,
} from '@codemirror/view'
import { Prec, StateEffect, StateField } from '@codemirror/state'
import { syntaxTree } from '@codemirror/language'

const dictionary = window.catalog.builtins
export const buildQuery = new URL(document.currentScript.src).search
let worker,
  serial = 0
const pending = new Map(),
  tools = new WeakMap()
function fail(message) {
  worker?.terminate()
  worker = null
  for (const { reject, timer } of pending.values()) {
    clearTimeout(timer)
    reject(Error(message))
  }
  pending.clear()
}
function request(payload, started) {
  if (!worker) {
    worker = new Worker('lsp-worker.js' + buildQuery)
    worker.onerror = (e) => fail(e.message || 'Language server unavailable')
    worker.onmessage = ({ data }) => {
      const p = pending.get(data.id)
      if (!p) return
      clearTimeout(p.timer)
      if (data.started) {
        p.started()
        p.timer = setTimeout(() => fail('Language server timed out'), 12000)
        return
      }
      pending.delete(data.id)
      if (data.error) p.reject(Error(data.error))
      else p.resolve(data.result)
    }
  }
  return new Promise((resolve, reject) => {
    const id = ++serial
    const timer = setTimeout(
      () => fail('Language server loading timed out. Check your connection and retry.'),
      120000,
    )
    pending.set(id, { resolve, reject, timer, started })
    worker.postMessage({ id, ...payload })
  })
}

// CodeMirror offsets and LSP characters both count UTF-16 code units.
function position(doc, offset) {
  const line = doc.lineAt(offset)
  return { line: line.number - 1, character: offset - line.from }
}
function offset(doc, pos) {
  if (pos.line >= doc.lines) return doc.length
  const line = doc.line(pos.line + 1)
  return Math.min(line.to, line.from + pos.character)
}
class Hint extends WidgetType {
  constructor(label) {
    super()
    this.label = label
  }
  eq(other) {
    return other.label === this.label
  }
  toDOM() {
    const el = document.createElement('span')
    el.className = 'ebo-hint'
    el.textContent = this.label
    el.title = 'Inferred by Ebo'
    return el
  }
}
class Issue extends WidgetType {
  constructor(d) {
    super()
    this.issue = d
  }
  eq(other) {
    return this.issue.message === other.issue.message
  }
  toDOM() {
    const el = document.createElement('span')
    el.className = 'ebo-issue ' + this.issue.severity
    el.title = el.textContent = this.issue.message
    return el
  }
}
const setHints = StateEffect.define()
const hints = StateField.define({
  create: () => Decoration.none,
  update(value, tr) {
    for (const e of tr.effects) if (e.is(setHints)) return e.value
    return tr.docChanged ? Decoration.none : value
  },
  provide: (f) => EditorView.decorations.from(f),
})
function symbolAt(state, pos) {
  const line = state.doc.lineAt(pos),
    at = pos - line.from
  const before = line.text.slice(0, at).match(/[\p{L}\d_-]*$/u)[0]
  const after = line.text.slice(at).match(/^[\p{L}\d_-]*/u)[0]
  return { word: before + after, from: pos - before.length, to: pos + after.length }
}
function skip(state, pos) {
  return /comment|string|link/i.test(syntaxTree(state).resolveInner(pos, -1).name)
}
export function refreshEditor(view) {
  tools.get(view)?.refresh()
}

export function languageTools(config) {
  let view,
    revision = ++serial,
    disposed = false,
    timer,
    showHints = true,
    last = [],
    diagnostics = []
  const bar = document.createElement('div')
  bar.className = 'language-bar'
  function button(label, title, action) {
    const b = document.createElement('button')
    b.type = 'button'
    b.textContent = label
    b.title = title
    b.onclick = action
    bar.append(b)
    return b
  }
  const status = button('Loading language tools…', 'Go to next diagnostic · F8', () => {
    view.focus()
    nextDiagnostic(view)
  })
  status.className = 'language-status'
  status.setAttribute('aria-live', 'polite')
  const error = (e) => {
    if (!disposed) {
      status.textContent = 'Diagnostics unavailable · ' + e.message
      status.title = e.message
    }
  }
  async function ask(method, pos) {
    const rev = revision
    const doc = view.state.doc
    try {
      const reply = await request({
        revision: rev,
        method,
        path: config.path,
        source: doc.toString(),
        position: pos == null ? undefined : position(doc, pos),
        files: config.project(),
      }, () => {
        if (method === 'analyze' && !disposed && rev === revision) status.textContent = 'Checking…'
      })
      if (!disposed && rev === revision) return reply
    } catch (e) {
      if (rev === revision) error(e)
    }
  }
  function hintEffects() {
    const doc = view.state.doc
    const marks = showHints
      ? last.map((h) =>
          Decoration.widget({ widget: new Hint(h.label), side: 1 }).range(offset(doc, h.position)),
        )
      : []
    const lines = new Set()
    for (const d of diagnostics) {
      const line = doc.lineAt(d.from)
      if (!lines.has(line.number)) {
        lines.add(line.number)
        marks.push(Decoration.widget({ widget: new Issue(d), side: 2 }).range(line.to))
      }
    }
    return setHints.of(Decoration.set(marks, true))
  }
  function describe() {
    status.textContent = diagnostics.length
      ? diagnostics.length + ' issue' + (diagnostics.length === 1 ? '' : 's')
      : 'No issues'
    status.title = diagnostics.length
      ? diagnostics.map((d) => d.message).join('\n')
      : 'Ebo static analysis'
    status.classList.toggle('issues', !!diagnostics.length)
  }
  async function check() {
    const result = await ask('analyze')
    if (!result) return
    const doc = view.state.doc
    last = result.hints
    diagnostics = result.diagnostics.map((d) => {
      let from = offset(doc, d.range.start),
        to = offset(doc, d.range.end)
      if (from === to && to < doc.length)
        to += doc.sliceString(to, to + 2).codePointAt(0) > 65535 ? 2 : 1
      return {
        from,
        to,
        severity: d.severity === 1 ? 'error' : 'warning',
        message: d.code + ' · ' + d.message,
        source: 'Ebo',
      }
    })
    describe()
    view.dispatch(setDiagnostics(view.state, diagnostics), { effects: hintEffects() })
  }
  function refresh() {
    revision = ++serial
    last = []
    diagnostics = []
    clearTimeout(timer)
    status.textContent = 'Loading language tools…'
    timer = setTimeout(check, 160)
  }
  async function format() {
    const changes = await ask('formatting')
    if (changes === undefined) return
    if (changes === null) {
      status.textContent = 'Fix syntax first'
      return
    }
    if (!changes.length) {
      status.textContent = 'Formatted'
      return
    }
    const doc = view.state.doc
    view.dispatch({
      changes: changes.map((e) => ({
        from: offset(doc, e.range.start),
        to: offset(doc, e.range.end),
        insert: e.newText,
      })),
      userEvent: 'input.format',
    })
    view.focus()
  }
  button('Suggest', 'Show completions · Ctrl+Space', () => {
    view.focus()
    startCompletion(view)
  })
  const toggle = button('Types', 'Toggle inferred type hints', () => {
    showHints = !showHints
    toggle.setAttribute('aria-pressed', String(showHints))
    view.dispatch({ effects: hintEffects() })
  })
  toggle.setAttribute('aria-pressed', 'true')
  button('Format', 'Format document · Shift+Alt+F', format)
  const lifecycle = ViewPlugin.define((v) => {
    view = v
    v.dom.before(bar)
    tools.set(v, { refresh })
    refresh()
    return {
      update(u) {
        if (u.docChanged) refresh()
      },
      destroy() {
        disposed = true
        clearTimeout(timer)
        bar.remove()
        tools.delete(v)
      },
    }
  })
  async function completion(context) {
    if (context.state.doc !== view.state.doc || skip(context.state, context.pos)) return null
    const token = context.matchBefore(/[\p{L}\d_-]*/u)
    const from = token?.from ?? context.pos
    const qualifier = context.state.sliceDoc(Math.max(0, from - 2), from) === '::'
    if (!context.explicit && !qualifier && context.pos === from) return null
    const result = await ask('completion', context.pos)
    if (context.aborted || result === undefined) return null
    const options = new Map()
    if (!qualifier)
      for (const [label, info] of Object.entries(dictionary)) {
        options.set(label, { label, ...info, detail: info.detail.slice(label.length) || info.type })
      }
    for (const { label, detail } of result || []) {
      options.set(label, {
        label,
        detail:
          detail === label
            ? 'local'
            : detail.startsWith(label + '(')
              ? detail.slice(label.length)
              : detail,
        type: detail.includes('(') ? 'function' : 'variable',
        boost: 12,
      })
    }
    return { from, options: [...options.values()], validFor: /^[\p{L}\d_-]*$/u }
  }
  const hover = hoverTooltip(
    async (v, pos) => {
      const { word, from, to } = symbolAt(v.state, pos)
      if (!word || skip(v.state, to)) return null
      const result = await ask('hover', from)
      if (result === undefined) return null
      const built =
        Object.hasOwn(dictionary, word) && v.state.sliceDoc(Math.max(0, from - 2), from) !== '::'
          ? dictionary[word]
          : null
      const text =
        result?.contents?.value?.trim() ||
        (built ? [built.detail, built.info].filter(Boolean).join('\n') : '')
      if (!text) return null
      return {
        pos: from,
        end: to,
        above: true,
        create() {
          const dom = document.createElement('div')
          dom.className = 'ebo-hover'
          dom.textContent = text
          if (built?.group) {
            const link = document.createElement('a')
            link.textContent = 'See ' + word + ' in the reference ↗'
            link.href = 'functions.html#fn-' + word
            link.target = '_blank'
            link.rel = 'noopener'
            dom.append(link)
          }
          return { dom }
        },
      }
    },
    { hoverTime: 300 },
  )
  return [
    lifecycle,
    hints,
    hover,
    lintGutter(),
    autocompletion({ override: [completion], activateOnTypingDelay: 140 }),
    Prec.high(
      keymap.of([
        {
          key: 'Alt-Shift-f',
          run() {
            format()
            return true
          },
        },
        { key: 'F8', run: nextDiagnostic },
      ]),
    ),
  ]
}
