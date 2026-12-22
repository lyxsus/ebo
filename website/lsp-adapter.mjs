import { WASI, File, OpenFile, ConsoleStdout } from '@bjorn3/browser_wasi_shim'

// A server stays alive across requests. Neither the WASI host nor the
// language server receives a directory, a graph reader or a model grant.
export async function createServer(bytes) {
  const log = ConsoleStdout.lineBuffered((s) => console.warn(s))
  const wasi = new WASI(['ebo-lsp'], [], [new OpenFile(new File([])), log, log])
  const { instance } = await WebAssembly.instantiate(bytes, {
    wasi_snapshot_preview1: wasi.wasiImport,
  })
  wasi.initialize(instance)
  const api = instance.exports,
    encode = new TextEncoder(),
    decode = new TextDecoder()
  let current = null
  return ({ revision, method, position, source, path, files }) => {
    const request = { method, position }
    if (current !== revision || revision == null) {
      const uri = (name) => new URL(name, 'file:///project/').href
      request.uri = uri(path)
      request.source = source
      request.files = Object.fromEntries(
        Object.entries(files || {})
          .filter(([k]) => /\.(ebo|ttl|nt)$/.test(k))
          .map(([k, v]) => [uri(k), v]),
      )
    }
    const input = encode.encode(JSON.stringify(request))
    const addr = api.reserve_input(input.byteLength)
    new Uint8Array(api.memory.buffer, addr, input.byteLength).set(input)
    const out = api.dispatch()
    const reply = JSON.parse(
      decode.decode(new Uint8Array(api.memory.buffer, out, api.response_len())),
    )
    if (reply.error) throw Error(reply.error)
    current = revision
    return reply.result
  }
}
