// SVGs provide the spatial view. Every diagram also returns the result and
// a reading in plain text. Only the finite, build-checked states reach here.
import { fields, topics, policies, profiles, revisions, modes } from './visual-programs.mjs'
const many = (n, word) => n + ' ' + word + (n === 1 ? '' : 's')
const cols = ['lilac', 'peach', 'blue', 'rose']
const cap = (s) => s[0].toUpperCase() + s.slice(1)
const text = (x, y, s, kind = '') => `<text x="${x}" y="${y}" class="${kind}">${s}</text>`
const path = (d, on = true, kind = '') => `<path d="${d}" class="${on ? kind : 'off'}"/>`
const line = (x, y, u, v, on = true, kind = '') => path(`M${x} ${y}L${u} ${v}`, on, kind)
const dot = (x, y, r, kind = 'lilac') => `<circle cx="${x}" cy="${y}" r="${r}" class="${kind}"/>`
const box = (x, y, w, h, kind, r = 8) =>
  `<rect x="${x - w / 2}" y="${y - h / 2}" width="${w}" height="${h}" rx="${r}" class="${kind}"/>`
const chip = (x, y, s, kind = 'soft', w = s.length * 8.6 + 22) =>
  box(x, y, w, 27, kind, 13.5) +
  text(x, y + 4.7, s, kind === 'soft' || kind === 'ghost' ? '' : 'ink')
const map = (n, fn) => Array.from({ length: n }, (_, i) => fn(i)).join('')
const pressed = (label, on, next) =>
  `<button type="button" data-set="${next}" aria-pressed="${on}">${label}</button>`
const toggle = (i, bit, label) => pressed(label, !!(i & bit), i ^ bit)
const options = (labels, index, apply = (j) => j) =>
  labels
    .map(
      (label, j) =>
        `<button type="button" data-set="${apply(j)}" aria-pressed="${j === index}">${label}</button>`,
    )
    .join('')
const slide = (name, value, min, max, step = 1) =>
  `<label>${name}<input type="range" aria-label="${name}" min="${min}" max="${max}" value="${value}" data-step="${step}"><b>${value}</b></label>`
