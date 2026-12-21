// Standalone programs for reference entries the repository tour does not call.
export function referenceExamples(files) {
  const make = (label, source, host = 'none') => ({
    label,
    source,
    host,
    path: 'reference.ebo',
    mode: 'program',
  })
  return {
    bytes: make(
      'Pack and reshape bytes',
      `a = hex("00010203").
b = base64("AAECAw==").
same = a == b.
matrixData = tensor("UInt8", [2, 2], a).
rows = tensor("UInt8", [[0, 1], [2, 3]]).
flat = reshape(matrixData, [4]).
first = slice(flat, 0, 2).
columns = gather(rows, [1, 0], 1).
facts = [dtype(rows), shapeOf(rows), byteLength(rows)].
encoded = [toBase64(a), toHex(tensorBytes(rows))].
read = [toList(first), toList(columns)].`,
    ),
    axes: make(
      'A two-axis table',
      `people = axis("reader", ["Ada", "Bo"]).
topics = axis("subject", ["maps", "music"]).
t = weighted(people, topics, [[2, 1], [0, 4]], Natural).
counts = rowSums(t).
precision = Float64(0.1).`,
    ),
    clauses: make(
      'Check a shortcut',
      `:: = <urn:road:>.
step = rule([[?x, p, ?y], [?y, p, ?z]], [?x, p, ?z]).
base = theory([step]).
shortcut = rule([[?x, p, ?y], [?y, p, ?z], [?z, p, ?w]], [?x, p, ?w]).
proof = proveRule(base, shortcut).
claim = claimOf(proof).
valid = verifyRule(base, shortcut, proof).`,
    ),
    discovered: make(
      'Inspect rule proposals',
      files['logic/discovery.ebo']
        .split('plan = extend')[0]
        .replace('"./rdfs.ebo"', '"./logic/rdfs.ebo"') + 'results = ruleResults(search).',
    ),
    train: make(
      'Train a frame',
      `input = frame(load("./neural/frame.ebo")).
scores = scoreFrame(input).
targets = keyed(keys(scores), [2, 1, 1, 1]).
step = trainFrame(input, targets, 1 / 32).
losses = [lossBefore(step), lossAfter(step)].`,
      'score',
    ),
    numbers: make(
      'Numbers and lists',
      `prices = [2, 4, 8].
double(x) = x * 2.
doubled = map(double, prices).
largest = max(prices).
first = at(prices, 0).
howMany = count(prices).
cost = sum(prices).
average = mean(prices).
upper = max(3, 8).
shipping = if(cost > 10, 0, 2).`,
    ),
    objects: make(
      'Read graph values',
      `:: = <urn:people:>.
g = graph { bo { employer lab, west }. }.
employers = objects(g, bo, employer).`,
    ),
  }
}
