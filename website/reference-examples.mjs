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
    subscriptions: make(
      'Preview a stock update',
      `...std::prelude.
...std::rdf::prelude.
...std::collections.
live = std::live.
:: = <urn:shop:>.
stock = snapshot(graph { cup status ready. }, incremental: true).
available = pattern(?item) { ?item status ready. }.
changes = live::subscribe(stock, available, (initial: false, maxBytes: 65536)).
change(e) = (added: count(e::added), removed: count(e::removed)).
counts = live::map(change, changes).
tally(state, c) = (state: state + c::added - c::removed, output: c::added).
feed = live::start(tally, counts, (state: 1, maxEvents: 8)).
preview = tally(1, change((added: [[::bowl], [::plate]], removed: [[::cup]]))).
total = preview::state.`,
    ),
    trainstep: make(
      'Inspect a training step',
      `W = Float64[[1,0],[0,1]].
q = quantize(W, Int4).
weights = dequantize(quantizedWeight(q::codes, q::scales, axes: q::axes)).
scores = causalSoftmax(weights).
x = Float64[2,3].
f(v) = square(v).
loss(v) = sum(f(v)).
initial = sgd(x, rate: 0.1).
updated = sgd(initial, gradient(loss,x)).
test = [toList(scores),toList(jacobian(f,x)),toList(updated::params)].`,
    ),
    routes: make(
      'Count the routes across a grid',
      `ways = remember(arrive).
arrive(x, y) = if(x == 0 | y == 0, 1, ways(x - 1, y) + ways(x, y - 1)).
routes = ways(6, 6).`,
    ),
    curves: make(
      'Shape a sensor reading',
      `reading = Float64[-2, 0, 2].
positive = relu(reading).
bounded = tanh(reading).
gate = sigmoid(reading).
curve = erf(reading).
test = toList(positive).`,
    ),
    factors: make(
      'Rebuild a table',
      `A = Float64[[4,1],[1,3]].
parts = qr(A).
error = norm(parts[0] @ parts[1] - A).
blank = zerosLike(A).
adjusted = square(A) + onesLike(A).`,
    ),
    roster: make(
      'Who opens the shop?',
      `:: = <urn:shop:>.
g = graph { cy ready yes. bo ready yes. }.
s = snapshot(g, complete: [ready]).
p = pattern(?person) { ?person ready yes. }.
team = match(s,p).
available = ordered(team).
tools = orderCapabilities(team).
opener = minimum(s,p).
backup = take(team,2).
rank = position(team,bo).
rng = random(42).
rotation = shuffle(rng,team).
mask = bernoulli(rng,0.5,[2]).`,
    ),
    shelf: make(
      'Count the stock',
      `:: = <urn:shop:>.
stock = withAxes(Float32[[2,3],[4,5]],[[east,west],[red,blue]]).
labels = axesOf(stock).
display = reorder(stock,1,[blue,red]).
raw = positional(display).
total = reduceSum(stock,"wide").`,
    ),
    sampling: make(
      'Choose among tied scores',
      `scores = Float32[0, 0, 0, 0].
greedy = argmax(scores).
seed = 0.
draw = sampleToken(scores, 1, 2, 1, seed).
replay = sampleToken(scores, 1, 2, 1, seed).
narrow = sampleToken(scores, 1, 2, 0.5, seed).`,
    ),
    heads: make(
      'Rearrange attention heads',
      `ids = arange(4).
positions = arange(0, 8, 2).
width = count(ids).
samples = toFloat32(ids).
row = reshape(samples, [1, 4]).
parts = chunk(row, 2).
swapped = concatLast(parts[1], parts[0]).
heads = repeatAxis(swapped, 2, 0).
scales = Float32[1, 1, 1, 1].
bias = Float32[0, 0, 0, 0].
norm = layerNorm(heads, scales, bias, 0.00001).
weights = transpose(heads, 0, 1).
matrix = matmul(heads, weights).
shifted = addmm(Float32[1, 0], heads, weights).
mask = softmax(causalMask(matrix)).
ratios = toList(mask).
name = format("layer.", width, ".weight").`,
    ),
    gates: make(
      'Compare activation functions',
      `x = Float32[-1, 0, 1].
exactFormula = toList(gelu(x)).
approximation = toList(geluNew(x)).
gated = toList(silu(x)).
meanSquare = toList(meanLast(x * x)).
positive = Float32[1, 4, 9].
roots = toList(sqrt(positive)).
inverse = toList(rsqrt(positive)).
sine = sin(x).
cosine = cos(x).
nearOne = toList(sine * sine + cosine * cosine).`,
    ),
    revision: make(
      'Revise a price list',
      `...std::prelude.
{ fromEntries, revise } = std::collections.
prices = fromEntries([(key: "tea", value: 3), (key: "coffee", value: 5)]).
sale = revise(prices, (coffee: 4)).
totals = [prices::tea + prices::coffee, sale::tea + sale::coffee].`,
    ),
    terms: make(
      'Quote a label in its original language',
      `...std::prelude.
{ iri, literal, quoted, termComponents } = std::rdf.
city = iri("urn:city:rome").
label = literal("Roma", language: "it").
claim = quoted(city, iri("urn:label"), label).
parts = termComponents(termComponents(claim)::object).
tag = parts::language.`,
    ),
    zlib: make(
      'Check a compressed message',
      `...std::prelude.
{ fromHex, toHex, byteLength } = std::binary.
{ compress, decompress } = std::zlib.
message = fromHex("414243").
packet = compress(message).
decoded = toHex(decompress(packet, byteLength(message))).
same = decompress(packet) == message.`,
    ),
    cache: make(
      'Check the cache without a request',
      `...std::prelude.
{ cacheResponse } = std::http.
{ sha256 } = std::encoding.
{ fromHex } = std::binary.
body = fromHex("4f4b").
decision = cacheResponse("sample", sha256(body), true).`,
    ),
    bytes: make(
      'Pack and reshape bytes',
      `a = fromHex("00010203").
b = fromBase64("AAECAw==").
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
smallest = min(prices).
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
