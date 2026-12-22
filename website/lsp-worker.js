import { createServer } from './lsp-adapter.mjs'
let server
async function load() {
  const r = await fetch('ebo-lsp.wasm' + self.location.search)
  if (!r.ok) throw Error('Ebo language server failed to load (' + r.status + ')')
  return createServer(await r.arrayBuffer())
}
self.onmessage = async ({ data }) => {
  const { id } = data
  try {
    const handle = await (server ??= load())
    self.postMessage({ id, started: true })
    self.postMessage({ id, result: handle(data) })
  } catch (e) {
    server = null
    self.postMessage({ id, error: e.message })
  }
}
