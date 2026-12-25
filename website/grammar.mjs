// Edits to copies of Ebo's own lexer and parser, for the post on how Ebo reads
// itself. The page, the build and the tests share this file.

// The rows of `binding` in parser.ebo that a reader can move, loosest first.
export const names = {
  Pipe: '|',
  Amp: '&',
  Compare: '<  >  ==',
  Range: '..',
  Plus: '+  -',
  Star: '*  /  @',
  Caret: '^',
}
const row = /^ {4}(k == "(\w+)".*) => \[(\d+), (\d+)\];$/

export function ranks(parser) {
  const start = parser.indexOf('\nbinding(k) = if {')
  const found = parser
    .slice(start, parser.indexOf('\n}.', start))
    .split('\n')
    .flatMap((line) => {
      const [, test, kind, left, right] = line.match(row) ?? []
      return names[kind] ? [{ kind, test, left: +left, right: +right }] : []
    })
  if (start < 0 || found.length !== Object.keys(names).length) throw Error('The ranks in parser.ebo have changed')
  return found
}

// Put one row elsewhere and number the rows again. Each row starts where the
// one below it ends, as in parser.ebo.
export function move(rows, from, to, original) {
  const order = rows.filter((_, i) => i !== from)
  order.splice(to, 0, rows[from])
  return order.map((r, i) => {
    const home = original[i]
    if (home.kind === r.kind) return home
    const left = original[0].left + i
    return { ...r, left, right: r.kind === 'Caret' ? left : left + 1 }
  })
}

// The parser names the ranks that refuse a chain, so they follow their rows.
const chain = 'power[0] == 6 | power[0] == 7'

export function ranked(parser, rows) {
  for (const { kind, test, left, right } of rows)
    parser = parser
      .split('\n')
      .map((line) => (line.match(row)?.[2] === kind ? `    ${test} => [${left}, ${right}];` : line))
      .join('\n')
  const at = (kind) => rows.find((r) => r.kind === kind).left
  return once(parser, chain, `power[0] == ${at('Compare')} | power[0] == ${at('Range')}`)
}

const once = (text, find, insert) => {
  if (text.split(find).length !== 2) throw Error('Ebo has changed: ' + find)
  return text.replace(find, () => insert)
}
const quote = JSON.stringify

// What `written` puts in place of the operator.
export const meanings = {
  apply: { label: 'right(left)', ebo: 'join([right, "(", left, ")"], "")' },
  remainder: { label: 'left - right * floor(left / right)', ebo: 'join(["(", left, " - ", right, " * floor(", left, " / ", right, "))"], "")' },
  max: { label: 'max(left, right)', ebo: 'join(["max(", left, ", ", right, ")"], "")' },
  both: { label: 'concat(left, right)', ebo: 'join(["concat(", left, ", ", right, ")"], "")' },
}
export const symbolRule = /^[!%&*+\-/<=>?@^|~]{1,3}$/

// Three lines teach the lexer and the parser a new operator.
export function operator(files, symbol, rank) {
  const pattern = symbol.replace(/[\\.+*?()|[\]{}^$]/g, '\\$&')
  const lines = {
    pattern: `        rule([${quote(pattern + '|<<\\(').slice(0, -1)}`,
    name: `    text == ${quote(symbol)} => "New";`,
    rank: `    k == "New" => [${rank[0]}, ${rank[1]}];`,
  }
  let lexer = once(files['lexer.ebo'], '        rule(["<<\\\\(', lines.pattern)
  lexer = once(lexer, 'punct(text) = if {\n', 'punct(text) = if {\n' + lines.name + '\n')
  const parser = once(files['parser.ebo'], 'binding(k) = if {\n', 'binding(k) = if {\n' + lines.rank + '\n')
  return { files: { ...files, 'lexer.ebo': lexer, 'parser.ebo': parser }, lines }
}

// Give a program its input, which it holds in definitions of one line.
export function fill(program, values) {
  for (const [name, value] of Object.entries(values)) {
    const line = program.split('\n').find((l) => l.startsWith(name + ' = ') || l.startsWith(name + '('))
    program = once(program, line + '\n', line.slice(0, line.indexOf(' = ')) + ' = ' + value + '.\n')
  }
  return program
}

export const job = (files, name, values, select = 'result') => {
  const source = fill(files[name], values)
  return { mode: 'program', host: 'none', path: name, select, source, files: { ...files, [name]: source } }
}
export const plain = (source, select = 'result') => ({ mode: 'program', host: 'none', path: 'scratch.ebo', select, source, files: {} })

export const lineOf = (text, at) => new TextEncoder().encode(text).slice(0, at).filter((b) => b === 10).length

export function digest(text) {
  let h = 2166136261
  for (let i = 0; i < text.length; i++) h = Math.imul(h ^ text.charCodeAt(i), 16777619)
  return (h >>> 0).toString(16)
}

