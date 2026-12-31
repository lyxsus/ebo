const models = new Map([['luna', 'gpt-6-luna']])
const stringify = JSON.stringify
const size = (x) => Buffer.byteLength(x)
const tool = {
  type: 'function',
  name: 'ebo',
  strict: true,
  description: 'Evaluate one Ebo cell locally.',
  parameters: {
    type: 'object',
    properties: { source: { type: 'string' } },
    required: ['source'],
    additionalProperties: false,
  },
}
function containsPage(value, files) {
  const normalized = (s) => s.trim().replace(/\s+/gu, ' ')
  if (typeof value === 'string') {
    const s = normalized(value)
    if (typeof files === 'function') return files(s)
    return files.some((file) => file.pages.some((p) => normalized(p) && s.includes(normalized(p))))
  }
  return (
    !!value &&
    typeof value === 'object' &&
    Object.entries(value).some(([k, v]) => containsPage(k, files) || containsPage(v, files))
  )
}
export function disclose(r, budget, files) {
  if (r.error)
    return { ok: false, error: 'Ebo rejected the cell. Check syntax, type, indices and source length.' }
  const wire = stringify(r.value)
  const n = size(wire)
  if (/data:\S+;base64|[A-Za-z0-9+/]{250,}/i.test(wire) || containsPage(r.value, files))
    return { ok: false, error: 'Cannot export a complete page or attachment.' }
  if (r.control === 'submit') return { ok: true, submitted: true }
  if (n > Math.min(1500, budget.left))
    return {
      ok: false,
      error: 'Observation withheld. Request a shorter excerpt or compute a smaller summary.',
    }
  budget.left -= n
  return { ok: true, value: r.value }
}
export function body(input, budget, turn, max, tier = 'luna') {
  const model = models.get(tier)
  if (!model) throw Error('Expected --model luna')
  const instructions = ' Turn ' + turn + '/16. Remaining observation bytes: ' + budget.left + '.'
  const messages = input.map((m) => {
    if (m.role === 'user' && typeof m.content === 'string') return { role: 'user', content: m.content }
    if (m.type === 'function_call' && m.name === 'ebo' && typeof m.arguments === 'string')
      return { type: m.type, name: 'ebo', arguments: m.arguments, call_id: m.call_id }
    if (m.type === 'function_call_output' && typeof m.output === 'string')
      return { type: m.type, output: m.output, call_id: m.call_id }
    throw Error('Unsupported provider content')
  })
  return {
    model,
    store: false,
    instructions,
    input: messages,
    tools: [tool],
    tool_choice: 'required',
    parallel_tool_calls: false,
    max_output_tokens: max,
  }
}
// Export only the model-facing exchange. Never pass the interpreter's
// filesystem bindings, raw withheld observations, credentials or reasoning.
export function modelIO(payload, response, usage, metadata = false) {
  const req = JSON.parse(payload)
  const output = response.output.filter((x) => ['function_call', 'message'].includes(x.type))
  const inputs = { request_bytes: size(payload) }
  const outputs = {
    usage_metadata: usage,
    tool_calls: output.filter((x) => x.type === 'function_call').length,
  }
  if (!metadata) {
    Object.assign(inputs, req)
    Object.assign(outputs, { output, response_id: response.id, status: response.status })
  }
  return { inputs, outputs }
}
export function toolIO(source, observation, stats, final, metadata = false) {
  return metadata
    ? { inputs: { source_bytes: size(source) }, outputs: stats }
    : {
        inputs: { source },
        outputs: { ...stats, observation, ...(stats.submitted ? { result: final } : {}) },
      }
}
