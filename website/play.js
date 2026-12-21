import { scenes, visualExample } from './visual-programs.mjs'
import { languageTools, refreshEditor } from './language-tools.js'
import { basicSetup } from 'codemirror'
import { EditorView, keymap } from '@codemirror/view'
import { syntaxHighlighting } from '@codemirror/language'
import { classHighlighter } from '@lezer/highlight'
import { language } from './language.mjs'

const $ = (s) => document.querySelector(s)
const { files, demos } = window.catalog
function editor(parent, doc, lang, onEdit, run, config) {
  parent.replaceChildren()
  return new EditorView({
    parent,
    doc,
    extensions: [
      keymap.of([
        {
          key: 'Mod-Enter',
          run() {
            run()
            return true
          },
        },
      ]),
      ...(config?.path.endsWith('.ebo') ? languageTools(config) : []),
      basicSetup,
      language(lang),
      syntaxHighlighting(classHighlighter),
      EditorView.lineWrapping,
      EditorView.contentAttributes.of({
        'aria-label': parent.id === 'data' ? 'Project file' : 'Ebo source',
        spellcheck: 'false',
      }),
      EditorView.updateListener.of((u) => {
        if (u.docChanged) onEdit(u.state.doc.toString())
      }),
    ],
  })
}
function runner(show) {
  let worker, timer
  const cancel = () => {
    worker?.terminate()
    worker = null
    clearTimeout(timer)
  }
  return {
    cancel,
    run(args) {
      if (worker) {
        cancel()
        show({ error: 'Stopped' })
        return
      }
      const w = (worker = new Worker('worker.js'))
      const finish = (r) => {
        if (worker === w) {
          cancel()
          show(r)
        }
      }
      w.onmessage = (e) => finish(e.data)
      w.onerror = (e) =>
        finish({ error: e.message || 'Worker failed to start. Open this page over HTTP or HTTPS.' })
      timer = setTimeout(
        () => finish({ error: 'Time limit reached. Try a smaller program.' }),
        15000,
      )
      w.postMessage(args)
    },
  }
}
function panel(parent, title, text, open = false) {
  const box = document.createElement('details'),
    head = document.createElement('summary'),
    body = document.createElement('pre')
  head.textContent = title
  body.textContent = text
  box.open = open
  box.append(head, body)
  parent.append(box)
}
function render(parent, r) {
  const add = (title, text, open = false) => panel(parent, title, text, open)
  if (r.error) return [r.error === 'Stopped' ? 'Stopped' : 'Couldn’t run', r.error]
  if (r.summary) {
    if (r.output) add('Output', r.output, true)
    if (r.json)
      add(
        typeof r.json === 'string' ? 'Ebo data' : 'Structured result',
        typeof r.json === 'string' ? r.json : JSON.stringify(r.json, null, 2),
        !r.output,
      )
    return [
      r.warnings ? 'Review diagnostics' : r.summary,
      [r.detail, r.warnings].filter(Boolean).join('\n'),
    ]
  }
  if (r.keys) {
    const label = (s) => s.replace('https://example.org/review/', '')
    add(
      'Answer pairs',
      r.keys.map((row) => row.map(label).join('  →  ')).join('\n') +
        (r.pairs > 100 ? '\nFirst 100 shown' : ''),
      true,
    )
    r.evidence.forEach((w, i) =>
      add(
        'Witness ' + (i + 1) + (w.verified ? ' · verified' : ''),
        Object.entries(w.bindings)
          .map(([k, v]) => k + ' = ' + label(v))
          .join('\n') +
          '\n\n' +
          w.paths.map((p) => p.map((row) => row.map(label).join('  ')).join('\n')).join('\n\n'),
        i === 0,
      ),
    )
    return [
      r.pairs + ' answers',
      r.witnesses +
        ' witnesses · ' +
        r.evidence.length +
        ' for ' +
        r.selected.map(label).join(' / '),
    ]
  }
  add(
    'Instructions',
    r.artifact.instructions
      .map(({ sort, op }, i) => i + '  ' + sort + '  ' + JSON.stringify(op))
      .join('\n'),
    true,
  )
  add('Proof', JSON.stringify(r.artifact.proof, null, 2))
  return [
    String(r.value),
    r.resultType + ' · ' + r.instructions + ' instructions · ' + r.steps + ' proof steps verified',
  ]
}

