// Local Ebo worker and server-side Ebobo experiments.
;(() => {
  const panels = [...document.querySelectorAll('.pager')]
  const [memory, proof, grant, delivery, repair, scope, investigate, learn, search] =
    ['memory','proof','grant','delivery','repair','scope','investigate','learn','search'].map(name => document.getElementById('pager-' + name))
  const programs = Object.fromEntries([...document.querySelectorAll('.pager-code')].map(el =>
    [el.id.slice('source-'.length), JSON.parse(decodeURIComponent(el.querySelector('[data-program]').dataset.program))]))
  const article = memory.closest('article')
  const nav = document.createElement('nav')
  nav.className = 'reading-position'
  nav.setAttribute('aria-label','Article sections')
  nav.innerHTML = '<div><span></span><select aria-label="Jump to section"></select></div><i></i>'
  article.insertBefore(nav, memory.nextSibling)
  const sections = [...article.querySelectorAll('h2')]
  const select = nav.querySelector('select')
  ;['Incident replay', ...sections.map(h => h.firstChild.textContent)].forEach((title, i) => {
    select.add(new Option(title, i))
  })
  select.onchange = () => [memory, ...sections][select.selectedIndex].scrollIntoView()
  const update = () => {
    const top = nav.getBoundingClientRect().bottom + 45
    const n = sections.filter(h => h.getBoundingClientRect().top <= top).length
    if (document.activeElement !== select) select.selectedIndex = n
    nav.querySelector('span').textContent = n + ' / ' + sections.length
    const read = (top - article.getBoundingClientRect().top) / (article.offsetHeight - innerHeight + top)
    nav.querySelector('i').style.transform = 'scaleX(' + Math.min(1, Math.max(0, read)) + ')'
  }
  window.addEventListener('scroll', update, {passive:true})
  window.addEventListener('resize', update)
  select.addEventListener('blur', update)
  update()
  const worker = new Worker('worker.js' + new URL(document.currentScript.src).search)
  const short = s => s.replace('urn:ops:', '')
  const includes = (list, s) => list.includes('urn:ops:' + s)
  const escape = s => String(s).replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('>', '&gt;')
  function run(i, from, to) {
    const program = programs[i]
    if (from && !(from instanceof RegExp ? program.source.search(from) >= 0 : program.source.includes(from))) throw Error('Missing example input')
    const source = from ? program.source.replace(from, to) : program.source
    return new Promise((resolve, reject) => {
      worker.onerror = reject
      worker.onmessage = ({data}) => {
        if (data.started) return
        if (!data.json?.values?.result) reject(Error(data.error || 'Missing Ebo result'))
        else resolve(data.json.values)
      }
      worker.postMessage({...program, source, files: {}})
    })
  }
  // Replays are small. Evaluate each once, then keep controls instant and local.
  function panel(root, number, title, labels, render, extra = '') {
    root.innerHTML = `<div class="instrument"><div class="meter"><i></i>${number} &nbsp; / &nbsp; ${title}</div>
      <div class="switches" role="group" aria-label="${title}">${labels.map(l => '<button>'+l+'</button>').join('')}</div></div>
      <div class="screen"></div><div class="verdict" role="status"></div>${extra}`
    const keys = [...root.querySelectorAll('button')]
    const select = i => {
      keys.forEach((button, j) => button.setAttribute('aria-pressed', String(i === j)))
      const [screen, message] = render(i)
      root.querySelector('.screen').innerHTML = screen
      root.querySelector('.verdict').textContent = message
    }
    keys.forEach((button, j) => button.onclick = () => select(j))
    select(0)
  }

  function pulse(muted) {
    const wave = muted ? 'M0 23H240' :
      'M0 23H21L25 19L29 23H43L48 28L54 2L60 42L65 17L70 23H90Q99 9 108 23H141L145 19L149 23H163L168 28L174 2L180 42L185 17L190 23H210Q219 9 228 23H240'
    return `<svg class="wave" viewBox="0 0 240 46" preserveAspectRatio="none" aria-hidden="true"><path d="${wave}"/><path class="sweep" d="${wave}"/></svg>`
  }
  function monitor(state, stale) {
    const note = includes(state.sources, 'handoff7')
    const row = (service, alert, display, source, subtitle, active) => {
      const maintenance = includes(state.maintenance, service)
      const muted = includes(state.muted, alert)
      const ghost = stale && service === 'checkoutApi'
      return `<div class="channel ${muted ? 'quiet' : 'ring'}">
        <div class="origin ${active ? '' : 'offline'}"><span>${source}</span><small>${active ? subtitle : 'Deleted'}</small></div>
        <div class="service"><b>${display}</b><small>${ghost ? 'Maintenance (stale)' : maintenance ? 'Maintenance' : 'No maintenance'}</small></div>
        <div class="signal">${pulse(muted)}<b>${muted ? 'Muted' : 'Would page'}</b></div></div>`
    }
    const wire = (d, on, color) => `<path d="${d}" class="${on ? color : 'absent'}"/>` +
      (on ? `<path d="${d}" class="flow ${color}"/>` : '')
    return `<div class="scope">
      <div class="axis"><span>Source</span><span>Summary</span><span>Pager</span></div>
      <div class="circuit">
        <svg class="wires" viewBox="0 0 1000 200" preserveAspectRatio="none" aria-hidden="true">
          ${wire('M218 50H380', note, 'amber')}
          ${wire('M218 50C316 50 269 150 380 150', note, 'amber')}
          ${wire('M218 150H380', includes(state.sources, 'chg4821'), 'mint')}
        </svg>
        ${row('checkoutApi','alert381','Checkout API','Handoff 7','Staging rehearsal',note)}
        ${row('searchIndexer','alert382','Search index','CHG-4821','Production change',includes(state.sources,'chg4821'))}
      </div></div>`
  }
  function showMemory({before, stale, after}) {
    panel(memory, '02:17', 'Incident replay', ['Original', 'Delete only', 'Retract handoff'], i => [
      monitor([before, stale, after][i], i === 1),
      ['Both pagers are silent. Try Delete only. Which phone do you expect to ring?',
       'The source is gone. Both cached decisions survive. Try Retract handoff.',
       'Checkout would page. Search still has CHG-4821.'][i]
    ])
  }
  function showProof(runs) {
    panel(proof, '02', 'Check the reason', ['Original rules', 'Either reason'], i => {
      const {result, proof: evidence} = runs[i]
      proof.querySelector('.cross b').textContent = result.wrongGoal ? 'Accepted' : 'Rejected'
      const nodes = evidence.nodes.map(node => {
        const [s, p, o] = node.triple.map(short)
        const label = node.supports.length ? 'Rule ' + node.supports[0].rule : 'Assertion'
        return `<div><small>${label}</small>${escape([s,p,o].join(' '))}</div>`
      }).join('')
      const trials = [['Nothing',result.original],['Repeat link',result.withoutFlag],
        ['Handoff 7',result.withoutNote],['Both',result.withoutBoth]]
      return [`<div class="split"><div><div class="caption">One checked proof</div>
        <div class="steps">${nodes}</div></div>
        <div><div class="caption">Remove from input</div>
        ${trials.map(([label, ok]) => `<div class="trial">${label}<b class="${ok ? 'amber' : 'mint'}">${ok ? 'Mute proved' : 'No proof'}</b></div>`).join('')}
        </div></div>`, i ? 'Two independent reasons. Only removing both breaks the mute.' :
        'The alert repeated. The original policy used only the service and the maintenance record.']
    }, `<div class="cross">Proof for alert 381 applied to 382 <b></b></div>`)
  }
  function time(t) {
    return [Math.floor(t / 60), t % 60].map(n => String(n).padStart(2,'0')).join(':')
  }
  function showGrant(runs) {
    const saved = runs[0].result
    const g = runs[0].grant
    const attributes = {'gen_ai.agent.id': saved.actor, 'gen_ai.tool.call.id': 'call_7'}
    panel(grant, '03', 'Replay the request', ['Original','Other agent','Other service','02:29','02:30'], i => {
      const r = runs[i].result
      const id = 'try-' + (i + 1)
      const cols = [['Caller',r.actor,g.agent],['Sponsor',r.sponsor,g.sponsor],
        ['Service',r.target,g.service],['Window',time(r.at)+'–'+time(r.ends),'until ' + time(g.until)]]
      const bundle = {
        original: {agentSpan: {'gen_ai.agent.id': attributes['gen_ai.agent.id']},
          toolSpan: {'gen_ai.tool.call.id': attributes['gen_ai.tool.call.id'], 'ops.attempt.id':'try-1'}},
        replay: {gatewayAttributes: {'ops.attempt.id': id, 'ops.grant.id':'g-9', 'ops.allowed':r.allowed},
          decision: {attempt: id, grant:'g-9', ...r}}
      }
      grant.querySelector('pre').textContent = JSON.stringify(bundle,null,2)
      return [`<div class="trace">Original trace &nbsp; / &nbsp; ${escape(attributes['gen_ai.agent.id'])} &nbsp; · &nbsp; call_7 &nbsp; · &nbsp; mute</div>
        <div class="record"><div><small>Grant g-9</small><small>Attempt</small></div>${cols.map(([label,v,w],j) =>
          `<div><small>${label}</small><span>${escape(w)}</span><b class="${(j === 3 ? r.ends > g.until : v !== w) ? 'amber' : ''}">${escape(v)}</b></div>`).join('')}</div>
        <div class="stamp ${r.allowed ? 'mint' : 'amber'}">${r.allowed ? 'Allowed' : 'Denied'} <span>· ${id}</span></div>`,
        ['This request is within Maya’s grant. No tool is called.','The trace still says oncall-bot. The caller is triage-reader.',
         'CHG-4821 covers search. Maya’s grant still covers checkout only.','The call can start, but its silence would outlive the grant by nine minutes.', 'At the expiry boundary the grant has already ended.'][i]]
    }, '<details><summary>Inspect the telemetry and decision record</summary><pre></pre></details>')
  }
  function showDelivery(result) {
    panel(delivery, '04', 'Provider writes', ['Neither', 'Key only', 'Fence only', 'Both'], i => {
      const r = [result.neither, result.keyOnly, result.fenceOnly, result.both][i]
      const rows = [
        ['Late delivery', 'Withdraw → receive', r.late, 0],
        ['Lost reply', 'Apply → timeout → retry', r.lostReply, 1],
        ['Already applied', 'Apply → withdraw', r.alreadyApplied, 1],
      ]
      const cards = rows.map(([label, order, n, expected]) =>
        `<div><b>${label}</b><small>${order}</small>
         <div class="effect ${n === expected ? 'mint' : 'amber'}">${n} <span>${n === 1 ? 'write' : 'writes'}</span></div>
         <small>${n === expected ? 'As expected' : 'Expected ' + expected}</small></div>`).join('')
      return [`<div class="trace">op-381-1 &nbsp; / &nbsp; CheckoutHigh5xx &nbsp; / &nbsp; revision 41</div>
        <div class="schedules">${cards}</div>`, [
        'The late mute lands. The retry creates a second silence.',
        'The key stops a duplicate, but the late mute still lands.',
        'The fence rejects revision 41 after withdrawal. The retry still writes twice.',
        'Both new failures are prevented. The earlier silence still needs review.'][i]]
    })
  }
  function showRepair(results) {
    panel(repair, '06', 'Replay tomorrow', ['Original','Any approval','Same change'], i => {
      const state = [results.original, results.unbound, results.bound][i]
      const variable = i === 1 ? '?other' : '?change'
      return [`<div class="patch"><small>Maintenance rule · Handoff 7 present</small>
        <div>?change affects ?service</div>
        <div class="${['offline','amber','mint'][i]}">+ ${variable} environment production<br>+ ${variable} status approved</div></div>
        <div class="pair">${['checkout','search'].map(s => {
          const muted = state[s]
          return `<div class="${muted ? 'quiet' : 'ring'}">${s}${pulse(muted)}<b>${muted ? 'Muted' : 'Would page'}</b></div>`
        }).join('')}</div>`, ['The original rule accepts the staging handoff.',
          'The search rebuild accidentally authorizes the checkout mute.',
          'Only the search change carries its own production approval.'][i]]
    })
  }
  function showScope(results) {
    panel(scope, '07', 'CHG-4821 · change scope', ['02:17–02:27','02:30–02:40','02:31–02:41'], i => {
      const r = results[i]
      const rows = [['CheckoutHigh5xx','checkout-api',r.checkout],['SearchIndexLag','search-indexer',r.indexLag],
        ['DiskFull','search-indexer',r.diskFull]]
      return [`<div class="trace">Production · eu-west · approval ends at 02:40</div>
        <div class="schedules">${rows.map(([kind,service,ok]) => `<div><b>${kind}</b><small>${service}</small>
          <div class="outcome ${ok?'mint':'amber'}">${ok?'Covered':'Outside scope'}</div></div>`).join('')}</div>`,
          ['Only lag from the index rebuild is covered.','Ending exactly at the deadline is allowed.',
           'One minute past the window. No alert is covered.'][i]]
    })
  }
  const service = location.origin === 'https://lyxsus.github.io'
    ? 'https://jd3dzbbgml.execute-api.us-east-1.amazonaws.com' : ''
  // Only bounded case selections cross this boundary. The editable programs
  // run in the separate local worker and never enter an API request.
  const selectInput = (name, label, values, initial, offset=0) =>
    `<label>${label}<select name="${name}">${values.map((v,i) =>
      `<option value="${i+offset}" ${initial===i+offset?'selected':''}>${v}</option>`).join('')}</select></label>`
  const numbers = n => Array.from({length:n}, (_,i)=>i+1)

  function experiment(root, kind, number, title, presets, fields, collect, render) {
    root.classList.add('pager-live')
    root.innerHTML = `<div class="instrument"><div class="meter"><i></i>${number} · Ebobo / ${title}</div>
      <div class="switches" role="group" aria-label="${title} presets">${presets.map(([label])=>`<button type="button">${label}</button>`).join('')}</div></div>
      <form><div class="live-options">${fields}<button type="submit">Run Ebobo ↗</button></div></form>
      <div class="runstamp" role="status"></div><div class="screen"></div><div class="verdict"></div>`
    const form = root.querySelector('form')
    const stamp = root.querySelector('.runstamp')
    const screen = root.querySelector('.screen')
    const note = root.querySelector('.verdict')
    const buttons = [...root.querySelectorAll('.switches button')]
    const localFile = location.protocol === 'file:'
    if (localFile) {
      form.remove()
      root.querySelector('.switches').remove()
      stamp.textContent = 'Standalone copy · live engine required'
      note.innerHTML = `<a href="https://lyxsus.github.io/ebo/blog-the-silent-pager.html#${root.id}">Open this experiment in the live edition ↗</a>`
      return
    }
    let serial = 0, current
    const observer = new IntersectionObserver(entries => {
      if (entries.some(e=>e.isIntersecting) && !serial) execute()
    }, {rootMargin:'300px'})
    async function execute() {
      observer.disconnect()
      const id = ++serial
      current?.abort()
      const controller = current = new AbortController()
      const fields = Object.fromEntries([...new FormData(form)].map(([k,v])=>[k, Number(v)]))
      const params = collect ? collect(fields, form) : fields
      buttons.forEach((b,i) => b.setAttribute('aria-pressed',Object.entries(presets[i][1]).every(([k,v])=>params[k]===v)))
      stamp.textContent = 'Running a fresh experiment…'
      root.dataset.phase = 'pending'
      screen.replaceChildren()
      note.textContent = ''
      const timeout = setTimeout(()=>controller.abort(), 11000)
      try {
        const res = await fetch(service+'/api/pager/'+kind, {method:'POST',cache:'no-store', credentials:'omit',
          referrerPolicy:'no-referrer', redirect:'error', headers:{'Content-Type':'application/json'}, body:JSON.stringify(params),signal:controller.signal})
        if (!res.ok) throw Error()
        const payload = await res.json()
        if (id !== serial) return
        const [html, verdict] = render(payload.result, params)
        screen.innerHTML = html
        note.textContent = verdict
        stamp.textContent = `Live · run ${payload.run} · ${payload.ms} ms on server`
        root.dataset.phase = 'ready'
      } catch {
        if (id !== serial) return
        root.dataset.phase = 'offline'
        stamp.textContent = 'Live run unavailable'
        note.textContent = 'No result. Retry with Run Ebobo. The independent Ebo examples still work locally.'
      } finally { clearTimeout(timeout) }
    }
    buttons.forEach((b,i)=>b.onclick=()=>{
      for (const [key,v] of Object.entries(presets[i][1])) {
        if (key==='mask') form.querySelectorAll('[type=checkbox]').forEach((c,j)=>c.checked=!!(v & (1<<j)))
        else form.elements.namedItem(key).value = String(v)
      }
      execute()
    })
    form.oninput = event => {
      if (event.target.type !== 'number') return
      ++serial
      current?.abort()
      root.dataset.phase = 'editing'
      stamp.textContent = 'Choose a limit from 1 to 100, then press Run Ebobo.'
      screen.replaceChildren()
      note.textContent = ''
    }
    form.onchange = event => {
      if (!form.checkValidity()) return
      if (kind==='forecast' && !form.querySelector('input:checked')) {
        event.target.checked = true
        note.textContent = 'Keep at least one observation to fit a forecast.'
        return
      }
      execute()
    }
    form.onsubmit = event => { event.preventDefault(); execute() }
    observer.observe(root)
  }

  function showInvestigation() {
    const names = {ours:'Original owner',edited:'Edited',dropped:'Dropped',expired:'Expired'}
    const scenario = (scenario,credits=8,reads=3)=>({scenario,credits,reads})
    const notes = {'review-removal':'Review the silence for removal. A separate grant is needed to act.',
      'consult-owner':'A later edit changed the version. Consult the owner.',
      'check-page':'Two histories remain. Both recommend checking the page.',
      unresolved:'The available reads and credits cannot resolve this case. Escalate.',
      audit:'The controller requests a full audit. This experiment stops before the audit is performed.',
      'outside-model':'“Partial” matches none of the predictions. Stop and reconsider the catalog.'}
    experiment(investigate,'investigate','05','Investigation',[
      ['Ours',scenario(0)],['Edited',scenario(1)],['Inactive',scenario(2)],['3 credits',scenario(0,3)],
      ['One read',scenario(0,8,1)],['Unexpected',scenario(3)]],
      selectInput('scenario','Provider response',['Active · v3','Active · v4','Inactive','Partial'],0)+
      selectInput('credits','Credits',numbers(10),8,1)+selectInput('reads','Max reads',numbers(3),3,1),null,
      (r,p)=>{
        let spent = 0
        const trail = r.trail.map(s=>{
          spent += s.cost
          return `<div class="receipt"><b>${escape(s.read)}</b><span>→ ${escape(s.value)}</span><small>${spent} spent · ${s.left} fit</small></div>`
        }).join('')
        return [`<div class="trace">op-381-1 · Initial expected loss ${escape(r.loss.join('/'))}</div>
          <div class="ledger">${trail}<div class="receipt"><b>Next step</b><span>${escape(r.next)}</span><small>${p.credits-r.spent} credits left</small></div></div>
          <div class="possibilities">${Object.entries(names).map(([k,name])=>`<span class="${r.compatible.includes(k)?'mint':'offline'}">${name}</span>`).join('')}</div>`,notes[r.next]]
      })
  }

  function showLearning() {
    const rows = [['None · EU','Check page'],['None · US','Check page'],['None · EU','Check page'],
      ['Active · EU','Review removal'],['Active · US','Review removal'],['Active · EU','Consult owner']]
    const fit = mask => ({mask,status:0,region:0})
    experiment(learn,'forecast','08','Forecast',[
      ['Five cases',fit(31)],['Add edited case',fit(63)],['Withdraw row 5',fit(15)]],
      `<fieldset><legend>Include in the fit</legend>${rows.map(([what,action],i)=>`<label><input type="checkbox" ${i<5?'checked':''}>${i+1} · ${what}<b>${action}</b></label>`).join('')}</fieldset>`+
      selectInput('status','Query status',['Active','None','Partial'],0)+selectInput('region','Region',['EU','US'],0),
      (fields,form)=>({...fields,mask:[...form.querySelectorAll('input')].reduce((m,c,i)=>m+(c.checked?1<<i:0),0)}),
      r=>[`<div class="split"><div><div class="caption">Coarse prediction</div><div class="forecast">${escape(r.base)}</div></div>
        <div><div class="caption">Context forecast</div><div class="forecast ${r.support?'mint':'amber'}">${escape(r.refined)}</div>
        <small>${r.support?(r.feature===0?'Status':'Region')+' · '+r.support+' agreeing observations':'Fallback · no supported refinement'}</small></div></div>`,
        r.support?'The selected observations agree on this context. The forecast grants no authority.':
          'The learner uses the coarse prediction when all outcomes agree or no context has enough unanimous matches.'])
  }

  function showSearch(controls) {
    const tests = ['Index lag','Other ticket','Disk full','Late start','Overrun','Reversed']
    experiment(search,'compose','09','Program search',[
      ['12 procedures',{ordered:0,budget:100}],['16 procedures',{ordered:1,budget:100}],['Cut short',{ordered:1,budget:20}]],
      selectInput('ordered','Time operations',['Original three','Add endpoint order'],0)+
      '<label>Expansion limit<input name="budget" type="number" min="1" max="100" required value="100"></label>',null,
      (r,p)=>{
        const headline = `<div class="trace">${r.expanded} expansions · ${r.count} candidates returned</div>`
        if(r.status!=='constructed') return [headline+'<div class="ledger amber">Search incomplete</div>',
          'Budget exhausted. The returned set may be partial. No conclusion about the six tests.']
        const bars = r.survivors.map((n,k)=>`<div class="survivor"><span>${tests[k]}</span>
          <div>${Array.from({length:r.count},(_,j)=>`<i class="${j<n?'survives':''}"></i>`).join('')}</div><b>${n}</b></div>`).join('')
        const same = JSON.stringify(controls[p.ordered].survivors)===JSON.stringify(r.survivors)
        return [headline+`<div class="ledger">${bars}</div>`,same?
          'All six counts match the independent Ebo run. '+(r.survivors.at(-1)?'One procedure survives.':'The reversed interval eliminates the last candidate.'):
          'The server and local Ebo counts disagree. Inspect the programs before drawing conclusions.']
      })
  }

  async function start() {
    for (const p of panels) p.textContent = 'Running Ebo locally…'
    showInvestigation()
    showLearning()
    showMemory((await run('memory')).result)
    showProof([await run('proof'), await run('proof','[summary, decision]', '[summary, decision, dedup]')])
    showGrant([await run('auth'),
      await run('auth','request = (agent: "oncall-bot"', 'request = (agent: "triage-reader"'),
      await run('auth',/service: "checkout-api"(?=[^)]*start:)/, 'service: "search-indexer"'),
      await run('auth','start: 137','start: 149'), await run('auth','start: 137','start: 150')])
    showDelivery((await run('dispatch')).result)
    showRepair((await run('binding')).result)
    const intervals = ['137, 147','150, 160','151, 161']
    const scoped = []
    for (const interval of intervals) scoped.push((await run('scope', /137, 147/g, interval)).result)
    showScope(scoped)
    showSearch([(await run('programs', ', "ordered"]', ']')).result, (await run('programs')).result])
  }
  start().catch(error => {
    for (const p of panels) if (!p.querySelector('.screen')) p.textContent = 'Replay unavailable. Open the Ebo programs below to inspect the rules.'
    console.error(error)
  }).finally(() => worker.terminate())
})()
