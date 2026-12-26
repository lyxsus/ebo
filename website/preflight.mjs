// Keep this check independent of npm dependencies, the generated site and WASM.
// It should be usable from a fresh checkout while editing the native runtime.
import { builtins } from './builtins.mjs'
import { demos, files } from './catalog.mjs'
import { tryEdit } from './example-edits.mjs'

let failures = 0
function issue(message) {
  console.error(message)
  failures++
}
try {
  const calls = Object.entries(builtins()).filter(([, entry]) => entry.group)
  for (const [name, call] of calls) {
    if (!call.demo && name !== 'binaryResource')
      issue('library · add an ebo::example for ' + call.detail)
    else if (call.demo && !Object.hasOwn(demos, call.demo))
      issue('library · missing example ' + call.demo + ' for ' + call.detail)
  }
  console.log('Checked ' + calls.length + ' reference entries against the runtime.')
} catch (err) {
  issue(
    'library · ' +
      err.message +
      '\nDescribe the name in crates/ebo-modules/library with a signature and an example.',
  )
}
for (const [key, demo] of Object.entries(demos)) {
  if (!demo.tour) {
    issue('tours.txt · add a walkthrough and a test edit for ' + key)
    continue
  }
  try {
    tryEdit(demo, files)
  } catch (err) {
    issue('tours.txt · ' + key + ' · ' + err.message)
  }
}
if (failures) process.exitCode = 1
else
  console.log(
    'Checked ' +
      Object.keys(demos).length +
      ' walkthroughs. Use npm run release to check their results.',
  )