export const pictures = {
  record(i, n) {
    const t = (k) => toggle(i, 1 << k, fields[k])
    const controls = `<pre><span>::</span> = &lt;https://example.org/review/&gt;.

<span>bo</span>: ${t(0)}, ${t(1)} {
    employer ${t(2)}, ${t(3)};
    topic ${t(4)}, ${t(5)}
}.</pre>`
    const svg =
      fields
        .map((s, j) => {
          const y = 17 + j * 33,
            on = i & (1 << j)
          return (
            path(`M44 100 C106 100 80 ${y} 138 ${y} H285`, on, cols[j >> 1]) +
            box(177, y, 84, 27, 'base') +
            text(177, y + 4, ['type', 'employer', 'topic'][j >> 1], on ? '' : 'dim') +
            chip(313, y, s, on ? cols[j >> 1] : 'ghost', 126)
          )
        })
        .join('') +
      dot(37, 100, 24) +
      text(37, 105, 'bo', 'ink')
    return {
      controls,
      svg,
      result: many(n, 'triple'),
      caption:
        n === 0
          ? 'No facts remain. The vocabulary alone adds no edges.'
          : 'Each active word adds one fact about Bo. Crossed-out values are omitted from the source.',
    }
  },
  books(i, [rows, n]) {
    const controls = topics.map((t, k) => toggle(i, 1 << k, t)).join('')
    let svg =
      text(44, 25, 'Reader', 'small') +
      text(185, 25, 'Interest', 'small') +
      text(332, 25, 'Book', 'small')
    for (const [k, y] of [65, 153].entries()) {
      const on = i & (1 << k)
      svg +=
        path(`M44 109 C118 109 92 ${y} 184 ${y} H332`, on, cols[k]) +
        (k ? path('M184 153 C270 153 238 65 332 65', on, 'peach') : '')
    }
    svg += chip(44, 109, 'ada', 'lilac', 74)
    topics.forEach((s, k) => {
      const y = 65 + k * 88,
        book = ['atlas', 'songs'][k]
      svg +=
        chip(185, y, s, i & (1 << k) ? cols[k] : 'ghost', 86) +
        chip(332, y, book, rows.includes(book) ? 'blue' : 'ghost', 86)
    })
    return {
      controls,
      svg,
      result: many(rows.length, 'book') + ' · ' + many(n, 'way') + ' to match',
      caption: [
        'No interests, no matches. Both books are still on the shelf.',
        'Only atlas has a path through maps.',
        'Both books share the music topic with Ada.',
        'Two paths reach atlas. The answer lists each book once.',
      ][i],
    }
  },
  join(i, rows) {
    const controls = options(modes, i)
    let svg =
      text(41, 15, 'Author', 'small') +
      text(145, 15, 'Graphs', 'small') +
      text(242, 15, 'Logic', 'small') +
      text(342, 15, 'Both?', 'small')
    for (const [j, who] of ['bo', 'cy', 'di', 'eli'].entries()) {
      const y = 43 + 44 * j,
        on = rows.includes(who),
        one = who === 'cy'
      const first = who[0] + '1',
        second = who[0] + '2'
      svg +=
        line(42, y, 342, y, on) +
        chip(41, y, who, on ? 'blue' : 'ghost', 66) +
        chip(145, y, first, 'lilac', 62) +
        chip(242, y, j === 0 ? 'b1, b2' : one ? first : second, 'peach', 84) +
        chip(342, y, on ? 'yes' : 'no', on ? 'blue' : 'ghost', 58)
    }
    return {
      controls,
      svg,
      result: many(rows.length, 'author'),
      caption: i
        ? 'Di and Eli now qualify. Their two papers split the topics.'
        : 'Bo and Cy each have one paper with both topics. Bo’s second paper covers logic alone.',
    }
  },
  proof(i, [n, w, local]) {
    const controls = toggle(i, 1, 'graphs') + toggle(i, 2, 'logic') + toggle(i, 4, 'Infer subclass')
    let svg = ''
    const ok = !!(i & 4)
    for (const [j, y] of [39, 110].entries()) {
      const on = !!(i & (1 << j))
      svg +=
        path(`M51 74 C101 74 80 ${y} 151 ${y} H205 Q232 ${y} 250 74 H333`, on, cols[j]) +
        chip(157, y, j ? 'logic' : 'graphs', on ? cols[j] : 'ghost', 95)
    }
    svg +=
      line(51, 165, 238, 165, ok, 'blue') +
      path('M238 165 Q278 165 278 125 V74', ok, 'blue') +
      chip(51, 74, 'b1', 'soft', 70) +
      chip(333, 74, 'bo/b1', local ? 'blue' : 'ghost', 86) +
      chip(51, 165, 'Fellow', 'blue') +
      chip(192, 165, 'Researcher', ok ? 'blue' : 'ghost')
    return {
      controls,
      svg,
      result: n + ' pairs · ' + w + ' witnesses',
      caption: !ok
        ? 'No class proof for Bo. Both of Bo’s papers leave the result, whatever their topics.'
        : local
          ? many(local, 'path') +
            ' for Bo and b1. A single shared topic keeps the pair in the result.'
          : 'No shared topic remains for b1. Bo still has b2.',
    }
  },
  infer(i, [job, fellow, staff]) {
    const controls =
      options(profiles, i % 3, (j) => j + (i >= 3 ? 3 : 0)) +
      pressed('Inverse fact', i >= 3, (i + 3) % 6)
    const svg =
      path('M94 43 H288', job) +
      path('M288 43 V158', fellow, 'peach') +
      path('M288 158 H94', staff, 'blue') +
      chip(94, 43, i < 3 ? 'bo employer lab' : 'lab employs bo', 'lilac', 162) +
      chip(288, 43, 'bo employer lab', job ? 'lilac' : 'ghost', 162) +
      chip(288, 158, 'bo: Fellow', fellow ? 'peach' : 'ghost', 162) +
      chip(94, 158, 'bo: Researcher', staff ? 'blue' : 'ghost', 162) +
      text(94, 81, i < 3 ? 'direct fact' : 'inverseOf', 'small') +
      chip(288, 101, 'domain') +
      text(191, 193, 'subClassOf', 'small')
    return {
      controls,
      svg,
      result: staff ? 'Researcher established' : 'Researcher unproven',
      caption: staff
        ? 'The domain supplies Fellow. The subclass edge supplies Researcher.'
        : !job
          ? 'Only the OWL profile here follows the inverse property.'
          : 'The job is explicit. Without domain inference there is no proof of Fellow.',
    }
  },
  shape(i, [ok, reason]) {
    const max = i < 4 ? 1 : 2
    const controls =
      toggle(i, 1, 'lab') +
      toggle(i, 2, 'west') +
      options(['Max 1', 'Max 2'], max - 1, (j) => j * 4 + (i & 3))
    const n = Number(!!(i & 1)) + Number(!!(i & 2))
    const svg =
      map(2, (j) => {
        const y = 45 + j * 74,
          on = i & (1 << j)
        return (
          path(`M46 86 Q92 ${y} 155 ${y}`, on) +
          chip(160, y, j ? 'west' : 'lab', on ? 'lilac' : 'ghost', 84)
        )
      }) +
      chip(46, 86, 'bo', 'blue', 68) +
      text(299, 24, 'Value slots', 'small') +
      map(
        2,
        (j) =>
          box(298, 60 + j * 50, 130, 34, n > j ? (j < max ? 'peach' : 'rose') : 'ghost') +
          text(
            298,
            65 + j * 50,
            n > j
              ? j < max
                ? 'filled'
                : 'extra'
              : j === 0
                ? 'required'
                : j < max
                  ? 'optional'
                  : 'closed',
            n > j ? 'ink' : '',
          ),
      ) +
      text(190, 180, `${n} found · allowed 1–${max}`)
    return {
      controls,
      svg,
      result: ok ? 'Conforms' : 'Violation',
      caption: ok
        ? 'Bo meets this shape. The policy checks the recorded values.'
        : cap(reason) + '. The report leaves the facts intact.',
    }
  },
  solve(i, answers) {
    const seats = i + 12
    const controls = slide('Guests', seats, 12, 30)
    const X = (x) => 53 + 41 * x,
      Y = (y) => 157 - 26 * y
    let svg = text(195, 195, 'Four-seat tables →', 'small') + text(23, 19, '6×', 'small')
    svg += map(8, (x) => text(X(x), 176, x, 'tiny') + map(6, (y) => dot(X(x), Y(y), 3, 'grid-dot')))
    svg +=
      map(6, (y) => text(24, Y(y) + 4, y, 'tiny')) +
      line(
        X(0),
        Y(seats / 6),
        X(Math.min(7, seats / 4)),
        Y(Math.max(0, (seats - 28) / 6)),
        true,
        'peach',
      )
    svg += answers
      .map(([x, y]) => dot(X(x), Y(y), 9, 'peach') + dot(X(x), Y(y), 3, 'base'))
      .join('')
    return {
      controls,
      svg,
      result: many(answers.length, 'solution'),
      caption: answers.length
        ? '(Fours, sixes) = ' +
          answers.map(([x, y]) => '(' + x + ', ' + y + ')').join(', ') +
          '. Only whole tables count.'
        : 'The line misses every dot. Two even table sizes can never seat an odd total exactly.',
    }
  },
  rank(i, rows) {
    const controls = slide('Revision', i, 0, 5)
    const byName = Object.fromEntries(rows)
    let svg =
      text(45, 20, 'Person', 'small') +
      text(189, 20, 'Eligibility', 'small') +
      text(330, 20, 'Rank', 'small')
    for (const [j, name] of ['bo', 'eli', 'cy', 'di'].entries()) {
      const y = 48 + j * 43,
        rank = rows.findIndex(([n]) => n === name),
        ok = rank >= 0
      const why = ok
        ? 'score ' + byName[name]
        : j === 2 || (i === 2 && j === 0)
          ? '1 paper'
          : 'conflict'
      svg += line(48, y, 188, y, ok, cols[j])
      if (ok)
        svg +=
          path(`M190 ${y} C275 ${y} 248 ${48 + 43 * rank} 330 ${48 + 43 * rank}`, true, cols[j]) +
          chip(330, 48 + 43 * rank, rank + 1 + ' ' + name, cols[j], 85)
      svg +=
        chip(45, y, name, ok ? cols[j] : 'ghost', 70) +
        chip(173, y, why, ok ? 'soft' : 'ghost', 110)
    }
    return {
      controls,
      svg,
      result: revisions[i] + ' · ' + rows.length + ' ranked',
      caption: [
        'Bo has two logic matches and one graphs match. Eli leads.',
        'Bo loses a logic match. Both score zero and Bo now comes first.',
        'Bo has just one paper left. Only Eli reaches the model.',
        'Restoring the two topics brings Bo back below Eli.',
        'Bo shares an employer with the author. No score can overturn this exclusion.',
        'Removing the conflict restores the original ranking.',
      ][i],
    }
  },
  axes(i, n) {
    const reversed = !!(i & 1),
      aligned = !!(i & 2)
    const controls =
      toggle(i, 1, 'Reverse features') +
      options(['By position', 'By name'], Number(aligned), (j) => j * 2 + (i & 1))
    let svg = text(69, 22, 'Weights', 'small') + text(303, 22, 'Features', 'small')
    const swap = reversed && aligned
    svg += map(2, (j) => line(69, 62 + 70 * j, 303, 62 + 70 * (swap ? 1 - j : j), true, cols[j]))
    svg +=
      map(2, (j) => {
        const k = reversed ? 1 - j : j
        return (
          chip(69, 62 + 70 * j, ['art   2', 'math  7'][j], cols[j], 118) +
          chip(303, 62 + 70 * j, ['art   5', 'math  1'][k], cols[k], 118)
        )
      }) + text(190, 190, (reversed && !aligned ? '2 × 1 + 7 × 5' : '2 × 5 + 7 × 1') + ' = ' + n)
    return {
      controls,
      svg,
      result: 'Dot product · ' + n,
      caption: aligned
        ? 'Names determine the pairing. Reordering the features cannot change this score.'
        : reversed
          ? 'The arrays have equal length, but art is now multiplied by math.'
          : 'The current order happens to match. Reverse the features to expose the assumption.',
    }
  },
  pool(i, exact) {
    const a = 1 + (i % 5),
      b = 1 + Math.floor(i / 5),
      x = 55 + (270 * b) / (a + b)
    const controls = slide('Left mass', a, 1, 5) + slide('Right mass', b, 1, 5, 5)
    const svg =
      dot(55, 55, 16 + 4 * a, 'lilac') +
      dot(325, 55, 16 + 4 * b, 'peach') +
      text(55, 60, 2, 'ink') +
      text(325, 60, 8, 'ink') +
      text(190, 59, 'Local means', 'small') +
      line(55, 125, 325, 125) +
      map(7, (j) => line(55 + 45 * j, 119, 55 + 45 * j, 131)) +
      line(190, 125, 190, 160, false) +
      text(190, 184, 'Unweighted 5', 'small') +
      dot(x, 125, 7, 'blue') +
      chip(x, 100, exact, 'blue')
    return {
      controls,
      svg,
      result: 'Merged mean · ' + exact,
      caption:
        a === b
          ? 'With equal mass an ordinary average happens to work. Increase one mass.'
          : 'The answer moves toward the heavier pool. Neither local mean has changed.',
    }
  },
  memory(i, [n, bits, d]) {
    const controls = options(['Read only', 'Insert', 'Insert & remove'], i)
    const sets = Array.from({ length: 16 }, (_, mask) => mask.toString(2).padStart(4, '0')).sort(
      (a, b) => a.split('1').length - b.split('1').length,
    )
    const svg =
      map(16, (j) => {
        const x = 47 + 95 * (j % 4),
          y = 25 + 43 * Math.floor(j / 4)
        const label = i === 2 ? j + 1 : i === 1 ? Math.min(j + 1, 6) : j < 5 ? 1 : 2
        return (
          box(x, y, 88, 35, j < 5 ? 'blue' : 'soft', 7) +
          text(x - 13, y + 4, sets[j], j < 5 ? 'ink tiny' : 'tiny') +
          dot(x + 27, y, 12, 'peach') +
          text(x + 27, y + 4, label, 'ink tiny')
        )
      }) + text(190, 194, '4 bits = 4 employer memberships', 'small')
    return {
      controls,
      svg,
      result: many(n, 'state') + ' · ' + many(bits, 'bit') + ' to encode',
      caption:
        [
          'Blue sets pass. For a single decision, these 16 inputs need only two labels.',
          'The empty set and four singletons need distinct labels. All failing sets can share one.',
          'A future deletion can separate any two sets under some sequence of edits. Every label is distinct.',
        ][i] +
        ' Linear coordinates: ' +
        d +
        '.',
    }
  },
  byte(i, [cells, hex]) {
    const controls = slide('First cell', i % 4, 0, 3) + slide('Last cell', i >> 2, 0, 3, 4)
    const svg = map(4, (j) => {
      const x = 49 + j * 94,
        y = 331 - j * 94
      return (
        path(`M${x} 40 C${x} 90 ${y} 77 ${y} 124`, true, cols[j]) +
        text(x, 13, 'cell ' + j, 'tiny') +
        chip(x, 39, String(cells[j]), cols[j], 53) +
        box(y, 140, 84, 37, cols[j]) +
        text(y, 145, cells[j].toString(2).padStart(2, '0'), 'ink') +
        text(y, 181, 'bits ' + (2 * j + 1) + '–' + 2 * j, 'tiny')
      )
    })
    return {
      controls,
      svg,
      result: '0x' + hex + ' · ' + parseInt(hex, 16) + ' in decimal',
      caption:
        'Read the cells from left to right. The first two bits go on the right of the byte, so changing the first cell by one changes the byte by one. The last cell changes it by 64.',
    }
  },
  trace(i, [event, [before, start], [after, end]]) {
    const controls = slide('Step', i + 1, 1, 24)
    const changed = end.filter((x, j) => x !== start[j]).length
    const svg =
      chip(57, 29, '[' + before.join(', ') + ']', 'lilac', 88) +
      text(120, 33, '→') +
      chip(190, 29, 'event ' + event, 'blue', 98) +
      text(260, 33, '→') +
      chip(323, 29, '[' + after.join(', ') + ']', 'peach', 88) +
      text(190, 76, 'Payload before', 'small') +
      map(16, (j) => {
        const x = 17.5 + j * 23
        const cell = (y, v, kind) =>
          box(x, y, 20, 27, kind, 4) + text(x, y + 4, v, kind === 'soft' ? 'tiny' : 'ink tiny')
        return (
          line(x, 105, x, 154, end[j] !== start[j], 'peach') +
          cell(101, start[j], 'soft') +
          cell(156, end[j], start[j] !== end[j] ? 'peach' : 'soft')
        )
      }) +
      text(190, 192, 'Payload after', 'small')
    return {
      controls,
      svg,
      result: 'Step ' + (i + 1) + ' of 24 · ' + many(changed, 'bit') + ' changed',
      caption:
        'Event ' +
        event +
        ' takes the state from [' +
        before.join(', ') +
        '] to [' +
        after.join(', ') +
        ']. Peach marks positions whose value changed. Equal bits can move without a visible change.',
    }
  },
  toggle(i, [answer, witnesses, packed]) {
    const controls =
      options(['Off', 'On'], i & 1, (j) => (i & 2) + j) +
      options(['Press', 'Hold'], i >> 1, (j) => (i & 1) + 2 * j)
    const svg =
      text(190, 17, 'Stored answers', 'small') +
      text(150, 48, 'Press', 'small') +
      text(270, 48, 'Hold', 'small') +
      text(56, 86, 'Off') +
      text(56, 129, 'On') +
      map(4, (j) => {
        const value = (parseInt(packed, 16) >> j) & 1
        return chip(
          150 + 120 * (j % 2),
          81 + 43 * (j >> 1),
          value ? '1 · on' : '0 · off',
          j === (i >> 1) + 2 * (i & 1) ? 'peach' : 'soft',
          110,
        )
      }) +
      text(190, 180, '0x' + packed + '  →  ' + answer + '  →  ' + many(witnesses, 'source'))
    return {
      controls,
      svg,
      result: cap(answer) + ' · ' + (witnesses === 1 ? '1 witness' : '2 witnesses'),
      caption:
        witnesses === 2
          ? 'Two independent records agree. One bit stores this answer. The source relation keeps both reasons.'
          : 'The lookup uses one of four bits. Select Off and Press together to find two sources for a single answer.',
    }
  },
  route(i, [indices, values]) {
    const controls = options(['One pass', 'Two passes', 'Three passes'], i)
    const x = (j) => 49 + 94 * j
    const svg =
      text(190, 15, 'Original values', 'small') +
      map(4, (j) =>
        path(
          `M${x(indices[j])} 46 C${x(indices[j])} 102 ${x(j)} 80 ${x(j)} 138`,
          true,
          cols[indices[j]],
        ),
      ) +
      map(
        4,
        (j) =>
          chip(x(j), 43, String((j + 1) * 10), indices.includes(j) ? cols[j] : 'ghost', 71) +
          chip(x(j), 142, String(values[j]), cols[indices[j]], 71),
      ) +
      text(190, 188, 'Take indices  [' + indices.join(', ') + ']', 'small')
    return {
      controls,
      svg,
      result: '[' + values.join(', ') + '] · both routes agree',
      caption: i
        ? 'Both branches from 10 read index zero. The lost 20 cannot be recovered from these four outputs.'
        : 'Each input still has one destination. Add a second pass and look for the branch that splits.',
    }
  },
  budget(i, [choice, stats]) {
    const controls =
      slide('Visits per case', (i % 8) + 1, 1, 8) +
      options(['32 bytes', '544 bytes'], i >> 3, (j) => j * 8 + (i % 8))
    const max = Math.max(...stats.map((a) => a[0]))
    const svg =
      text(190, 14, 'Estimated indexed reads', 'small') +
      stats
        .map(([reads, bytes, ok], j) => {
          const y = 44 + j * 56,
            w = (243 * reads) / max
          const label = ['Sequential', 'Direct', 'Dictionary'][j]
          const kind = !ok ? 'ghost' : label.toLowerCase() === choice ? 'peach' : 'soft'
          return (
            text(68, y, label, 'small') +
            text(246, y, bytes + ' B' + (ok ? '' : ' · over budget'), 'tiny') +
            box(22 + w / 2, y + 18, w, 12, kind, 4) +
            text(327, y + 22, reads.toLocaleString('en-US'), 'small')
          )
        })
        .join('')
    return {
      controls,
      svg,
      result: cap(choice) + ' dispatch · ' + (choice === 'direct' ? 544 : 32) + ' bytes',
      caption:
        i < 8
          ? 'Only the sequential plan fits. Raising the budget makes shortcuts possible.'
          : choice === 'direct'
            ? 'The cost of building a shortcut is spread over several uses. Both plans still have to reproduce every step.'
            : 'A single visit cannot repay the work of building the routes. Move to two visits and watch the decision change.',
    }
  },
  mask(i, [weights, outputs]) {
    const last = i % 10,
      masked = i < 10
    const controls =
      slide('Last value', last, 0, 9) +
      options(['Causal mask', 'No mask'], Number(!masked), (j) => j * 10 + last)
    const x = (j) => 83 + 62 * j
    const svg =
      text(28, 22, 'Input', 'small') +
      map(4, (j) => chip(x(j), 17, String([2, 4, 6, last][j]), j === 3 ? 'peach' : 'soft', 52)) +
      text(334, 22, 'Output', 'small') +
      map(4, (row) => {
        const y = 57 + row * 42
        const mixed = weights[row][3] > 0
        return (
          text(28, y + 5, '#' + (row + 1), 'small') +
          map(4, (col) => {
            const w = weights[row][col]
            const kind = !w ? 'ghost' : col === 3 ? 'peach' : 'lilac'
            return (
              box(x(col), y, 52, 33, kind) +
              text(
                x(col),
                y + 5,
                w === 0 ? '–' : w === 1 ? '1' : '1/' + Math.round(1 / w),
                w ? 'ink' : 'dim',
              )
            )
          }) +
          chip(334, y, String(+outputs[row].toFixed(2)), mixed ? 'peach' : 'blue', 74)
        )
      })
    return {
      controls,
      svg,
      result: 'Averages · ' + outputs.map((x) => +x.toFixed(2)).join(' / '),
      caption: masked
        ? 'Only row four can read the last value. Each dash marks a blocked input with zero weight.'
        : 'All four rows can read the last value. Even row one now depends on the end of the sequence.',
    }
  },
  predict(i, [prefix, scores, chosen, complete]) {
    const step = 1 + (i % 6)
    const controls = slide('Step', step, 1, 6) + slide('Second input ID', prefix[1], 0, 3, 6)
    const svg =
      text(190, 14, 'Prompt  →  previous choices  →  next ID', 'small') +
      map(complete.length, (j) => {
        const x = 190 + (j - (complete.length - 1) / 2) * 45
        return chip(
          x,
          41,
          String(complete[j]),
          j < 2 ? 'lilac' : j === prefix.length ? 'peach' : 'soft',
          36,
        )
      }) +
      map(4, (j) => {
        const y = 81 + 33 * j
        const width = Math.max(1, (scores[j] / Math.max(...scores)) * 220)
        return (
          text(28, y + 5, 'ID ' + j, 'small') +
          box(65 + width / 2, y, width, 16, j === chosen ? 'peach' : 'soft', 5) +
          text(333, y + 5, scores[j].toFixed(3), j === chosen ? 'peach' : '')
        )
      })
    return {
      controls,
      svg,
      result: 'Step ' + step + ' · append ID ' + chosen,
      caption:
        'After [' +
        prefix.join(', ') +
        '], ID ' +
        chosen +
        ' has the highest score. ' +
        (step < 6
          ? 'Move one step ahead to use it in the next prediction.'
          : 'The list now holds two input IDs and six predictions.'),
    }
  },
  draw(i, [k, p, picked, replay, greedy]) {
    const seed = i % 8
    const controls =
      slide('Seed', seed, 0, 7) +
      options(['Top 4', 'Top 2'], (i >> 3) & 1, (j) => (i & ~8) + j * 8) +
      options(['p = 1', 'p = 0.5'], i >> 4, (j) => (i & ~16) + j * 16)
    const left = k * p
    const svg =
      text(190, 14, 'Equal scores · lowest ID first', 'small') +
      map(4, (j) => {
        const x = 49 + 94 * j
        return (
          chip(x, 42, 'ID ' + j, j < k ? 'lilac' : 'ghost', 78) +
          line(x, 58, x, 86, j < left, 'blue') +
          chip(x, 102, j < left ? 100 / left + '%' : 'out', j < left ? 'blue' : 'ghost', 78) +
          (j === picked ? path('M' + x + ' 119 Q' + x + ' 144 190 151', true, 'peach') : '')
        )
      }) +
      chip(190, 165, 'Draw ID ' + picked, 'peach', 110) +
      text(190, 198, 'Replay ' + replay + '   ·   Greedy ' + greedy, 'small')
    return {
      controls,
      svg,
      result: many(left, 'candidate') + ' · draw ID ' + picked,
      caption:
        'Top-k keeps ' +
        k +
        ' tied scores. The cutoff then keeps ' +
        (p === 1 ? 'all of them' : 'the first half') +
        '. ' +
        (left === 1
          ? 'Every seed must now pick ID 0.'
          : 'Each remaining ID has a ' + 100 / left + '% chance.'),
    }
  },
  code(i, [value, n, p]) {
    const x = 3 + i
    const controls = slide('x', x, 3, 11)
    const svg =
      path('M45 96 Q70 42 135 42 L225 96 L135 150 Q70 150 45 96', true, 'lilac') +
      line(225, 96, 329, 96, true, 'peach') +
      chip(45, 96, 'x = ' + x, 'lilac', 78) +
      chip(135, 42, x + '', 'soft', 60) +
      chip(135, 150, x + '', 'soft', 60) +
      chip(225, 96, '+ → ' + 2 * x, 'blue', 79) +
      chip(329, 96, '×3 → ' + 6 * x, 'peach', 97) +
      text(135, 101, 'reuse', 'small') +
      text(299, 163, 6 * x + ' == 42')
    return {
      controls,
      svg,
      result: String(value) + ' · ' + n + ' instructions',
      caption:
        p +
        ' proof steps checked. ' +
        (value
          ? 'Both reads use 7. The comparison succeeds.'
          : 'A false comparison can still have a verified compilation.'),
    }
  },
}