function playground() {
  const choices = { ...demos }
  const choose = $('#example'),
    mode = $('#mode'),
    host = $('#host'),
    binding = $('#select'),
    file = $('#file')
  const add = (select, value, name) => select.add(new Option(name, value))
  for (const [key, s] of Object.entries(demos)) add(choose, key, s.label || s.path)
  const result = $('#result'),
    meta = $('#meta'),
    inspect = $('#inspect'),
    button = $('#run')
  let source, dep, project, current
  const job = runner((r) => {
    button.textContent = '▶ Run'
    const [summary, detail] = render(inspect, r)
    result.textContent = summary
    meta.textContent = detail
  })
  function clear(msg) {
    job.cancel()
    button.textContent = '▶ Run'
    result.textContent = msg
    meta.textContent = ''
    inspect.replaceChildren()
  }
  const edited = () => clear('Edited · run again')
  function run() {
    if (button.textContent.includes('Stop')) {
      clear('Stopped')
      return
    }
    clear('Running…')
    button.textContent = '■ Stop'
    const text = source.state.doc.toString()
    job.run({
      path: current.path,
      source: text,
      mode: mode.value,
      files: { ...project, [current.path]: text },
      select: binding.value.trim(),
      host: host.value,
      data: mode.value === 'review' ? project['review.ttl'] : null,
    })
  }
  function dependency() {
    dep?.destroy()
    const name = file.value
    dep = editor(
      $('#data'),
      project[name],
      name.endsWith('.ttl') ? 'ttl' : 'ebo',
      (text) => {
        project[name] = text
        edited()
        refreshEditor(source)
      },
      run,
      { path: name, project: () => project },
    )
  }
  const modes = {
    program: 'Evaluate expressions and show the results, including any unmet checks.',
    checked: 'Withhold results if a required check fails.',
    types: 'Analyze the source without running it. Some checks need data at runtime.',
    syntax: 'See the parser’s tree without executing the program.',
    dataset: 'Read facts only. Export them as TriG or Ebo data.',
    review: 'Trace the reviewer query. Choose Run for a general program.',
    scalar: 'Compile a small scalar expression and verify its instructions.',
    attention: 'Merge the JSON attention pools and compare with a direct calculation.',
  }
  const models = {
    none: 'No model needed for ordinary queries or calculations.',
    score:
      'Scores topic counts on this CPU and can compute how inputs and weights affect the score.',
    rank: 'Orders eligible reviewers by graphs minus logic matches. It cannot change eligibility.',
  }
  function settings() {
    binding.disabled = !['program', 'checked'].includes(mode.value)
    host.disabled = binding.disabled
    host.closest('div').hidden = binding.closest('div').hidden = binding.disabled
    $('#mode-note').textContent = modes[mode.value]
    $('#host-note').textContent = models[host.value]
    $('#binding-note').textContent =
      'Evaluate one named definition or leave blank to run the whole program.'
    edited()
  }
  function load() {
    current = choices[choose.value] || choices.review
    project = { ...files }
    mode.value = current.mode
    host.value = current.host || 'none'
    binding.value = current.select || ''
    settings()
    $('#entry').textContent = current.path
    source?.destroy()
    source = editor(
      $('#source'),
      current.source,
      current.path.endsWith('.json') ? 'json' : 'ebo',
      (text) => {
        project[current.path] = text
        edited()
        refreshEditor(dep)
      },
      run,
      { path: current.path, project: () => project },
    )
    if (current.call) {
      const from = current.source.indexOf(current.call + (current.call === 'graph' ? '' : '('))
      if (from >= 0)
        source.dispatch({
          selection: { anchor: from, head: from + current.call.length },
          effects: EditorView.scrollIntoView(from, { y: 'center' }),
        })
    }
    file.replaceChildren()
    const names = Object.keys(project).filter((k) => k !== current.path)
    const dir = current.path.split('/').slice(0, -1).join('/')
    const priority = (k) =>
      current.source.includes('"./' + k.slice(dir.length + (dir ? 1 : 0)) + '"') &&
      k.startsWith(dir + '/')
        ? 0
        : k === 'review.ttl'
          ? 1
          : 2
    for (const key of names.sort((a, b) => priority(a) - priority(b))) add(file, key, key)
    dependency()
    $('#fixture').open = false
    $('#hint').textContent =
      current.note ||
      {
        review: 'Remove :logic from b1 in review.ttl to see which explanation disappears.',
        scalar: 'Change x from 7 to 8 and run again.',
        invalid: 'Replace true with an integer to satisfy the numeric operator.',
      }[choose.value] ||
      ''
    run()
  }
  function fromHash() {
    const key = location.hash.slice(1)
    if (['settings-help', 'models', 'main'].includes(key)) return
    const name = key.slice(5)
    const call =
      key.startsWith('call/') && Object.hasOwn(window.catalog.builtins, name)
        ? window.catalog.builtins[name]
        : null
    if (call?.demo && !Object.hasOwn(choices, key)) {
      const item = demos[call.demo]
      choices[key] = { ...item, call: name, note: call.info }
      add(choose, key, name + ' · ' + (item.label || item.path))
    }
    const viz = key.match(/^viz\/([a-z]+)\/(\d{1,2})$/)
    if (
      viz &&
      Object.hasOwn(scenes, viz[1]) &&
      Number(viz[2]) < scenes[viz[1]].count &&
      !choices[key]
    ) {
      choices[key] = visualExample(viz[1], Number(viz[2]), files)
      add(choose, key, 'Diagram · ' + choices[key].label)
    }
    choose.value = Object.hasOwn(choices, key) ? key : 'review'
    load()
    if (window.scrollY > 300) $('#main').scrollIntoView()
  }
  choose.onchange = () => {
    history.replaceState(null, '', '#' + choose.value)
    load()
  }
  window.addEventListener('hashchange', fromHash)
  button.onclick = run
  $('#restore').onclick = load
  mode.onchange = host.onchange = settings
  binding.oninput = edited
  file.onchange = dependency
  if (['settings-help', 'models', 'main'].includes(location.hash.slice(1))) {
    choose.value = 'review'
    load()
  } else fromHash()
}

