// Each position has a small, closed input domain. The site build runs every
// position with Ebo. The playground reconstructs the same editable source
// from the bookmark, never arbitrary code from a URL.
const ns = ':: = <https://example.org/review/>.'
const term = (s) => s.split('/').pop()
const picks = (names, mask) => names.filter((_, i) => mask & (1 << i))
const list = (names, mask) => picks(names, mask).join(', ')
export const topics = ['maps', 'music']
export const fields = ['Researcher', 'Reviewer', 'lab', 'west', 'graphs', 'logic']
export const revisions = [
  'Original',
  'Drop logic',
  'Drop graphs',
  'Restore topics',
  'Add conflict',
  'Clear conflict',
]
export const policies = ['snapshot', 'insert', 'mutable']
export const profiles = ['none', 'rdfsClosure', 'owlRL']
export const modes = ['One paper', 'Allow different papers']
const dataset = (source) => ({ mode: 'dataset', source })
function replay(files, uses, bytes, length) {
  const input = JSON.parse(files['controller.json'])
  input.events = input.events.slice(0, length)
  const source =
    '{\n' +
    Object.entries({ ...input, uses, bytes })
      .map(([k, v]) => '  "' + k + '": ' + JSON.stringify(v).replaceAll(',', ', '))
      .join(',\n') +
    '\n}'
  return { path: 'controller.json', mode: 'skill', source }
}
const subject = (name, field, values) => (values ? name + ' { ' + field + ' ' + values + ' }.' : '')
function record(mask) {
  const types = list(fields.slice(0, 2), mask)
  const props = ['employer', 'topic']
    .map((p, i) => {
      const s = list(fields.slice(2 + 2 * i, 4 + 2 * i), mask >> (2 + 2 * i))
      return s && p + ' ' + s
    })
    .filter(Boolean)
  return dataset(
    ns +
      (mask
        ? '\nbo' +
          (types ? ': ' + types : '') +
          (props.length ? ' { ' + props.join('; ') + ' }' : '') +
          '.'
        : ''),
  )
}
const rowKeys = (rows) => rows.keys.map(([key]) => term(key))
export const scenes = {
  record: {
    title: 'One record, six facts',
    guide: 'data',
    count: 64,
    initial: 63,
    hint: 'Switch off any underlined value. Which edges disappear?',
    program: record,
    read: (r) => Number.parseInt(r.summary),
  },
  books: {
    title: 'A book worth reading',
    guide: 'intro',
    count: 4,
    initial: 3,
    hint: 'Choose Ada’s interests. Can one book match twice?',
    program: (mask) => ({
      source: `:: = <https://example.org/books/>.
shelf = graph {
    ${subject('ada', 'likes', list(topics, mask)) || '# No interests recorded.'}
    atlas { topic maps, music }.
    songs topic music.
}.
picks = pattern(?book) {
    ada likes ?topic.
    ?book topic ?topic.
}.
books = match(snapshot(shelf), picks).
why(books, book: atlas).`,
    }),
    read: (_, v) => [rowKeys(v.books), v.books.witness_count],
  },
  join: {
    title: 'One paper or several?',
    guide: 'patterns',
    count: 2,
    initial: 0,
    hint: 'Keep the paper in the join, then let each topic choose a paper.',
    program: (any) => ({
      source: `${ns}
ctx = snapshot(load("./review.ttl"), infer: subclass).
onTopic(t) = pattern(?r, ?w) {
    ?w { author ?r; topic $t }.
}.
both = ${any ? 'project(onTopic(graphs), ?r) & project(onTopic(logic), ?r)' : 'project(onTopic(graphs) & onTopic(logic), ?r)'}.
pool = pattern(?r) { q optedIn ?r. }.
rows = match(ctx, pool & both).`,
    }),
    read: (_, v) => rowKeys(v.rows),
  },
  proof: {
    title: 'Two reasons, one answer',
    guide: 'review',
    count: 8,
    initial: 7,
    hint: 'Remove one topic from b1. Then remove the other.',
    program: (mask) => {
      const drop = list(['graphs', 'logic'], ~mask)
      const base = 'snapshot(load("./review.ttl")' + (mask & 4 ? ', infer: subclass' : '') + ')'
      return {
        source: `${ns}
ctx = ${drop ? 'remove(' + base + ', graph { b1 { topic ' + drop + ' }. })' : base}.
works = pattern(?r, ?w) {
    q { optedIn ?r; topic ?t }.
    ?r: Researcher.
    ?w { author ?r; topic ?t }.
}.
rows = match(ctx, works).
why(rows, r: bo, w: b1).`,
      }
    },
    read: (r, v) => [
      v.rows.keys.length,
      v.rows.witness_count,
      r.json.observations[0].witnesses.length,
    ],
  },
  infer: {
    title: 'Follow an inference',
    guide: 'reasoning',
    count: 6,
    initial: 5,
    hint: 'Change the rule profile or reverse the original fact.',
    program: (i) => ({
      source: `${ns}
rdfs:: = <http://www.w3.org/2000/01/rdf-schema#>.
owl:: = <http://www.w3.org/2002/07/owl#>.
g = graph {
    ${i < 3 ? 'bo employer lab' : 'lab employs bo'}.
    employs owl::inverseOf employer.
    employer rdfs::domain Fellow.
    Fellow rdfs::subClassOf Researcher.
}.
s = snapshot(g${i % 3 ? ', infer: ' + profiles[i % 3] : ''}).
jobs = match(s, pattern(?r) { ?r employer lab. }).
fellows = match(s, pattern(?r) { ?r: Fellow. }).
staff = match(s, pattern(?r) { ?r: Researcher. }).
why(staff, r: bo).`,
    }),
    read: (_, v) => [v.jobs, v.fellows, v.staff].map((x) => x.keys.length),
  },
  shape: {
    title: 'A rule for the directory',
    guide: 'validation',
    count: 8,
    initial: 3,
    hint: 'Bo needs at least one employer. Edit the record or the limit.',
    program: (i) => ({
      source: `${ns}
sh:: = <http://www.w3.org/ns/shacl#>.
facts = graph {
    bo: Person.
    ${subject('bo', 'employer', list(['lab', 'west'], i)) || '# No employers recorded.'}
}.
policy = graph {
    check: sh::NodeShape {
        sh::targetNode bo;
        sh::property {
            sh::path employer;
            sh::minCount 1;
            sh::maxCount ${i < 4 ? 1 : 2}
        }
    }.
}.
report = validate(snapshot(facts), snapshot(policy)).`,
    }),
    read: (_, v) => [v.report.conforms, v.report.results[0]?.message || 'All constraints met'],
  },
  solve: {
    title: 'Exactly enough seats',
    guide: 'solving',
    count: 19,
    initial: 12,
    hint: 'Mix tables for four and six. Can you seat 25 with no gaps?',
    program: (i) => ({
      source: `room = (?x in 0..7) & (?y in 0..5).
full = 4 * ?x + 6 * ?y == ${12 + i}.
tables = solve(room & full).`,
    }),
    read: (_, v) => (v.tables.complete ? v.tables.answers.map((a) => [a['?x'], a['?y']]) : null),
  },
  rank: {
    title: 'A shortlist in motion',
    guide: 'live',
    count: 6,
    initial: 0,
    hint: 'Step through six revisions. Who gets scored on each one?',
    program: (i, files) => ({
      path: 'ui/live.ebo',
      host: 'rank',
      source: files['ui/live.ebo'] + '\nselectedRevision = show(w' + i + ', f' + i + ').\n',
      select: 'selectedRevision',
    }),
    read: (_, v) => v.selectedRevision.items.map((row) => [term(row.key[1]), row.score]),
  },
  axes: {
    title: 'Which columns line up?',
    guide: 'planning',
    count: 4,
    initial: 1,
    hint: 'Reverse the features. Compare pairing by position and by name.',
    program: (i) => ({
      source: `weights = keyed(["art", "math"], [2, 7]).
features = keyed(${i & 1 ? '["math", "art"], [1, 5]' : '["art", "math"], [5, 1]'}).
result = ${i & 2 ? 'dot(weights, align(features, keys(weights)))' : 'dot(values(weights), values(features))'}.`,
    }),
    read: (_, v) => v.result,
  },
  pool: {
    title: 'Merge two attention pools',
    guide: 'neural',
    count: 25,
    initial: 2,
    hint: 'Keep the local means fixed at 2 and 8. Change their weights.',
    program: (i) => ({
      source: `:: = <urn:pool:>.
meanOf(s, v) = dot(map(exp, s), v) / sum(map(exp, s)).
plan = compilePool(meanOf).
chunks = [[[a, ${1 + (i % 5)}, 2]], [[b, ${1 + Math.floor(i / 5)}, 8]]].
merged = executeWeights(plan, chunks).
exact = answer(merged).
checked = verifyWeights(plan, chunks, merged).`,
    }),
    read: (_, v) => (v.checked ? String(v.exact) : null),
  },
  memory: {
    title: 'How much must we keep?',
    guide: 'checked-discovery',
    count: 3,
    initial: 0,
    hint: 'At most one of four employers is allowed. Which edits come next?',
    program: (i) => ({
      source: `${ns}
keys = [west, lab, east, north].
accepts(s) = count(s) <= 1.
plan = discover(accepts, keys, edits: "${policies[i]}").`,
    }),
    read: (_, v) =>
      v.plan.status === 'verified' ? [v.plan.states, v.plan.bits, v.plan.dimensions] : null,
  },
  code: {
    title: 'A program with a proof',
    guide: 'verified-compiler',
    count: 9,
    initial: 4,
    hint: 'Change x. Trace both uses of the same definition.',
    program: (i) => ({
      mode: 'scalar',
      source: `twice = x + x.
x = ${3 + i}.
twice * 3 == 42.`,
    }),
    read: (r) => [r.value, r.instructions, r.steps],
  },
  byte: {
    title: 'Four numbers in a byte',
    guide: 'binary',
    count: 16,
    initial: 12,
    hint: 'Each cell takes two bits. Change the first and last values.',
    program: (i) => ({
      source: `grid = UInt2[[${i % 4}, 1], [2, ${i >> 2}]].
cells = toList(grid).
packed = toHex(tensorBytes(grid)).`,
    }),
    read: (_, v) => [v.cells.flat(), v.packed],
  },
  trace: {
    title: 'Inside a controller',
    guide: 'skills',
    count: 24,
    initial: 0,
    action: 'Edit replay',
    hint: 'Step through a stream of events. Watch the state and the sixteen bits.',
    program: (i, files) => replay(files, 8, 544, i + 1),
    read: (r, _, program) => {
      const { steps } = r.json.reference
      const { events, state, payload } = JSON.parse(program.source)
      return [events.at(-1), steps.at(-2) || [state, payload], steps.at(-1)]
    },
  },
  toggle: {
    title: 'A switch with evidence',
    guide: 'packing',
    count: 4,
    initial: 0,
    hint: 'Choose the initial state and a signal. How many records back the answer?',
    program: (i, files) => {
      const prior = i & 1 ? 'on' : 'off',
        signal = i & 2 ? 'hold' : 'press'
      const answer = i & 2 ? prior : i & 1 ? 'off' : 'on'
      return {
        path: 'binary/lookup.ebo',
        source: files['binary/lookup.ebo']
          .replace('lookup(table, [off, press])', `lookup(table, [${prior}, ${signal}])`)
          .replace(
            /why\(records,.*\)\./,
            `why(records, before: ${prior}, event: ${signal}, after: ${answer}).`,
          ),
      }
    },
    read: (r, v) =>
      v.checked && r.json.observations[0].present
        ? [term(v.answer[0]), r.json.observations[0].witnesses.length, v.packed]
        : null,
  },
  route: {
    title: 'Three passes or one',
    guide: 'packing',
    count: 3,
    initial: 0,
    hint: 'Add one selection at a time. Which numbers reach the output?',
    program: (i) => ({
      source: `bank = UInt2[[2, 0, 3, 1], [1, 1, 0, 2], [3, 0, 1, 2]].
x = [10, 20, 30, 40].
route = discoverGather(bank, [${[0, 1, 2].slice(0, i + 1).join(', ')}]).
indices = toList(route).
result = x[route].
original = x${['[bank[0]]', '[bank[1]]', '[bank[2]]'].slice(0, i + 1).join('')}.
checked = result == original.`,
    }),
    read: (_, v) => (v.checked ? [v.indices, v.result] : null),
  },
  budget: {
    title: 'Is a shortcut worth storing?',
    guide: 'packing',
    count: 16,
    initial: 8,
    action: 'Edit replay',
    hint: 'Forecast visits per case and change the space available for shortcuts.',
    program: (i, files) => replay(files, 1 + (i % 8), i < 8 ? 32 : 544),
    read: (r) => [
      r.json.plan.dispatch,
      r.json.search.alternatives.map((a) => [a.indexedReads, a.payloadBytes, a.withinBudget]),
    ],
  },
  mask: {
    title: 'Can the future change the past?',
    guide: 'transformers',
    count: 20,
    initial: 8,
    hint: 'Change the last value. Which of the four averages move?',
    program: (i) => ({
      source: `scores = Float32[
  [0, 0, 0, 0],
  [0, 0, 0, 0],
  [0, 0, 0, 0],
  [0, 0, 0, 0]
].
inputs = Float32[[2], [4], [6], [${i % 10}]].
weights = softmax(${i < 10 ? 'causalMask(scores)' : 'scores'}).
matrix = toList(weights).
outputs = toList(weights @ inputs).`,
    }),
    read: (_, v) => [v.matrix, v.outputs.flat()],
  },
  predict: {
    title: 'Feed a prediction back',
    guide: 'transformers',
    count: 24,
    initial: 6,
    hint: 'Advance one step. The winning ID joins the input for the next prediction.',
    program: (i) => ({
      source: `...std::nn::prelude.
decoder = src::"./transformers/greedy.ebo".
prompt = [0, ${Math.floor(i / 6)}].
prefix = iterate(prompt, ${i % 6}, decoder::step).
last = decoder::forward(prefix)[count(prefix) - 1].
scores = toList(last).
chosen = argmax(last).
complete = decoder::step(prefix, ${i % 6}).`,
    }),
    read: (_, v) => [v.prefix, v.scores, v.chosen, v.complete],
  },
  draw: {
    title: 'Same seed, different choices',
    guide: 'transformers',
    count: 32,
    initial: 0,
    hint: 'Four tokens have equal scores. Change the filters while keeping the seed fixed.',
    program: (i) => ({
      source: `scores = Float32[0, 0, 0, 0].
k = ${i & 8 ? 2 : 4}.
p = ${i & 16 ? 0.5 : 1}.
seed = ${i % 8}.
draw(s) = sampleToken(scores, 1, k, p, s).
picked = draw(seed).
replay = draw(seed).
greedy = argmax(scores).`,
    }),
    read: (_, v) => [v.k, v.p === 'decimal(1/2)' ? 0.5 : v.p, v.picked, v.replay, v.greedy],
  },
}
export const sceneNames = Object.keys(scenes)
export const sceneLink = (key, i) => 'viz/' + key + '/' + i
export function visualExample(key, i, files) {
  const scene = scenes[key]
  return {
    mode: 'program',
    host: 'none',
    path: key + '.ebo',
    label: scene.title,
    note: scene.hint,
    ...scene.program(i, files),
  }
}
