import { WASI, File, OpenFile, ConsoleStdout } from '@bjorn3/browser_wasi_shim'
import { dispatch } from './gpu.mjs'

async function evaluate(module, data) {
  const input = new TextEncoder().encode(JSON.stringify(data))
  const stdout = [],
    stderr = []
  const wasi = new WASI(
    ['ebo'],
    [],
    [
      new OpenFile(new File(input)),
      ConsoleStdout.lineBuffered((line) => stdout.push(line)),
      ConsoleStdout.lineBuffered((line) => stderr.push(line)),
    ],
  )
  const instance = await WebAssembly.instantiate(module, {
    wasi_snapshot_preview1: wasi.wasiImport,
  })
  const status = wasi.start(instance)
  if (status || !stdout.length) throw Error(stderr.join('\n') || 'Execution stopped')
  const report = JSON.parse(stdout.join('\n'))
  if (stderr.length) report.warnings = [...new Set(stderr)].join('\n')
  return report
}

// A worker that answers more than once compiles Ebo only the first time.
let compiled
async function load() {
  const res = await fetch('ebo.wasm' + self.location.search)
  if (!res.ok) throw Error('Could not load Ebo (' + res.status + ')')
  return WebAssembly.compile(await res.arrayBuffer())
}

self.onmessage = async ({ data }) => {
  let running = false
  try {
    compiled ??= load()
    const module = await compiled
    running = true
    self.postMessage({ started: true })
    let report = await evaluate(module, data)
    if (data.mode === 'gpu' && !report.error) {
      const { adapter, answers } = await dispatch(report)
      report = await evaluate(module, { ...data, answers })
      if (!report.error) report.detail += ' · ' + adapter
    }
    self.postMessage(report)
  } catch (e) {
    if (!running) compiled = undefined
    self.postMessage({ error: running ? e.message : 'Could not initialize Ebo: ' + e.message })
  }
}
