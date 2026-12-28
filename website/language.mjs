import { StreamLanguage } from '@codemirror/language'
import { classHighlighter, highlightCode } from '@lezer/highlight'
import { shell } from '@codemirror/legacy-modes/mode/shell'
import { rust } from '@codemirror/legacy-modes/mode/rust'
import { turtle } from '@codemirror/legacy-modes/mode/turtle'

const name = String.raw`[\p{L}_][\p{L}\d_-]*`
const re = (source) => new RegExp('^(?:' + source + ')', 'u')
const word = re(name)
const declaration = re(String.raw`(?:class|property|datatype|enum)(?=\s+(?:(?:${name})?::)?${name}\s*(?:[:.{=]|->|as\b))`)
const prefix = re(String.raw`(?:${name})?::`)
const subject = re(String.raw`${name}(?=\s*:(?!:))`)
// A name that starts a statement and has a value after it: the property of a fact.
const field = re(
  String.raw`(?!(?:import|pub|graph|shape|pattern|rule|forall|exists|if|else|when|why|whyNot|solve|load|snapshot|reduce|otherwise|match|for|true|false)\b)` +
    String.raw`(?:${name}(?=\s+(?!(?:in|implies|as|if|when|for)\b)(?:[\p{L}\d_"\[{?$]|<[^<>\s]+>))|[a-z]+[A-Z][a-z]*(?=\s*$))`,
)

function token(stream, state) {
  if (stream.match(/^#.*/)) return 'comment'
  if (stream.match(/^"(?:[^"\\]|\\.)*"?/)) return state.documentation ? 'comment' : 'string'
  if (stream.match(/^<[^<>\s]+>/)) return 'link'
  if (stream.match(/^[?$][\p{L}_][\p{L}\d_-]*/u)) return 'variableName.special'
  if (stream.match(/^_:[\w-]+/)) return 'atom'
  if (stream.match(/^\d+(?:\.\d+)?(?:[eE][+-]?\d+)?/)) return 'number'
  if (stream.match(/^(?:true|false)\b/)) return 'bool'
  // `then` is contextual. Only color it as a delimiter when the same line
  // has the conditional shape, leaving `then`, `then(...)`, and fields intact.
  const conditionalThen = /\bif\s+.+?\s+then\s+.+?\s+else\s+.+?(?=$|[;.])/u.exec(stream.string)
  if (conditionalThen) {
    const thenAt = conditionalThen.index + conditionalThen[0].indexOf(' then ') + 1
    if (stream.pos === thenAt && stream.match(/^then\b/)) return 'keyword'
  }
  if (state.start && stream.match(declaration)) return 'keyword'
  if (stream.match(prefix)) return 'namespace'
  if (state.declaring && stream.match(word)) return 'variableName.definition'
  if (state.start && stream.match(subject)) return 'variableName.definition'
  if (state.start && stream.match(field)) return 'labelName'
  if (
    stream.match(
      /^(?:graph|import|pub|self|shape|pattern|match|in|implies|forall|exists|rule|why|whyNot|solve|snapshot|load|if|else|reduce)\b/,
    )
  )
    return 'keyword'
  if (stream.match(/^[\p{L}_][\p{L}\d_-]*(?=\s*\()/u)) return 'propertyName'
  if (stream.match(/^[A-Z][\w-]*/)) return 'typeName'
  if (stream.match(word)) return 'variableName'
  if (stream.match(/^(?:\.\.\.|[=+*/:<>!@|&^?-]+)/)) return 'operator'
  stream.next()
  return null
}

const ebo = StreamLanguage.define({
  name: 'ebo',
  // start: a statement can begin here. documentation: after `comment`.
  startState: () => ({ start: true, declaring: false, documentation: false }),
  token(stream, state) {
    if (stream.eatSpace()) return null
    const style = token(stream, state)
    const text = stream.current()
    if (style === 'comment' && text.startsWith('#')) return style
    // A prefix leaves the name after it where the prefix stood.
    if (style === 'namespace') return style
    state.declaring = style === 'keyword' && /^(?:class|property|datatype|enum)$/.test(text)
    state.documentation = style === 'labelName' && text === 'comment'
    state.start = /[{;.]$/.test(text) && style === null
    return style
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
