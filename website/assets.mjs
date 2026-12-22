// The editor and the evaluator must agree on the set of valid Ebo calls.
// A browser can otherwise reuse a cached language server across a release.
import './build.mjs'
import { createHash } from 'node:crypto'
import { readFileSync, readdirSync, writeFileSync } from 'node:fs'

const hash = createHash('sha256')
for (const file of readdirSync('dist').sort()) {
  if (/\.(js|css|wasm)$/.test(file)) hash.update(file).update(readFileSync('dist/' + file))
}
export const version = '?v=' + hash.digest('hex').slice(0, 16)
for (const file of readdirSync('dist').filter((f) => f.endsWith('.html'))) {
  const path = 'dist/' + file
  const html = readFileSync(path, 'utf8')
  writeFileSync(path, html.replace(/((?:src|href)="[\w.-]+\.(?:js|css))"/g, '$1' + version + '"'))
}
