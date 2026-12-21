// A suggested edit always starts from the published example. The UI requires
// an explicit reset before using one if the reader has unsaved edits.
export function tryEdit(example, files) {
  const { before, after, path } = example.tour.patch
  const from = path ? files[path] : example.source
  const start = from.indexOf(before)
  if (start === -1) throw Error('Missing text in ' + (path || example.path))
  const updated = from.slice(0, start) + after + from.slice(start + before.length)
  const source = path ? example.source : updated
  const project = { ...files, [example.path]: source }
  if (path) project[path] = updated
  return { source, project, path, start, end: start + after.length }
}
