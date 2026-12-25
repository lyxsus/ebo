import { dbpedia } from './dbpedia.js'
import { exampleMenu } from './example-menu.js'
import { transfer } from './transfer.mjs'
import { sessions } from './session.js'
import { walkthrough } from './walkthrough.js'
import { decoderView } from './decoder-view.js'
import { tryEdit } from './example-edits.mjs'
import { scenes, visualExample } from './visual-programs.mjs'
import { buildQuery, languageTools, refreshEditor } from './language-tools.js'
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
function runner(show, loading) {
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
      let w
      try {
        w = worker = new Worker('worker.js' + buildQuery)
      } catch (e) {
        show({ error: 'Could not start Ebo worker: ' + e.message })
        return
      }
      const finish = (r) => {
        if (worker === w) {
          cancel()
          show(r)
        }
      }
      w.onmessage = ({ data }) => {
        if (worker !== w) return
        if (!data.started) return finish(data)
        loading(false)
        clearTimeout(timer)
        timer = setTimeout(
          () => finish({ error: 'Time limit reached. Try a smaller program.' }),
          15000,
        )
      }
      w.onerror = (e) =>
        finish({ error: e.message || 'Worker failed to start. Open this page over HTTP or HTTPS.' })
      timer = setTimeout(
        () => finish({ error: 'Ebo runtime loading timed out. Check your connection and retry.' }),
        120000,
      )
      loading(true)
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
  return box
}
function render(parent, r) {
  const add = (title, text, open = false) => panel(parent, title, text, open)
  if (r.error) return [r.error === 'Stopped' ? 'Stopped' : 'Couldn’t run', r.error]
  if (r.summary) {
    const hasView = decoderView(parent, r)
    if (r.output) {
      const onlyStage =
        hasView &&
        Object.keys(r.json.values).length === 1 &&
        !r.json.observations.length &&
        !r.json.checks?.length
      const output = panel(parent, 'Output', r.output, !onlyStage)
      // Separate long, machine-readable bindings without hiding nearby answers.
      if (r.output.length > 600) {
        const lines = r.output.split('\n')
        const fragments = []
        let chunk = []
        function flush() {
          if (!chunk.length) return
          const block = document.createElement('pre')
          block.textContent = chunk.join('\n')
          fragments.push(block)
          chunk = []
        }
        for (const line of lines) {
          const match = line.length > 240 && line.match(/^([\w.]+) = ([{\[].+)$/)
          if (match) {
            let value
            try {
              value = JSON.parse(match[2])
            } catch {
              chunk.push(line)
              continue
            }
            flush()
            const box = document.createElement('div')
            const label = Array.isArray(value) ? value.length + ' items' : value.kind || 'details'
            panel(box, match[1] + ' · ' + label, JSON.stringify(value, null, 2))
            fragments.push(box.firstElementChild)
          } else chunk.push(line)
        }
        flush()
        output.querySelector('pre').replaceWith(...fragments)
      }
    }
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
  const mode = $('#mode'),
    host = $('#host'),
    binding = $('#select'),
    file = $('#file')
  const add = (select, value, name) => select.add(new Option(name, value))
  const menu = exampleMenu(demos, (key) => {
    history.replaceState(null, '', '#' + key)
    load()
    if (window.scrollY > 300) $('#main').scrollIntoView()
  })
  const result = $('#result'),
    meta = $('#meta'),
    inspect = $('#inspect'),
    button = $('#run')
  let source, dep, project, current, compareTransfer
  const session = sessions($('#session'), run, panel, result, meta, inspect)
  const live = dbpedia($('#session'), run, panel, result, meta)
  const job = runner((r) => {
    $('#session').inert = false
    if (r.checkpoint) {
      button.textContent = '▶ Run'
      return current === demos['dbpedia/live.ebo'] ? live.show(r) : session.show(r)
    }
    button.textContent = '▶ Run'
    if (compareTransfer && r.json?.reference?.steps) compareTransfer(r.json.reference)
    const [summary, detail] = render(inspect, r)
    result.textContent = summary
    meta.textContent = detail
    if (r.error && current === demos['dbpedia/live.ebo']) live.failed()
  }, (pending) => {
    meta.textContent = pending ? 'Loading Ebo…' : ''
  })
  function clear(msg, continuing = false) {
    live.clear(continuing)
    $('#session').inert = false
    job.cancel()
    button.textContent = '▶ Run'
    $('#transfer output').textContent = msg
    result.textContent = msg
    meta.textContent = ''
    inspect.replaceChildren()
  }
  const guide = walkthrough(() => {
    const edit = tryEdit(current, files)
    project = edit.project

    if (edit.path) {
      file.value = edit.path
      dependency()
      $('#fixture').open = true
    }
    const view = edit.path ? dep : source
    if (!edit.path)
      view.dispatch({ changes: { from: 0, to: view.state.doc.length, insert: edit.source } })
    view.dispatch({
      selection: { anchor: edit.start, head: edit.end },
      effects: EditorView.scrollIntoView(edit.start, { y: 'center' }),
    })
    if (edit.path) refreshEditor(source)
    guide.edited(true)
    run()
    view.focus()
    view.dom.scrollIntoView({ block: 'nearest' })
  })
  const edited = () => {
    guide.edited()
    clear('Edited · run again')
  }
  function run(options = {}) {
    if (button.textContent.includes('Stop')) {
      clear('Stopped')
      return
    }
    clear('Running…', options.action === 'resume' || options.action === 'replay')
    button.textContent = '■ Stop'
    const text = source.state.doc.toString()
    $('#session').inert = true
    job.run({
      ...(mode.value === 'session' ? (options.action ? options : { id: crypto.randomUUID() }) : {}),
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
      name.endsWith('.ttl') ? 'ttl' : name.endsWith('.json') ? 'json' : 'ebo',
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
    session:
      'Run starts a new session. Select a checkpoint to replay or branch. Reset or switching examples clears this history.',
    program: 'Evaluate expressions and show the results, including any unmet checks.',
    checked: 'Withhold results if a required check fails.',
    gpu: 'Run one Float32 function over many rows on your GPU with WebGPU, and compare each answer with the virtual machine. Rows come from a .rows file beside the program, or are generated.',
    types: 'Analyze the source without running it. Some checks need data at runtime.',
    syntax: 'See the parser’s tree without executing the program.',
    dataset: 'Read facts only. Export them as TriG or Ebo data.',
    review: 'Trace the reviewer query. Choose Run for a general program.',
    scalar: 'Compile a small scalar expression and verify its instructions.',
    attention: 'Merge the JSON attention pools and compare with a direct calculation.',
    skill:
      'Check the bundled controller and compare its plan with a full source replay. Edit the JSON inputs below.',
  }
  const models = {
    none: 'No model needed for ordinary queries or calculations.',
    score:
      'Scores topic counts on this CPU and can compute how inputs and weights affect the score.',
    rank: 'Orders eligible reviewers by graphs minus logic matches. It cannot change eligibility.',
    gpt2: 'One GPT-2 block with illustrative weights. Edit tokens 0–3 in Project files → gpt2.json.',
    qwen3:
      'One Qwen3 block with illustrative weights. Edit tokens 0–3 in Project files → qwen3.json.',
    'gpt2-cached': 'Mini GPT-2 with a fresh cache. Only the final position is shown.',
    'qwen3-cached': 'Mini Qwen3 with a fresh cache. Only the final position is shown.',
    'gpt2-int8':
      'Mini GPT-2 with Int8 projections. Compare the final position against the cached Float32 version.',
    'qwen3-affine':
      'Packed four-bit projections and embeddings. Edit tokens 0–3 in Project files → qwen3-affine.json.',
    'qwen3-int8':
      'Mini Qwen3 with Int8 projections. Compare the final position against the cached Float32 version.',
  }
  const stages = $('#stages')
  const stageButtons = stages.querySelectorAll('button')
  function updateStage() {
    stages.hidden =
      binding.disabled ||
      !/^transformers\/(gpt2|qwen3)(-cached|-int8)?\.ebo$/.test(current.path) ||
      host.value !== current.host
    for (const b of stageButtons)
      b.setAttribute('aria-pressed', String(b.textContent === binding.value.trim()))
    if (current === demos['dbpedia/live.ebo'] && mode.value === 'session') {
      const review = document.createElement('button')
      review.textContent = 'Review the query and result ↓'
      review.onclick = () => {
        result.closest('.output').scrollIntoView({ block: 'center' })
        $('#dbpedia-fetch')?.focus({ preventScroll: true })
      }
      $('#hint').replaceChildren(review)
    } else if (!current.call)
      $('#hint').textContent =
        mode.value === 'session'
          ? 'Use Allow once and resume to continue. Run starts a new session.'
          : !binding.disabled && binding.value.trim() && stages.hidden
            ? 'Binding selects ' +
              binding.value.trim() +
              ' only. Clear it to evaluate the full module.'
            : ''
  }
  for (const button of stageButtons) {
    button.onclick = () => {
      binding.value = button.textContent
      updateStage()
      edited()
      run()
    }
  }
  function settings() {
    $('#transfer').hidden = current !== demos.skill || mode.value !== 'skill'
    binding.disabled = !['program', 'checked', 'session', 'gpu'].includes(mode.value)
    $('#session').hidden = mode.value !== 'session'
    host.disabled = binding.disabled || ['session', 'gpu'].includes(mode.value)
    host.closest('div').hidden = host.disabled
    binding.closest('div').hidden = binding.disabled
    $('#fixture').hidden = ['skill', 'attention'].includes(mode.value)
    $('#mode-note').textContent =
      current === demos['dbpedia/live.ebo'] && mode.value === 'session'
        ? 'Run prepares a query locally. Only Query DBpedia sends it.'
        : modes[mode.value]
    $('#host-note').textContent = models[host.value]
    $('#binding-note').textContent =
      mode.value === 'session'
        ? 'Enter the binding to resume, such as answer.'
        : mode.value === 'gpu'
          ? 'Name the function to run, or leave blank for the last one that a GPU can run.'
          : 'Evaluate one named definition or leave blank to run the whole program.'
    updateStage()
    edited()
  }
  function load(draft) {
    session.reset()
    current = choices[menu.value]
    project = { ...files }
    mode.value = current.mode
    host.value = current.host || 'none'
    binding.value = current.select || ''
    settings()
    guide.show(current.tour)
    $('#entry').textContent = current.path
    source?.destroy()
    source = editor(
      $('#source'),
      current.source,
      current.path.endsWith('.json') ? 'json' : 'ebo',
      (text) => {
        project[current.path] = text
        edited()
        if (current === demos.skill && mode.value === 'skill' && text === current.source)
          guide.show(current.tour)
        refreshEditor(dep)
      },
      run,
      { path: current.path, project: () => project },
    )
    compareTransfer = current === demos.skill ? transfer($('#transfer'), source, run) : null
    if (current.call) {
      const from = current.source.indexOf(current.call + (['graph', 'src', 'pub'].includes(current.call) ? '' : '('))
      if (from >= 0)
        source.dispatch({
          selection: { anchor: from, head: from + current.call.length },
          effects: EditorView.scrollIntoView(from, { y: 'center' }),
        })
    }
    file.replaceChildren()
    const names = Object.keys(project).filter((k) => k !== current.path)
    const direct = new Set()
    if (current.host === 'qwen3-affine') direct.add('transformers/qwen3-affine.json')
    else if (/^(gpt2|qwen3)(-cached|-int8)?$/.test(current.host))
      direct.add('transformers/' + current.host.split('-')[0] + '.json')
    for (const [, name] of current.source.matchAll(/(?:import|load)\s*\(\s*"([^"]+)"/g)) {
      const path = new URL(name, 'https://local.invalid/' + current.path)
      direct.add(path.origin === 'https://local.invalid' ? path.pathname.slice(1) : name)
    }
    for (const [, quoted, logical] of current.source.matchAll(
      /\b(?:src|project)::(?:"([^"]+)"|([a-zA-Z_]\w*))/g,
    )) {
      const path = new URL(quoted ?? logical + '.ebo', 'https://local.invalid/' + current.path)
      if (path.origin === 'https://local.invalid') direct.add(path.pathname.slice(1))
    }
    const priority = (k) =>
      k === current.tour.patch?.path ? 0 : direct.has(k) ? 1 : k === 'review.ttl' ? 2 : 3
    for (const key of names.sort((a, b) => priority(a) - priority(b))) add(file, key, key)
    dependency()
    $('#fixture').open = false
    if (current.call) $('#hint').textContent = current.call + ' · ' + current.note
    if (typeof draft === 'string' && draft !== current.source) {
      source.dispatch({ changes: { from: 0, to: source.state.doc.length, insert: draft } })
      $('#hint').textContent =
        'Your edits came with you. Run to evaluate them or Reset to recover the published example.'
    } else run()
  }
  function fromHash() {
    const key = location.hash.slice(1)
    if (['settings-help', 'models', 'main'].includes(key)) return
    let draft
    if (key.startsWith('lesson/') && Object.hasOwn(window.lessons, key.slice(7))) {
      const lesson = window.lessons[key.slice(7)]
      if (!Object.hasOwn(choices, key)) {
        choices[key] = lesson
        menu.add(key, lesson.tour.linkText || 'Guide examples', lesson.tour.title, lesson.path)
      }
      try {
        const stored = sessionStorage.getItem('ebo.handoff')
        sessionStorage.removeItem('ebo.handoff')
        if (stored) {
          const recent = JSON.parse(stored)
          if (recent.key === key && Date.now() - recent.time < 60000) draft = recent.source
        }
      } catch {}
    }
    const name = key === 'call/import' ? 'src' : key.slice(5)
    const call =
      key.startsWith('call/') && Object.hasOwn(window.catalog.builtins, name)
        ? window.catalog.builtins[name]
        : null
    if (call?.demo && !Object.hasOwn(choices, key)) {
      const item = demos[call.demo]
      choices[key] = { ...item, call: name, note: call.info }
      menu.add(key, 'Built-in functions', name + ' · ' + (item.label || item.path), item.path)
    }
    const viz = key.match(/^viz\/([a-z]+)\/(\d{1,2})$/)
    if (
      viz &&
      Object.hasOwn(scenes, viz[1]) &&
      Number(viz[2]) < scenes[viz[1]].count &&
      !choices[key]
    ) {
      choices[key] = visualExample(viz[1], Number(viz[2]), files)
      const { states, ...tour } = window.catalog.diagrams[viz[1]]
      choices[key].tour = { ...tour, result: states[Number(viz[2])] }
      menu.add(key, 'Diagrams', choices[key].label, choices[key].path)
    }
    menu.select(Object.hasOwn(choices, key) ? key : 'review')
    load(draft)
    if (window.scrollY > 300) $('#main').scrollIntoView()
  }
  window.addEventListener('hashchange', fromHash)
  button.onclick = () => {
    run()
    // On a narrow screen the result is below the source.
    const output = result.closest('.output')
    if (output.getBoundingClientRect().top > innerHeight - 160)
      output.scrollIntoView({ block: 'start' })
  }
  $('#restore').onclick = load
  mode.onchange = host.onchange = settings
  binding.oninput = () => {
    updateStage()
    edited()
  }
  file.onchange = dependency
  if (['settings-help', 'models', 'main'].includes(location.hash.slice(1))) {
    menu.select('review')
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
  if (program.host !== 'none')
    find('.codebar span').textContent +=
      program.host === 'rank' ? ' · Live ranker' : ' · Scorer + gradients'
  const openExample = find('.open-example')
  openExample.onclick = (event) => {
    if (!edit || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return
    const source = edit.state.doc.toString()
    if (source === program.source) return
    try {
      sessionStorage.setItem(
        'ebo.handoff',
        JSON.stringify({ key: openExample.hash.slice(1), source, time: Date.now() }),
      )
    } catch {
      event.preventDefault()
      out.textContent =
        'This tab blocks draft transfer. Copy your edits before opening the playground.'
    }
  }
  const change = find('[data-edit]'),
    button = find('[data-run]'),
    out = document.createElement('div')
  out.className = 'inline-result'
  out.setAttribute('aria-live', 'polite')
  box.append(out)
  const live = program.mode === 'session'
  const history = document.createElement('section')
  history.className = 'inline-session'
  const phase = document.createElement('div')
  const details = document.createElement('small')
  const warnings = document.createElement('aside')
  const branch = live && sessions(history, (reply) => run(reply), panel, phase, details, warnings)
  const job = runner((r) => {
    button.textContent = '▶ Run'
    if (live && r.checkpoint) {
      out.replaceChildren(phase, details, history, warnings)
      history.inert = false
      warnings.replaceChildren()
      warnings.className = ''
      branch.show(r)
      return
    }
    if (live && history.isConnected && r.error) {
      phase.textContent = 'Reply refused'
      warnings.textContent = r.error
      warnings.className = 'failure'
      history.inert = false
      return
    }
    out.replaceChildren()
    const [title, detail] = render(out, r)
    const status = document.createElement('div')
    status.textContent = [title, detail].filter(Boolean).join(' · ')
    status.className = r.error ? 'failure' : ''
    out.prepend(status)
  }, (pending) => {
    const label = live && history.isConnected ? phase : out
    label.textContent = pending ? 'Loading Ebo…' : 'Running…'
  })
  function reset() {
    job.cancel()
    if (live) branch.reset()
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
  function run(reply) {
    open()
    if (button.textContent.includes('Stop')) {
      reset()
      return
    }
    button.textContent = '■ Stop'
    if (live && reply?.action) {
      history.inert = true
      phase.textContent = 'Running…'
    } else {
      if (live) branch.reset()
      out.textContent = 'Running…'
    }
    job.run({
      ...program,
      source: edit.state.doc.toString(),
      files,
      ...(live ? (reply?.action ? reply : { id: crypto.randomUUID() }) : {}),
    })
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