const esc = (s) => String(s).replace(/[&<>"]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' })[c])

// A drawing of how an expression is grouped.
export function drawTree(tree) {
  let x = 0
  let deepest = 0
  const lines = []
  const marks = []
  const place = (node, depth) => {
    deepest = Math.max(deepest, depth)
    const label = node.op.length > 22 ? node.op.slice(0, 21) + '…' : node.op
    const wide = Math.max(38, label.length * 9.7 + 22)
    const y = 24 + depth * 62
    let at
    if (node.sides.length) {
      const [a, b] = node.sides.map((side) => place(side, depth + 1))
      at = (a + b) / 2
      for (const to of [a, b]) lines.push(`<path d="M${at} ${y}L${to} ${y + 62}"/>`)
    } else {
      at = x + wide / 2
      x += wide + 16
    }
    marks.push(
      `<g class="${node.sides.length ? 'op' : 'leaf'}"><rect x="${at - wide / 2}" y="${y - 18}" width="${wide}" height="36" rx="${node.sides.length ? 18 : 8}"/><text x="${at}" y="${y + 6}">${esc(label)}</text></g>`,
    )
    return at
  }
  place(tree, 0)
  const width = Math.max(x - 16, 40)
  const height = 48 + deepest * 62
  return `<svg viewBox="0 0 ${width} ${height}" width="${width}" height="${height}" role="img" aria-label="How the expression is grouped">${lines.join('')}${marks.join('')}</svg>`
}

// Rows are listed tightest first, the way that a reader looks for them.
export const ladder = (rows, original) =>
  [...rows]
    .reverse()
    .map(({ kind, left, right }, i) => {
      const moved = original.find((r) => r.kind === kind).left !== left
      const label = names[kind].replace(/\s+/g, ' ')
      return `<li data-kind="${kind}"${moved ? ' class="moved"' : ''}><span class="grip" aria-hidden="true">⠿</span><b>${esc(names[kind])}</b><code>[${left}, ${right}]</code><button type="button" data-by="1" aria-label="Move ${esc(label)} up, to bind tighter"${i === 0 ? ' disabled' : ''}>↑</button><button type="button" data-by="-1" aria-label="Move ${esc(label)} down, to bind looser"${i === rows.length - 1 ? ' disabled' : ''}>↓</button></li>`
    })
    .join('')

const table = (rows) =>
  `<div class="ranks"><p class="hint">Tightest first. Drag a row or use its arrows.</p><ol>${ladder(rows, rows)}</ol><button type="button" class="reset" disabled>Put them back</button></div>`

export const samples = ['2 + 3 * 4', '10 - 2 * 3 ^ 2', '1 + 2 < 4 & 5 > 4', '-2 ^ 2']
// Each puts one row right below another.
export const selfMoves = [
  ['* below +', 'Star', 'Plus'],
  ['& above ==', 'Amp', 'Range'],
  ['+ below ==', 'Plus', 'Compare'],
]

export const starts = {
  apply: { symbol: '|>', rank: [1, 2], source: '...std::prelude.\ndouble(x) = 2 * x.\nresult = [1, 2, 3] |> sum |> double.' },
  remainder: { symbol: '%', rank: [9, 10], source: '...std::prelude.\n{ floor } = std::math.\nhour = 22.\nresult = (hour + 5) % 24.' },
  max: { symbol: '<+>', rank: [8, 9], source: '...std::prelude.\nresult = 3 <+> 7 <+> 5.' },
  both: { symbol: '++', rank: [8, 9], source: '...std::prelude.\n...std::collections.\nresult = [1] ++ [2, 3] ++ [4].' },
}

export const figures = {
  rank: ({ rows, tree, text, answer }) => `<figure class="grammar breakout" data-grammar="rank">
<div class="columns">${table(rows)}
<div class="stage"><label>Expression<input type="text" value="${esc(samples[0])}" spellcheck="false" autocapitalize="off" autocomplete="off"></label>
<p class="chips">${samples.map((s) => `<button type="button">${esc(s)}</button>`).join('')}</p>
<div class="tree">${drawTree(tree)}</div>
<p class="reads"><span>Read as</span><code>${esc(text)}</code></p>
<p class="answer"><span>Answer</span><output aria-live="polite">${esc(answer)}</output></p></div></div>
<figcaption>The numbers are the ones in <a href="crates/ebo-runtime/src/lang/parser.ebo">parser.ebo</a>. Your copy of the parser reads the expression, and ordinary Ebo works out the answer.</figcaption></figure>`,
  operator: ({ lines, text, answer }) => `<figure class="grammar breakout" data-grammar="operator">
<div class="columns"><div class="ranks"><div class="fields"><label>Symbol<input type="text" name="symbol" value="|&gt;" maxlength="3" spellcheck="false" autocapitalize="off" autocomplete="off"></label>
<label>Means<select>${Object.entries(meanings).map(([key, { label }]) => `<option value="${key}">${esc(label)}</option>`).join('')}</select></label></div>
<p class="hint">What changes in the lexer and the parser</p><pre class="added"><code>${esc(lines)}</code></pre></div>
<div class="stage"><label>A program in your language<textarea rows="5" spellcheck="false" autocapitalize="off">${esc(starts.apply.source)}</textarea></label>
<p class="hint">Written as ordinary Ebo</p><pre class="becomes"><code>${esc(text)}</code></pre>
<p class="answer"><span>Answer</span><output aria-live="polite">${esc(answer)}</output></p></div></div>
<figcaption>Pick another symbol or meaning, or change the program.</figcaption></figure>`,
  self: ({ rows, tokens }) => `<figure class="grammar breakout" data-grammar="self">
<div class="columns">${table(rows)}
<div class="stage"><p class="chips">${selfMoves.map(([label], i) => `<button type="button" data-move="${i}">${esc(label)}</button>`).join('')}</p>
<div class="light" data-state="same" role="status"><i></i><div><b>It reads itself</b><p>All ${tokens.toLocaleString('en')} tokens of parser.ebo, grouped as before.</p></div></div>
<pre class="broken" hidden><code></code></pre>
<button type="button" class="explicit" hidden>Write every group out</button></div></div>
<figcaption>Each move changes a copy of parser.ebo. That copy then reads its own source.</figcaption></figure>`,
}
export const added = (lines) => [lines.pattern.trim() + '|…"])', lines.name.trim(), lines.rank.trim()].join('\n')
export const shown = (output) => output.trim().replace(/^result = /, '')
