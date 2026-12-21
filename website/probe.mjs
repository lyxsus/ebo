import { readFileSync } from 'node:fs'
import { WASI, File, OpenFile, ConsoleStdout } from '@bjorn3/browser_wasi_shim'
import { examples, files } from './catalog.mjs'
const wasm = await WebAssembly.compile(readFileSync('dist/ebo.wasm'))
export async function execute(args) {
  const output = [],
    err = []
  const wasi = new WASI(
    ['ebo'],
    [],
    [
      new OpenFile(new File(new TextEncoder().encode(JSON.stringify({ files, ...args })))),
      ConsoleStdout.lineBuffered((s) => output.push(s)),
      ConsoleStdout.lineBuffered((s) => err.push(s)),
    ],
  )
  try {
    const inst = await WebAssembly.instantiate(wasm, { wasi_snapshot_preview1: wasi.wasiImport })
    wasi.start(inst)
    return JSON.parse(output.join('\n'))
  } catch (e) {
    return { trap: err.join('\n') + e.message }
  }
}
if (import.meta.main) {
  for (const s of examples) {
    const r = await execute(s)
    console.log(s.path, r.error || r.trap || r.summary + ' ' + (r.output?.length || 0))
  }
}
