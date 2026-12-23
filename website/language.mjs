import { StreamLanguage } from '@codemirror/language'
import { classHighlighter, highlightCode } from '@lezer/highlight'
import { shell } from '@codemirror/legacy-modes/mode/shell'
import { rust } from '@codemirror/legacy-modes/mode/rust'
import { turtle } from '@codemirror/legacy-modes/mode/turtle'

const ebo = StreamLanguage.define({
  name: 'ebo',
  token(stream) {
    if (stream.eatSpace()) return null
    if (stream.match(/^#.*/)) return 'comment'
    if (stream.match(/^"(?:[^"\\]|\\.)*"?/)) return 'string'
    if (stream.match(/^<[^<>\s]+>/)) return 'link'
    if (stream.match(/^[?$][\p{L}_][\p{L}\d_-]*/u)) return 'variableName.special'
    if (stream.match(/^_:[\w-]+/)) return 'atom'
    if (stream.match(/^\d+(?:\.\d+)?(?:[eE][+-]?\d+)?/)) return 'number'
    if (stream.match(/^(?:true|false)\b/)) return 'bool'
    if (
      stream.match(
        /^(?:graph|import|pub|self|shape|pattern|match|in|implies|forall|exists|rule|why|whyNot|solve|snapshot|load|if|else|reduce)\b/,
      )
    )
      return 'keyword'
    if (stream.match(/^[\p{L}_][\p{L}\d_-]*(?=::)/u)) return 'namespace'
    if (stream.match(/^[\p{L}_][\p{L}\d_-]*(?=\s*\()/u)) return 'propertyName'
    if (stream.match(/^[A-Z][\w-]*/)) return 'typeName'
    if (stream.match(/^[\p{L}_][\p{L}\d_-]*/u)) return 'variableName'
    if (stream.match(/^(?:\.\.\.|[=+*/:<>!@|&^?-]+)/)) return 'operator'
    stream.next()
    return null
  },
})
const langs = {
  sh: StreamLanguage.define(shell),
  rust: StreamLanguage.define(rust),
  ttl: StreamLanguage.define(turtle),
}
export const language = (lang) => langs[lang] || ebo
export function highlight(text, lang) {
  const escape = (s) => s.replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('>', '&gt;')
  let html = ''
  highlightCode(
    text,
    language(lang).parser.parse(text),
    classHighlighter,
    (s, c) => {
      html += c ? '<span class="' + c + '">' + escape(s) + '</span>' : escape(s)
    },
    () => (html += '\n'),
  )
  return html
}
