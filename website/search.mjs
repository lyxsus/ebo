// Rank headings before body matches. Require every search word, including
// words in different parts of a page title and its subsection.
const symbols = {
  '::': 'vocabulary',
  '?': 'variable',
  $: 'capture',
  '&': 'join',
  '|': 'union',
  '@': 'contract',
  '=>': 'lambda',
  '==': 'equality',
  '->': 'arrow',
  '<:': 'subtype',
  '<<': 'triple term',
  '_:': 'blank node',
}
const fold = (text) => text.normalize('NFKD').replace(/\p{M}/gu, '').toLowerCase()
export function find(pages, raw) {
  const spelling = raw.trim().replace(/^([a-zA-Z]\w*(?:::\w+)*)\(\s*\)$/, '$1')
  const input = fold(spelling)
  if (!input)
    return pages
      .slice(0, 8)
      .map(([k, title, , shelf]) => ({ url: k + '.html', title, shelf, context: '' }))
  const q = Object.hasOwn(symbols, input) ? symbols[input] : input
  const terms = q.split(/\s+/)
  const matches = []
  for (const [key, title, sections, shelf] of pages) {
    const page = fold(title)
    let first = true
    for (const [anchor, heading, s, link, aliases] of sections) {
      const h = fold(heading),
        body = fold(s)
      const exact = aliases?.includes(spelling)
      const qualified = aliases && q.includes('::') && aliases.map(fold)
      let score = first ? 1 : 0
      for (const w of terms) {
        const rank =
          h === w
            ? 95
            : h.startsWith(w)
              ? 55
              : h.includes(w)
                ? 32
                : page.includes(w)
                  ? 22
                  : qualified && qualified.some((path) => path.startsWith(w))
                    ? 30
                    : body.includes(w)
                      ? 6
                      : 0
        if (!rank) {
          score = -1
          break
        }
        score += rank
      }
      if (score >= 0) {
        const index = body.indexOf(q)
        if (index >= 0) score += 3
        if (h === q) score += 55
        // Float32(n) and toFloat32(xs) have different inputs and results.
        // Keep forgiving matches, but respect an exact spelling first.
        if (heading === spelling) score += 12
        if (exact) score += 175
        else if (qualified && qualified.includes(q)) score += 150
        if (h.startsWith(q + '(')) score += 40
        const start = Math.max(0, index - 30)
        const context =
          (start ? '…' : '') +
          s.slice(start, start + 120).trim() +
          (s.length > start + 120 ? '…' : '')
        matches.push({
          key,
          score,
          title: heading || title,
          shelf: shelf + ' / ' + title,
          context,
          url: link || key + '.html' + (anchor ? '#' + anchor : ''),
        })
      }
      first = false
    }
  }
  const perPage = new Map()
  return matches
    .sort((a, b) => b.score - a.score)
    .filter(({ key }) => {
      const n = perPage.get(key) || 0
      if (n >= 3) return false
      perPage.set(key, n + 1)
      return true
    })
    .slice(0, 18)
}