function snippet(box) {
  const find = (s) => box.querySelector(s)
  const pre = find('pre'),
    copy = find('[data-copy]')
  let edit
  copy.onclick = async () => {
    try {
      await navigator.clipboard.writeText(edit ? edit.state.doc.toString() : pre.textContent)
      copy.textContent = 'Copied'
    } catch {
      copy.textContent = 'Select to copy'
    }
    setTimeout(() => (copy.textContent = 'Copy'), 1600)
  }
  if (!box.dataset.program) return
  const program = JSON.parse(decodeURIComponent(box.dataset.program))
  if (program.host !== 'none') {
    find('.codebar span').textContent += ' · CPU scorer + gradients'
  }
  const change = find('[data-edit]'),
    button = find('[data-run]'),
    out = document.createElement('div')
  out.className = 'inline-result'
  out.setAttribute('aria-live', 'polite')
  box.append(out)
  const job = runner((r) => {
    button.textContent = '▶ Run'
    out.replaceChildren()
    const [title, detail] = render(out, r)
    const status = document.createElement('div')
    status.textContent = [title, detail].filter(Boolean).join(' · ')
    status.className = r.error ? 'failure' : ''
    out.prepend(status)
  })
  function reset() {
    job.cancel()
    out.replaceChildren()
    button.textContent = '▶ Run'
  }
  function open() {
    if (edit) return
    const area = document.createElement('div')
    pre.after(area)
    pre.hidden = true
    edit = editor(area, program.source, 'ebo', reset, run, {
      path: program.path,
      project: () => files,
    })
    change.textContent = 'Reset'
  }
  function run() {
    open()
    if (button.textContent.includes('Stop')) {
      reset()
      return
    }
    button.textContent = '■ Stop'
    out.textContent = 'Running…'
    job.run({ ...program, source: edit.state.doc.toString(), files })
  }
  change.onclick = () => {
    if (!edit) {
      open()
      edit.focus()
      return
    }
    reset()
    const area = edit.dom.parentElement
    edit.destroy()
    area.remove()
    edit = null
    pre.hidden = false
    change.textContent = 'Edit'
  }
  button.onclick = run
}
if ($('#example')) playground()
document.querySelectorAll('.snippet').forEach(snippet)
