import { WASI, File, OpenFile, ConsoleStdout } from '@bjorn3/browser_wasi_shim'
self.onmessage = async ({ data }) => {
  let running = false
  try {
    const res = await fetch('ebo.wasm' + self.location.search)
    if (!res.ok) throw Error('Could not load Ebo (' + res.status + ')')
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
    const { instance } = await WebAssembly.instantiate(await res.arrayBuffer(), {
      wasi_snapshot_preview1: wasi.wasiImport,
    })
    running = true
    self.postMessage({ started: true })
    const status = wasi.start(instance)
    if (status || !stdout.length) throw Error(stderr.join('\n') || 'Execution stopped')
    const report = JSON.parse(stdout.join('\n'))
    if (stderr.length) report.warnings = [...new Set(stderr)].join('\n')
    self.postMessage(report)
  } catch (e) {
    self.postMessage({ error: running ? e.message : 'Could not initialize Ebo: ' + e.message })
  }
}
