// Authorize the compiled RDF edge, never construct a query in the browser.
const endpoint = 'https://dbpedia.org/sparql'
const format = 'application/sparql-results+json'
const subjects = new Set(['Berlin', 'Paris', 'Tokyo'].map((city) =>
  'http://dbpedia.org/resource/' + city,
))

function allowed(request) {
  const { edge, limit, select } = request.payload ?? {}
  return request.channel === endpoint && request.contract.dtype === 'String' &&
    !request.contract.shape && limit === 5 && typeof select === 'string' &&
    subjects.has(edge?.subject) && edge.predicate === 'http://dbpedia.org/ontology/country' &&
    edge.variable === 'country'
}

async function fetchCountries(request, signal) {
  if (!allowed(request)) throw Error('This pattern is outside the browser grant.')
  const query = request.payload.select
  const url = new URL(endpoint)
  url.search = new URLSearchParams({ query, format })
  const response = await fetch(url, {
    headers: { Accept: format },
    mode: 'cors',
    credentials: 'omit',
    referrerPolicy: 'no-referrer',
    redirect: 'error',
    cache: 'no-store',
    signal,
  })
  if (response.status !== 200) throw Error('DBpedia returned HTTP ' + response.status + '.')
  const type = response.headers.get('content-type')?.split(';')[0].trim().toLowerCase()
  if (![format, 'application/json'].includes(type) || !response.body)
    throw Error('DBpedia did not return SPARQL results in JSON.')
  const reader = response.body.getReader()
  const decoder = new TextDecoder('utf-8', { fatal: true })
  let text = ''
  let bytes = 0
  for (;;) {
    const { done, value } = await reader.read()
    if (done) return text + decoder.decode()
    bytes += value.byteLength
    if (bytes > 32768) {
      await reader.cancel()
      throw Error('DBpedia reply exceeded 32 KiB.')
    }
    text += decoder.decode(value, { stream: true })
  }
}

// A single observed string, supplied only by the visible button. Ebo parses
// the SPARQL response and records it in the usual replayable checkpoint.
export function dbpedia(root, send, panel, result, meta) {
  let controller, received, reply
  function clear(continuing = false) {
    if (!continuing) {
      received = null
      reply = null
    }
    controller?.abort()
    controller = null
    root.querySelector('#dbpedia-live')?.remove()
  }
  function failed() {
    if (!reply) return
    result.textContent = 'Ebo could not evaluate the reply'
    const body = reply.query + '\n\n' + reply.text
    panel(root, endpoint + ' · HTTP 200 · ' + received, body).id = 'dbpedia-live'
  }
  function show({ checkpoint, action }) {
    const state = JSON.parse(checkpoint)
    const pending = state.pending
    const query = (pending || state.receipts[0]?.request)?.payload?.select
    const box = document.createElement('section')
    box.id = 'dbpedia-live'
    root.replaceChildren(box)
    function add(tag, text, id) {
      const el = document.createElement(tag)
      if (id) el.id = id
      el.textContent = text
      box.append(el)
      return el
    }
    const replay = action === 'replay'
    if (!pending && !state.receipts.length) {
      result.textContent = 'Evaluated locally'
      meta.textContent = 'This binding did not request DBpedia.'
      panel(box, state.target, JSON.stringify(state.result, null, 2), true)
      return
    }
    add('b', endpoint)
    if (query) {
      const details = panel(box, 'Generated SPARQL', query)
      details.querySelector('pre').id = 'dbpedia-query'
    }
    if (!pending) {
      result.textContent = replay ? 'Replay verified' : 'Live reply'
      meta.textContent = (replay ? 'Recorded response · ' : 'HTTP 200 · ') + received
      const assessment = state.result?.record
      const observations = assessment?.observations
      const rows = state.result?.rows
      const term = (value) => value?.iri ?? JSON.stringify(value)
      const isAssessment = typeof assessment?.decision === 'string' && Array.isArray(observations) &&
        observations.every((row) => { const item = row?.record; return item?.country && Array.isArray(item.localFacts) &&
          item.localFacts.every((fact) => fact?.record?.hub && fact.record.status) && Array.isArray(item.routes) &&
          item.routes.every((route) => route?.record?.hub && typeof route.record.proofVerified === 'boolean') })
      const lines = isAssessment
        ? [assessment.decision, ...observations.flatMap(({ record: item }) => [
          'Observed country: ' + term(item.country),
          ...(item.localFacts.length ? item.localFacts.map(({ record: fact }) =>
            'Local fact: ' + term(fact.hub) + ' · ' + term(fact.status)) : ['No matching local warehouse facts']),
          ...item.routes.map(({ record: route }) =>
            'Route: ' + term(route.hub) + ' · local proof verified: ' + String(route.proofVerified)),
        ]), ...(observations.length ? [] : ['No bindings returned'])].join('\n')
        : Array.isArray(rows)
        ? rows.map((row) => row.map((term) => term.iri).join(' · ')).join('\n') || 'No bindings returned'
        : JSON.stringify(state.result, null, 2)
      add('strong', lines, 'dbpedia-result')
      panel(box, 'Ebo decision record', JSON.stringify(state.result, null, 2))
      panel(box, 'Raw SPARQL response', state.receipts[0].value)
      add('button', 'Replay checkpoint').onclick = () => send({ action: 'replay', checkpoint })
      panel(box, 'Inspect checkpoint', checkpoint)
      return
    }
    if (state.receipts.length || !allowed(pending)) {
      result.textContent = 'Request blocked'
      meta.textContent = state.receipts.length ? 'A second request is outside this example.' : 'No request sent.'
      add('p', 'Choose the original country query for Berlin, Paris or Tokyo. Reset restores Berlin.', 'dbpedia-error')
      return
    }
    result.textContent = 'Ready to query'
    meta.textContent = 'No request sent.'
    add('small', 'Look up the country for ' + pending.payload.edge.subject.split('/').pop() + ' once. DBpedia will see your IP address. Results can change or be incomplete.')
    const button = add('button', 'Query DBpedia', 'dbpedia-fetch')
    button.className = 'go'
    const error = add('small', '', 'dbpedia-error')
    error.setAttribute('role', 'alert')
    const cancel = add('button', 'Cancel request')
    cancel.hidden = true
    cancel.onclick = () => controller?.abort()
    button.onclick = async () => {
      const request = new AbortController()
      controller = request
      const timer = setTimeout(() => request.abort('timeout'), 30000)
      error.textContent = ''
      button.disabled = true
      cancel.hidden = false
      result.textContent = 'Querying DBpedia…'
      meta.textContent = 'Waiting up to 30 seconds.'
      try {
        const text = await fetchCountries(pending, request.signal)
        if (controller !== request) return
        request.signal.throwIfAborted()
        reply = { query, text }
        received = new Date().toISOString()
        send({
          action: 'resume',
          checkpoint,
          permit: pending.channel,
          request: pending.id,
          value: JSON.stringify(text),
        })
      } catch (e) {
        if (controller !== request) return
        const cancelled = request.signal.aborted
        request.abort()
        result.textContent = 'No live result'
        meta.textContent = 'The program is still waiting for a reply.'
        error.textContent = request.signal.reason === 'timeout'
          ? 'DBpedia took more than 30 seconds. Try again later.'
          : cancelled
            ? 'Request cancelled.'
            : 'Request failed. ' + e.message + ' Retry when the endpoint is available.'
        cancel.hidden = true
        button.disabled = false
      } finally {
        clearTimeout(timer)
        if (controller === request) controller = null
      }
    }
    panel(box, 'Inspect checkpoint', checkpoint)
  }
  return { clear, show, failed }
}
