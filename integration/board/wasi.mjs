import { WASI } from 'node:wasi'
import { readFileSync } from 'node:fs'
const [path, ...args] = process.argv.slice(2)
const wasi = new WASI({ version: 'preview1', args: ['ebo-runner', ...args] })
const { instance } = await WebAssembly.instantiate(readFileSync(path), wasi.getImportObject())
process.exitCode = wasi.start(instance)
