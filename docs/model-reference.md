# Ebo for models

Read this once, then write Ebo. It is generated from a primer and the builtin docs, so every name under "Builtins" exists.

## Shape of a program

A program is statements, each ending with a period. Definitions are immutable and may be used before they appear. Comments start with `#`. Nothing is in scope until you import it: open the preludes you need, or bind single names from a module.

```ebo
...std::prelude.
square(x) = x * x.
result = sum(map(square, [1, 2, 3])).
```

`ebo run file.ebo` prints every definition, `ebo run --select result file.ebo` prints one, `--json` gives JSON and `ebo check file.ebo` reports all errors without running.

To make a model produce only programs that parse, constrain it with [ebo.gbnf](ebo.gbnf).

`ebo edit file.ebo` lists definitions by id and changes one at a time (`show`, `replace`, `insert`, `delete`, `rename`), so a program need not be rewritten whole.

With `--json`, `check` and `run` report each error as one JSON object with `code`, `file`, `line`, `column`, `endLine`, `endColumn` and `message`. A misspelled or unbound name also has a `fix`: replace the text from `fix.line`, `fix.column` to `fix.endLine`, `fix.endColumn` with `fix.text`.

## Values, choices and blocks

`&` is and, `|` is or, `!` is not, `==` and `!=` compare. `if test then yes else no` chooses one value lazily. A block in braces holds definitions and ends with one expression without a period. Records use `(name: value)` and are read with `::`. Lists index from zero.

```ebo
...std::prelude.
price(cents, express) = if {
    express => 900;
    cents >= 5000 => 0;
    else => 450
}.
total(items) = {
    goods = sum(map(i => i::cents, items)).
    (goods: goods, delivery: price(goods, false))
}.
result = total([(cents: 1200), (cents: 700)]).
```

`xs[i]` or `at(xs, i)` is an element. The words `true`, `false`, `namespace`, `import`, `as`, `from`, `graph`, `pattern`, `in` and `implies` are reserved, so none can name a definition or a field. There is no `%` operator: the remainder is `a - b * floor(a / b)`.

## Repetition

There are no statements that loop. Use `map`, a list comprehension, `sum`, recursion, or `iterate(initial, steps, update)`, where `update` is a named function of the value and the step number. A lambda takes one argument: `x => x + 1`.

```ebo
...std::prelude.
{ arange } = std::nn.
evens = [n * 2 for n in arange(0, 5, 1) if n > 1].
double(value, step) = value * 2.
power = iterate(1, 10, double).
fact(n) = if n <= 1 then 1 else n * fact(n - 1).
result = [evens, power, fact(5)].
```

## Numbers and text

Whole numbers and decimals are exact: `1 / 3` stays a fraction. `floor` rounds down. Text is double quoted.

```ebo
...std::prelude.
...std::text.
{ floor } = std::math.
half = floor(7 / 2).
words_ = split("a b c", " ").
loud = upper(join(words_, "-")).
result = [half, count(words_), loud].
```

A string takes JSON escapes only, so write the backslashes of a pattern twice. `findRegex` returns records with `text`, `start`, `end` and `groups`, and `groupByKey(rows, "field")` returns records with `key` and `items`.

```ebo
...std::prelude.
...std::text.
{ groupByKey } = std::collections.
digits = [m::text for m in findRegex("a1 b22", "\\d+")].
rows = [(kind: "a", n: 7), (kind: "b", n: 2), (kind: "a", n: 1)].
totals = [(kind: g::key, total: sum(map(r => r::n, g::items))) for g in groupByKey(rows, "kind")].
result = [digits, totals, rows[1]::n].
```

## Tests and modules

`ebo test file.ebo` runs the functions named `test_...`, which take no argument and return a Boolean: `test_total() = total([1, 2]) == 3.` To share a definition between files, write `pub total(xs) = sum(xs).` in `shop.ebo` and `shop = import("./shop.ebo").` where it is used, then `shop::total`.

## Maps

```ebo
...std::prelude.
...std::collections.
stock = put(put(emptyMap(), "apple", 3), "pear", 0).
apple = get(stock, "apple").
result = [apple::tag, apple::value, get(stock, "fig")::tag].
```

## Facts and queries

Bind a vocabulary with `:: = <urn:x:>.`. In facts and patterns a bare word is a term of that vocabulary; in an expression write `::word`. In a graph, `ada { likes maps; age 36 }.` gives one subject two properties and `a: Reader.` asserts a class. `pattern(?a, ?b) { conditions }` is a question; `match(snapshot(graph), question)` answers it. `rowRecords` turns answers into records, `rowTensors` into vectors.

```ebo
...std::prelude.
...std::collections.
:: = <urn:team:>.
team = graph {
    ada { knows bo; age 36 }.
    bo { knows cy; age 41 }.
}.
older = pattern(?who) { ?who age ?age. }.
answers = match(snapshot(team), older).
result = [count(answers), map(r => r::fields, rowRecords(answers))].
```

Facts can be inferred: `snapshot(graph, infer: owlRL)`. `why(answers, who: ada)` explains an answer.

Rules add facts: premises first, then the conclusion, with variables written `?x` and terms `::word`.

```ebo
...std::prelude.
{ rule, theory, derive, conclusions } = std::logic.
:: = <urn:team:>.
family = graph { ada parent bo. bo parent cy. }.
up = rule([[?x, ::parent, ?y]], [?x, ::ancestor, ?y]).
over = rule([[?x, ::parent, ?y], [?y, ::ancestor, ?z]], [?x, ::ancestor, ?z]).
known = conclusions(derive(snapshot(family), theory([up, over]))).
result = count(match(snapshot(known), pattern(?who) { ada ancestor ?who. })).
```

A Parquet or Arrow file is imported like a module: `sales = import("./sales.parquet").`, then `sales::rows` is a list of records, one field per column.

`httpRequest(method, url, headers, body)` from `std::http` returns `status`, `headers` and `body`; headers are `[name, value]` pairs and the response body is bytes, so read text with `fromUtf8`. It works only under `ebo run --allow-net`.

## Tensors

```ebo
...std::prelude.
...std::tensor.
{ random, substream, normal } = std::random.
{ softmax } = std::nn.
x = normal(substream(random(1), "x"), [4, 8]).
w = normal(substream(random(2), "w"), [8, 3]).
scores = softmax(x @ w).
result = [shapeOf(scores), sum(scores)].
```

`normal` draws Float32. `@` is the matrix product, `*` elementwise. `gradient(f, x)` from `std::diff` differentiates a function of tensors.

## When something fails

Every error names a file, line, column and code. An unknown name suggests a spelling or the import that binds it. `require(condition, value, message: "why")` stops a run with your message. `ebo doc std::text` prints the documentation of a module with its examples.

## Builtins

Import a name with `{ name } = std::module.`

### std::binary

- `binaryResource(name) → host resource` Internal binding generated for an imported SafeTensors file.
- `byteLength(value) → Int` Measure the byte length of a buffer or tensor payload, including final padding.
- `fromBase64(text) → Bytes` Decode a Base64 string.
- `fromHex(text) → Bytes` Decode a hexadecimal string into bytes.
- `tensorBytes(tensor) → Bytes` Return the canonical bits of a dense tensor.
- `toBase64(bytes) → String` Encode bytes for compact inline text.
- `toHex(bytes) → String` Encode bytes as hexadecimal text.

### std::collections

- `applyDelta(base, delta) → Graph` Check the default graph base before selecting the destination snapshot.
- `at(items, index) → element` Read an element using a zero-based index.
- `compactDelta(before, after) → Record` Keep changed default graph triples and membership digests.
- `concat(…parts) → combined value` Concatenate like parts in order.
- `count(collection) → Int` Count list positions, distinct set members or positions along a tensor’s first axis.
- `drop(map, key) → Map` Drop a key and retain the original map.
- `emptyMap() → Map` Start a persistent RDF-keyed map.
- `entries(map) → List` Return all entries of a map in RDF key order, or the fields of a record by name.
- `first(value) → member` Read the first member currently present.
- `fromEntries(rows) → Record` Build a record from key and value pairs with unique string keys.
- `get(map, key) → Record` Look up one key of a map or one field of a record as Some or None.
- `graphDelta(before, after) → Record` Compare two default graphs and keep both snapshots.
- `groupByKey(items, field) → List` Group records by a scalar field and retain input order within groups.
- `indexByKey(items, field) → List` Emit sorted key and value pairs and reject duplicates.
- `iterate(initial, steps, update) → value` Repeatedly call update with the previous value and a zero-based index.
- `map(function, items) → List` Transform each list item in order.
- `materializeCounts(watch, predicate) → Graph` Emit a derived graph of distinct answer counts grouped by one IRI.
- `minimum(snapshot, pattern) / minimum(snapshot, pattern, partitions) → member` Verify the least match using declared completeness and optionally check partition coverage.
- `orderCapabilities(value) → report` Inspect whether a value supports ordering, enumeration and indexing.
- `ordered(value) → List` Materialize members in deterministic order.
- `position(rows, key) → Int` Find a key’s zero-based rank in logical order.
- `put(map, key, value) → Map` Replace one key in a new version.
- `remember(function) → function` Keep each answer and return it when the same arguments come again.
- `reverseDelta(delta) → Record` Exchange base and destination and recompute the changes.
- `revise(record, updates) → Record` Return a copy with existing fields replaced.
- `rowRecords(rows) → List` Expose each answer as fields and a witness count in key order.
- `rowTensors(rows) → Record` Turn answers into one vector per column: values of numeric columns, else positions in a list of terms.
- `sortOrder(keys) → List` Return a stable sorting permutation for integer or string keys.
- `take(value, count) → List` Read a bounded prefix in logical order.
- `tensorGraph(terms, subjects, predicate, objects) → Graph` Make one triple per row from a vector of subjects and a vector of objects or numbers.
- `uniqueKeys(items) → List` Deduplicate scalar RDF keys in canonical order.
- `watchChanges(watch) → Record` Inspect revision, membership changes and witness deltas separately.

### std::columns

- `choose(mask, yes, no) → Tensor` Take each cell from yes where the mask is nonzero and from no elsewhere.
- `columnAt(parts, rows, other) → Tensor` The values at some rows of a column kept in several parts, one after another.
- `columnSum(values) → Number` Sum in row order without a prefix vector; preserve scalar errors.
- `columnValues(column) → Tensor` The distinct values of a sorted packed column.
- `combine(op, left, right) → Tensor` Apply + - * / min max or a comparison cell by cell.
- `equalRange(sorted, wanted, low, high) → Record` For each wanted number, the range low to high of the cells that equal it inside the given part of a sorted column.
- `expandRanges(low, high) → Record` Every position of every range as at, with the number of its range as parent.
- `findText(stores, texts) → Tensor` The row of each text in a list of text stores that count as one, or -1.
- `joinPairs(leftKeys, rightKeys) → Record` Equal Int64 key pairs, with duplicates in original left then right row order.
- `matchTexts(stores, rows, mode, pattern) → Tensor` Test stored string literals for "contains", "starts", "ends", "regex" or "language".
- `packColumn(column) → Record` Store a whole-number column in fewer bytes, as the first row of each value or as short codes.
- `packTexts(texts) → Record` Store texts end to end as heap, starts and a table of prefixes, keeping each shared IRI prefix once.
- `rangeSums(values, bounds) → Tensor` The sum of the cells between each bound and the next.
- `rankTexts(stores, rows) → Tensor` Numbers that rise with the text people read in each term, equal for equal terms.
- `readColumn(column, low, high) → Tensor` The values of a packed column from row low up to high.
- `repeated(value, n) → Tensor` One number, n times.
- `runningSum(values) → Tensor` The sums before each cell and, last, the total.
- `searchTexts(stores, mode, pattern) → Tensor` The rows of the string literals that pass "contains", "starts" or "ends", using the index to read only likely ones.
- `series(n) → Tensor` The numbers from 0 to n - 1.
- `sortIndex(columns) → Tensor` The stable order that sorts rows by the first column, then the next.
- `textIndex(stores) → Record` Join text stores into one that keeps every row, with its sort order and, for every run of three bytes, the string literals that hold it.
- `textsAt(stores, rows) → List` Read the texts at these rows.
- `valueTexts(kinds, numbers) → Record` A text store of typed literals.
- `whereTrue(mask) → Tensor` The positions of the nonzero cells.

### std::csv

- `parseCsv(text) → List` Read equal-width rows as strings including the first row.
- `toCsv(rows) → String` Write quoted CSV rows with LF terminators.

### std::diff

- `batchMean(loss, parameters, rows) → scalar` Average a row-separable loss using chunkSize: rows at a time.
- `gradient(function) / gradient(function, x) → function or gradient` Supply x to evaluate directly.
- `hessian(f) / hessian(f, x) → function or tensor` Collect second derivatives of a scalar loss.
- `hvp(f, x, direction) → tensor` Apply the Hessian to one direction without asking for every entry.
- `jacobian(f) / jacobian(f, x) → function or tensor` Differentiate each output with respect to the inputs.
- `jvp(f, x, direction) → tangent` Follow a small change in the inputs forward through f.
- `recompute(f, x) → Tensor` Recompute a pure module-level tensor function during the first derivative to release its intermediate activations.
- `stopGradient(value) → value` Keep a value on the forward pass and block its derivative on the reverse path.
- `valueAndGrad(f, x) → pair` Compute a scalar result and its gradient together.
- `vjp(f, x, seed) → cotangent` Trace a weighted combination of outputs back to the inputs.

### std::discovery

- `answer(result) → observed value` Decode a supported query run, preview, pool execution or index.
- `buildIndex(plan, input) → index` Construct an index for a set or query snapshot under the specified representation.
- `checkCut(rows) → analysis` Analyze information shared between two parties using finite rows of left input, right input and desired output.
- `checkRetry(pending, receipt) → analysis` Ask whether a retry is safe in the finite delivery model.
- `compilePool(consumer) → pool plan` Prepare an exact positive-weight pooling plan or a direct fallback.
- `compileQuery(view, pattern, key) → query plan` Compile a bounded observation for one key.
- `contains(index, key) → membership` Ask whether a key is present when this operation is available.
- `discover(consumer, keys) → summary plan` Search a finite key domain for sufficient state under the permitted edits and view.
- `discoverChoice(consumer, size) → search report` Search for a representation of a finite function choice that preserves the consumer’s reuse of that choice.
- `discoverGather(bank, actions) → Tensor` Compose a sequence of indexed selections into a single route.
- `discoverPool(consumer) → search report` Search for a composable summary of the supported weighted mean.
- `discoverQuery(view, pattern, key) → search report` Explore observations and reading protocols for one finite query key.
- `discoverTable(rows, inputDomains, outputDomains) → LookupTable` Compile a total finite mapping from rows with explicit key and value domains.
- `discoverTop(consumer, left, right, partner) → comparison` Challenge a top-score summary using two indistinguishable inputs and a shared continuation.
- `distinguish(plan, left, right) → comparison` Find an allowed observation or edit sequence that separates two inputs.
- `enumerate(index) → members` Recover members from a representation that explicitly supports enumeration.
- `execute(plan, view) → execution` Run a compiled query plan.
- `executeWeights(plan, chunks) → pool execution` Evaluate disjoint chunks of token identifiers, positive weights and values.
- `expectPlan(plan, mixture, edits) → expectation` Apply the same public edits to a normalized mixture and obtain the expected observation.
- `indexRevision(index) → revision` Get the revision identifier used to guard a later update.
- `lookup(table, inputs) → List` Read the outputs in their declared order.
- `packIndex(plan, inputs) → packed block` Pack multiple inputs under a shared representation.
- `place(plan, sites) → placement` Choose worker locations subject to capacity, replication and failure assumptions.
- `preview(placement, view) → preview` Simulate a placement against a snapshot.
- `represent(input) → representation` Choose a layout for a finite domain or plan.
- `runPlan(plan, initial, edits) → answer` Apply supported edits to a count summary or its fallback and decode the observation.
- `size(index) → size observation` Read the set size under a representation that supports it.
- `tableBytes(table) → Bytes` Read the packed record bytes.
- `updateIndex(index, edits) → index` Apply allowed edits to an index.
- `verifyExecution(plan, view, execution) → Bool` Compare an execution with the reference for the supplied plan and view.
- `verifyIndex(index, input) → Bool` Compare the retained observations with the original input under the representation contract.
- `verifyTable(table, rows) → Bool` Check the packed mapping against the original rows.
- `verifyWeights(plan, chunks, execution) → Bool` Check the reported weighted merge against the plan and original chunks.

### std::encoding

- `digest(bytes, algorithm) → String` Return the hexadecimal digest under md5, sha1, sha256, sha384 or sha512.
- `fromUtf8(bytes) → String` Decode UTF-8 and reject malformed inputs.
- `sha256(bytes) → String` Return the hexadecimal SHA-256 digest.
- `toUtf8(text) → Bytes` Encode Unicode text into UTF-8 bytes.

### std::http

- `cacheResponse(requestId, responseSha256, accepted) → String` Decide whether to cache the last granted HTTP reply.
- `httpRequest(method, url, headers, body) → record` Send one request and return status, headers and body, the body as Bytes.

### std::incremental

- `replay(nodes, version, batches, evaluate) → Record` Replay pure dependency edits and retain proof-sensitive changes

### std::json

- `isNull(value) → Bool` Check for the JSON null value.
- `jsonKind(value) → String` Name the JSON Schema type of a value: null, boolean, integer, number, string, array or object.
- `null() → Value` The JSON null value.
- `parseJson(text) → Value` Decode JSON.
- `toJson(value) → String` Encode null, booleans, exact numbers, strings, lists and records.

### std::live

- `map(function, stream) → LiveSubscription` Apply a unary Ebo function once per change batch.
- `start(handler, subscription, limits) → LiveProcess` Define a process for ebo live FILE ENTRY.
- `subscribe(snapshot, pattern, options) → LiveSubscription` Follow a pattern on an incremental snapshot.

### std::logic

- `assembleCode(tree, derivation) → String` Serialize supported instruction facts and evidence into a scalar artifact for independent checking.
- `branch(context, bindings) → ExecutionContext` Derive an independent context by replacing selected bindings.
- `claimOf(proof) → Clause` Extract the clause a rule proof report is about.
- `conclusions(derivation) → Graph` Materialize initial facts and derived conclusions for ordinary queries.
- `derive(view, theory) → Derivation` Apply supported rules in rounds on a finite IRI graph.
- `discoverRules(theory, training, label, templates) → rule search` Search predicate slots in a bounded set of templates.
- `emitValue(value[, state, info]) → Emission` Return explicit state or information with the value of a scoped cell.
- `evaluate(context, source[, input]) → Record` Run one cell, returning its value and successor context or a diagnostic and the unchanged context.
- `evidenceFor(derivation, triple) → Evidence` Retrieve positive support for a ground triple or an unknown result.
- `executeCode(verified) → scalar` Execute code after verification.
- `executionContext(options) → ExecutionContext` Capture selected data and an optional linked application in an immutable scope.
- `extend(theory, result) → execution plan` Make proved shortcuts available while retaining the base theory.
- `inspectContext(context) → Record` Read the granted program, bindings, state, step and fuel of an execution context.
- `invokeGraph(graph, name, arguments, contract) → value` Run a public function of a program graph in an isolated evaluator.
- `invokeScoped(request) → Record` Run bounded Ebo cells over a supplied context and optional in-memory application modules.
- `parseExpression(text) → Syntax` Parse exactly one inert expression without resolving names or running imports.
- `parseProgram(text) → Syntax` Parse a whole program from text into its syntax.
- `parseSource(text) → Syntax` Read supported scalar source into a syntax value.
- `proveRule(theory, clause) → rule proof report` Attempt to derive a proposed rule using the original theory with the clause premises as assumptions.
- `reflect(value) → Graph` Describe a value as inert RDF that another query can inspect.
- `reviseProgram(graph, edits) → Graph` Apply text edits to a program graph and return the new program graph.
- `rule(premises, conclusion) → Clause` Construct a positive rule.
- `ruleResults(search) → List` Inspect the individual rule proof reports produced by a discovery request.
- `syntaxRoot(tree) → IRI` Get the identifier for the root of a parsed syntax tree.
- `syntaxText(tree) → String` Read original text from a quotation or module syntax tree.
- `theory(rules) → Theory` Collect an ordered list of clauses.
- `verifyCode(text, artifact) → VerifiedCode` Replay the artifact proof against its source before executing it.
- `verifyEvidence(view, theory, goal, evidence) → Bool` Replay evidence for the supplied goal in the same snapshot and ordered theory.
- `verifyRule(theory, clause, proof) → Bool` Check a proposed shortcut against the specified theory and clause, keeping the claim variables rigid.

### std::math

- `GF(prime) → field` Select arithmetic modulo a supported prime.
- `cholesky(A) → tensor` Factor a symmetric positive definite matrix into a lower triangular matrix and its transpose.
- `cos(value) → number or Tensor` Take the cosine of an angle in radians.
- `decode(graph) → description` Validate an encoded expression and recover its structure.
- `diag(vector) → tensor` Place a vector on the diagonal of a matrix.
- `dropRows(matrix, n) → matrix` Remove the first n rows.
- `eigen(A) → factors` Return ascending eigenvalues and eigenvectors for a real symmetric matrix.
- `encode(expression, …captures) → description` Quote a supported scalar expression or function, providing explicit values for captures.
- `erf(x) → value` Apply the Gaussian error function to each entry.
- `exists(path) / exists(domain, predicate) → observation or expression` Check for a path witness or an inferred existential.
- `exp(value) → number` Compute the natural exponential.
- `fixpoint(step) → fixed point` Start from the empty set and apply a supported monotone step until stable.
- `floor(value) → Int` The greatest whole number that is not above the value.
- `forall(domain, predicate) → proposition` State a universal claim over a domain.
- `gcd(a, b) → Int` Greatest common divisor of signed integers.
- `lcm(a, b) → Int` Least common multiple of signed integers.
- `leastSquares(A, b) → tensor` Minimize residual error, choosing the shortest solution in the retained subspace.
- `log(value) → number` Compute the natural logarithm of a positive input.
- `matrix(rows) → matrix` Make a rectangular matrix from row lists.
- `max(items) / max(left, right) → number` Take the largest supported value from a list or compare two inputs directly.
- `mean(items) → number` Compute an arithmetic mean over a nonempty list.
- `min(items) / min(left, right) → number` Take the smallest supported value from a list or compare two inputs directly.
- `norm(A) → number` Measure the square root of the sum of squared entries.
- `objects(data, subject, property) → set` Collect distinct objects of one property for one subject.
- `onesLike(A) → tensor` Fill a matching array with ones.
- `orient(proof, direction) → rewrite rule` Choose a direction for a proved equation.
- `pinv(A) → tensor` Compute a pseudoinverse with weak directions below the cutoff removed.
- `prove(claim) → proof report` Check a mathematical claim within the available proof methods.
- `qr(A) → factors` Return a thin orthogonal factor and upper trapezoidal factor.
- `rank(A) → Int` Count singular values above the relative cutoff.
- `reduce(expression, …bindings) → value or residual` Supply known values by name and simplify.
- `rsqrt(value) → number or Tensor` Take one over the square root.
- `signbit(number) → Bool` Inspect the sign, including the difference between positive and negative zero.
- `simplify(expression, rule) → expression or value` Apply a directed rewrite to a matching expression.
- `sin(value) → number or Tensor` Take the sine of an angle in radians.
- `singleton(value) → set` Make a set containing just this value.
- `solve(goal) / solve(A, b) → report or tensor` With two arguments solve a square full-rank numerical system.
- `solveReport(A, b) → report` Inspect numerical rank, cutoff, conditioning, uniqueness and residuals.
- `sqrt(value) → number or Tensor` Take a square root.
- `square(A) → tensor` Square each real entry.
- `substitute(expression, …bindings) → expression` Replace free slots simultaneously without capturing names bound inside the expression.
- `successors(data, nodes, edges) → set` Follow one step from a set of nodes, using a predicate on a graph or a supported two-column edge pattern on a view.
- `sum(items) → number` Add the numbers in a list.
- `svd(A) → factors` Get U, descending singular values and transposed right singular vectors.
- `tanh(x) → value` Map real inputs smoothly toward −1 or 1 with zero at the centre.
- `union(left, right) → set` Combine two sets without counting repeated members twice.
- `vec(items) → vector` Construct a vector of supported scalar values for exact vector and matrix expressions.
- `witness(goal) → search report` Request one satisfying assignment.
- `zerosLike(A) → tensor` Fill a matching array with zeroes.

### std::nn

- `adamw(params) / adamw(state, gradients) → state` Initialize or update parameters and both moment estimates.
- `addmm(bias, input, weights) → Tensor` Add a broadcast bias to a matrix product.
- `arange(end) / arange(start, end, step) → List` Generate increasing nonnegative integer positions up to but excluding end.
- `argmax(vector) → Int` Return the first zero-based index attaining the largest value in a finite vector.
- `cachedAttention(query, key, value, layer) → Tensor` Retain earlier keys and values during a decoding request.
- `causalAttention(query, key, value) → Tensor` Mix earlier and current values using scaled, masked scores.
- `causalMask(scores) → Tensor` Hide future entries above the diagonal of each square score matrix with negative infinity.
- `causalSoftmax(scores) → tensor` Normalize each row using only visible positions up to the diagonal.
- `checkTraining(left, right, inputs) → comparison` Compare forward results and derivatives on the supplied inputs.
- `chunk(tensor, parts) → List` Split the final axis into equal sections.
- `concatLast(left, right) → Tensor` Join two floating tensors on their final axis.
- `continueTraining(step, targets, rate) → training step` Continue from a previous update.
- `crossEntropy(logits, labels) → scalar` Measure the loss for the target classes.
- `dequantize(weight) → tensor` Materialize a dense floating matrix from scaled codes and any group offsets.
- `expectation(distribution, function) → number` Average a scalar observation over possible choices.
- `fakeQuantize(weights, dtype) → tensor` Simulate rounding with an explicit backward rule.
- `featureGradients(back) → frame` Read how the scalar objective changes with each input feature.
- `frame(data) → frame` Read a neural message from RDF and validate the required axes, shape, mask and model identifiers.
- `framePullback(frame, upstream) → gradients` Send keyed upstream sensitivities through the authorized backward route.
- `freeze(x) → value` Stop gradient propagation through this value.
- `gelu(tensor) → Tensor` Apply the Gaussian error linear unit with the error-function formula to each element.
- `geluNew(tensor) → Tensor` Apply the tanh approximation to GELU used in the GPT-2 example.
- `graphPullback(view, features, revision, upstream) → gradients` Compute the backward result for the graph feature calculation using a keyed incoming vector.
- `int8Linear(input, weights, scales) → Tensor` Apply an Int8 matrix in [output, input] order.
- `keyedScores(predict, parameters, inputs) → record` Compute a score for every keyed row.
- `layerNorm(input, scale, bias, epsilon) → Tensor` Center each final-axis row, divide by the square root of population variance plus epsilon, then scale and shift.
- `linear(x, weight) → tensor` Project input features through a weight matrix.
- `lora(x, base, A, B, scale) → tensor` Add a scaled low-rank update to the base projection.
- `loraInit(base) → pair` Initialize adapter factors for a base weight using a rank and random stream.
- `lossAfter(step) → number` Inspect the objective after a step.
- `lossBefore(step) → number` Inspect the objective immediately before a training step.
- `meanLast(tensor) → Tensor` Average along the last dimension, retaining an axis of length one for later broadcasting.
- `mergeLora(base, A, B, scale) → tensor` Form the effective weight for inference.
- `modelBundle(parameters, contract) → Bytes` Export inference parameters under an explicit contract.
- `modelInfo(bytes) → report` Inspect a model bundle’s layout, contract and provenance before loading.
- `parameterGradients(back) → frame` Read sensitivities for the model parameters, including the bias in the example scorer.
- `propose(frame, subject, predicate, object) → Graph` Return a graph describing a proposed triple.
- `quantize(weights, dtype) → weight` Pack signed four-bit or eight-bit rows.
- `quantizedWeight(codes, scales) → weight` Load row-scaled codes or pass UInt32 words with groupSize: 32 or 64 and offsets: for a packed affine projection.
- `relu(x) → value` Replace negative entries with zero and keep positive entries unchanged.
- `repeatAxis(tensor, count, axis) → Tensor` Repeat each entry along the given axis consecutively.
- `restoreModel(template, contract, bytes) → parameters` Load inference weights only if the layout and contract agree.
- `restoreTraining(initial, bytes) → state` Resume from a checkpoint after checking its compatibility.
- `rmsNorm(input, scale, epsilon) → Tensor` Divide by the square root of the last-axis mean square plus epsilon and apply a scale.
- `rope(input, base, offset) → Tensor` Rotate paired features across the two halves of each head using the position, frequency base and starting offset.
- `sampleToken(scores, temperature, k, p, seed) → Int` Choose an ID from a vector of scores.
- `scatterAdd(values, indices) → List` Accumulate contributions at destination indices.
- `scoreFrame(frame) → scores` Send a compatible feature frame to the host-supplied scorer.
- `scoreGraph(view, features, revision) → scores` Construct features from a graph query and score them with the configured model.
- `sgd(params) / sgd(state, gradients) → state` Initialize or advance a stochastic gradient descent optimizer.
- `shard(scores, values) → shard` Pair scores and values in one local partition.
- `sigmoid(x) → value` Turn a score into a gate between zero and one.
- `silu(tensor) → Tensor` Multiply each number by its sigmoid.
- `softmax(scores) → Tensor` Convert each final-axis row of scores into weights that sum to one, up to rounding.
- `toFloat32(value) → Tensor` Convert a numerical list or tensor to a Float32 tensor.
- `topByScore(shard, k) → shard` Select the highest-scored entries.
- `trainFrame(frame, targets, rate) → training step` Take one authorized in-memory update using labels aligned with the predicted rows and a learning rate.
- `trainGraph(view, features, revision, targets, rate) → training step` Compute graph features, compare scores with keyed targets and form a new model revision in memory.
- `trainingCheckpoint(state) → bytes` Serialize optimizer state and associated training information.
- `updatedScores(step) → scores` Read predictions after an update.

### std::path

- `extension(path) → String` Read a filename extension or the empty string without accessing files.
- `fileName(path) → String` Read the final component of a slash-separated path without accessing files.

### std::prelude

- `caseOf(schema, value, handlers) → Value` Check the tag and payload and dispatch to one handler.
- `checkRefinement(law, predicate, witness) → Value` Replay the refinement before returning its subject.
- `if(condition, yes, no) → value` Choose a branch.
- `refine(law, predicate, value) → Record` Check a value and return an IRI-labelled witness.
- `require(condition, value) → value` Return the value if the requirement holds.
- `variant(schema, tag, value) → Record` Check a payload against the named alternative in a record of types and return its tag and value.

### std::random

- `bernoulli(stream, probability, axes) → Tensor` Draw a mask of zeroes and ones at the given success probability.
- `normal(stream, axes) → Tensor` Draw normal samples addressed by their coordinates.
- `random(seed) → stream` Start a reproducible stream with an unsigned seed.
- `shuffle(stream, items) → List` Permute items reproducibly with a fixed stream.
- `substream(stream, key) → stream` Derive a repeatable independent stream for one key, such as a layer name or a step.
- `uniform(items) / uniform(stream, axes) → distribution or tensor` Draw keyed uniform values with two arguments.

### std::rdf

- `Cardinality(type, min, max) → field contract` Bound the number of distinct values per subject, including both limits.
- `add(view, facts) → Snapshot` Return a revision with the supplied assertions added.
- `advance(watch, view) → watch` Bring a watch to a compatible later revision.
- `asserted(view) → Graph` Read the assertions behind a snapshot so that you can combine sources or change the inference policy without treating deductions as input.
- `atLeast(pattern, minimum) → Pattern` Keep groups meeting a threshold.
- `candidates(namespace, name) → candidates` Inspect the alternatives and their origins before requesting a unique lookup.
- `canonicalize(view) → Snapshot` Project aliases to representatives.
- `checkTypes(view, pattern) / checkTypes(view, value, type) → Rows or check` Check promised output columns or one value in a particular view.
- `complete(path) → Bool` Check whether further observations are outstanding at this revision.
- `conforms(focus) / conforms(data, shapes) → Bool` Ask whether a SHACL check passes without requiring a conforming report.
- `current(watch) → Rows` Read the rows at this watch’s revision, for example to explain one key.
- `dataset(resource, …others) → dataset` Extract static assertions from a resource.
- `describe(value) → List` Return field names, property IRIs, types and bounds for a direct contract.
- `editor(value) → List` Derive advisory field descriptors for a form.
- `equivalent(left, right, profile) → Bool` Compare supported RDF views by mutual simpleEntailment or compare inert descriptions modulo bound names with integerLogic.
- `exports(resource) → namespace` Inspect public names without opening them.
- `fromTriples(facts) → Graph` Build a default graph from records with exactly subject (IRI or blank), predicate (IRI) and object (RDF term).
- `graphEntries(data) → List` List every graph including empty graphs as kind, name and graph.
- `identity(value) → IRI` Read the logical module IRI or a unique resource key.
- `instantiate(module) → module` Create a fresh instance, including fresh blank-node identities for evaluated graph literals.
- `intersectAll(cases) → Rows` Keep keys present in every result.
- `iri(text) → IRI` Construct an IRI from an absolute IRI string.
- `isomorphic(left, right) → Bool` Compare datasets up to one consistent renaming of blank nodes.
- `known(path) → List` Read the distinct materialized endpoints.
- `literal(text, datatype: iri | language: tag) → Term` Preserve the lexical form of a literal with exactly one datatype IRI or language tag.
- `load(path) → Graph` Read a graph or dataset from a project file.
- `location(module) → String` Read the source location for diagnostics.
- `match(view, pattern) → Rows` Match a pattern against a snapshot.
- `materialize(data, profile) → Snapshot` Create a view with a specific inference profile as the second argument.
- `mergeExports(modules) → namespace` Combine exports, keeping origins.
- `moduleOf(name, value) → module` Construct a closed namespace with a named binding.
- `moduleRevision(module) → String` Identify a source module and its resolved imports independently of their physical locations.
- `numericFields(value) → List` Return the IRIs of numeric fields in a typed view.
- `otherwise(path, fallback) → value` Use a default only for established absence.
- `project(input, …columns) → Pattern or Rows` Keep only the named columns of a pattern or result.
- `properties(value) → List` Return declared field IRIs for a class or typed view.
- `quoted(subject, predicate, object) → Term` Construct a quoted RDF triple with an IRI or blank subject and an IRI predicate.
- `remove(view, facts) → Snapshot` Return a revision with the requested assertions removed.
- `reportGraph(report) → Graph` Convert a validation report into RDF.
- `sameInstance(left, right) → Bool` Test whether two module references share an instance.
- `schema(module) → Graph` Compile targeted shape declarations to a separate SHACL graph.
- `selectGraph(data) / selectGraph(data, name) → Graph` Select the default graph or one named graph by IRI.
- `snapshot(data) → Snapshot` Choose a fixed view of a graph.
- `syntax(resource) → syntax` Inspect the source structure of a linked Ebo resource.
- `termComponents(term) → Record` Inspect one RDF term, preserving scoped blanks, lexical forms, text direction and typed children of a quoted triple.
- `termInfo(term) → Record` Read the kind, spelling, datatype and language of an RDF term, and whether a literal is well formed.
- `triples(data) → List` Read a default graph or a snapshot as records with subject, predicate and object.
- `unique(path) → value` Extract a single established endpoint.
- `validate(focus) / validate(data, shapes) → Validation` Check the selected data against supported SHACL shapes.
- `validators(value) → Graph` Inspect the selected SHACL graph for a module, class or typed view.
- `verifyWatch(watch) → Bool` Check maintained state against fresh evaluation for this watch.
- `view(shape, path) → path` Bind a structural shape to graph subjects.
- `vocabulary(base) → vocabulary` Turn an absolute IRI or its string spelling into an open name source.
- `watch(view, pattern) → watch` Track answers and their evidence over an incremental snapshot.
- `why(result, …bindings) → explanation` Explain the selected answers.
- `whyNot(result, …bindings) → explanation` Ask why a requested key failed.

### std::relations

- `closure(relation) → relation` Include zero steps over the carrier as well as all positive paths.
- `edge(predicate) → relation` Follow one RDF predicate from subject to object.
- `subjects(source, domain) → path` Bind a single-column pattern or a list of keys to its source snapshot.
- `transitive(relation) → relation` Reach endpoints in one or more steps.

### std::session

- `observe(channel) / observe(channel, typeOrPayload) / observe(channel, type, payload) → typed reply` Pause a session for a host reply.

### std::tensor

- `adjoint(matrix) → matrix` Conjugate and transpose the matrix.
- `align(value, axis) → aligned value` Reorder compatible keyed values to match an explicit axis.
- `anyOver(keys, table) → relation` Test whether a row reaches any selected column.
- `appendRows(tensor, keys, rows) → Tensor` Add rows while preserving previous slot numbers.
- `applyMany(left, right, vectors) → execution report` Apply a pair of linear maps to a batch.
- `asNat(relation) → relation` Convert Boolean membership to zero or one so the next operation counts distinct present entries.
- `axesOf(tensor) → List` Read the logical axes with their keys.
- `axis(space, labels) → axis` Give an ordered set of keys a named space.
- `categorical(value, keys) → Int` Encode a category by position in a stable vocabulary.
- `cellEvidence(table, row, field) → evidence` Inspect a cell’s revision, paths and any imputation by semantic key.
- `checkDot(left, right, precision) → comparison` Compare a floating-point candidate against an exact dot product under explicit absolute and relative error allowances.
- `columnKeys(table) → axis` Get the ordered column axis of a keyed table or frame.
- `comparePlans(left, right, algebra) → comparison` Evaluate legal implementations against the reference.
- `completeRows(table) → table` Keep only fully observed rows, preserving their keys.
- `contract(left, right, algebra) → relation` Combine tables along a shared axis using Boolean existence, Natural counts or Provenance.
- `dot(left, right) → scalar` Compute a dot product.
- `dtype(tensor) → String` Read the canonical element type name, including the bit width where applicable.
- `featureChanges(table) → report` Inspect which feature cells were recalculated during a refresh.
- `featurize(subjects, columns) → features` Compute public projected functions for each subject.
- `fill(table, defaults) → table` Fill established absences with a scalar or per-field record.
- `gather(value, indices) / gather(tensor, indices, axis) → selection` Read positions in the supplied order, including repeats.
- `incidence(view, predicate, rows, columns) → relation` Mark which subject–object pairs have the specified predicate in the view.
- `inner(left, right) → scalar` Form an inner product, conjugating the first argument for complex vectors.
- `inverse(matrix) → matrix` Invert a supported nonsingular square matrix.
- `keyed(keys, numbers) → keyed vector` Pair every entry with its key and preserve the order.
- `keys(value) → axis` Get the ordered vector or row axis.
- `linearAlgebra(precision) → namespace` Get a namespace with precision-specific norm and add operations.
- `matmul(left, right) → Tensor` Multiply the last two axes as matrices and broadcast any leading axes.
- `positional(tensor) → Tensor` Drop axis labels for indexing by position.
- `present(table) → mask` Identify observed cells, including zero.
- `pullback(matrix, cotangent) → vector` Transport an output cotangent back to input coordinates using the adjoint.
- `reduceSum(tensor, policy) → number` Choose left, pairwise or wide accumulation to control rounding.
- `refreshFeatures(previous, subjects, columns) → table` Recompute changed features at the new snapshot and refresh evidence.
- `reorder(tensor, axis, keys) → Tensor` View an axis in a different key order.
- `reshape(tensor, shape) → Tensor` Change the dimensions without changing the element count or order.
- `resolveCells(table, channel) → table` In a session, request typed replies for unresolved cells.
- `rowSums(table) → counts` Sum entries in each row.
- `shapeOf(value) → List or Shape` Read tensor axis lengths or the structural contract of a declared class.
- `slice(value, lo, hi) / slice(tensor, axis, lo, hi) → slice` Select a half-open range from lo through hi minus one.
- `storageSlot(tensor, axis, key) → Int` Find the physical index behind a logical key.
- `tabulate(view, pattern, rows, columns, algebra) → relation` Translate a supported two-edge query into a keyed contraction.
- `tensor(dtype, items) / tensor(dtype, shape, data) → Tensor` Infer dimensions from nested values or supply a shape and matching data.
- `toList(value) → ordinary values` Materialize tensor elements or bytes as Ebo values.
- `transpose(table) / transpose(tensor, first, second) → relation, table or tensor` Reverse a relationship, swap rows and columns without conjugating or exchange two numbered tensor axes.
- `values(value) → entries` Read the underlying numbers or entries.
- `weighted(rows, columns, cells, algebra) → relation` Build a two-axis table from rectangular cells and a declared algebra, such as Natural for counts.
- `withAxes(tensor, axes) → Tensor` Give existing coordinates names without changing values.

### std::text

- `codepoints(text) → List` Read Unicode scalar values as integers.
- `findRegex(text, pattern) → List` Find every match of a Rust regular expression in order.
- `format(…pieces) → String` Join one or more text and integer pieces.
- `join(items, separator) → String` Join a list of strings.
- `lexRegex(text, pattern) → Record` Split a text into tokens with a pattern of the form (spaces)|(kind)|(kind), without groups inside them.
- `lines(text) → List` Split LF and CRLF lines.
- `lower(text) → String` Apply Unicode lowercase conversion.
- `matchesRegex(text, pattern) → Bool` Check whether a Rust regular expression matches any substring.
- `parseFloat(text, bits) → List` Read a number as the nearest 32 or 64 bit float.
- `parseInt(text) → Int` Parse a signed base-ten integer.
- `replace(text, before, after) → String` Replace literal occurrences.
- `replaceRegex(text, pattern, with) → String` Replace every match of a Rust regular expression.
- `split(text, separator) → List` Split text at a nonempty literal separator.
- `trim(text) → String` Remove leading and trailing Unicode whitespace.
- `upper(text) → String` Apply Unicode uppercase conversion.
- `words(text) → List` Split at Unicode whitespace.

### std::types

- `BFloat16` A 16-bit floating point number with the exponent range of Float32 and fewer digits.
- `Bit` A one-bit tensor element, 0 or 1.
- `Bool` True or false.
- `Buffer` Another name for Bytes.
- `Bytes` A sequence of bytes.
- `Clause` A rule made of premises and a conclusion.
- `Complex` A complex number with exact parts.
- `Derivation` The facts that applying a theory derived, with their support.
- `Evidence` Positive support for one derived fact, or an unknown result.
- `ExecutionContext` An immutable snapshot of selected application code, data and completed cells.
- `FeatureCells` A table of computed features whose cells keep their evidence.
- `Float16` A 16-bit floating point number.
- `Float32(number) → floating point` Round one scalar to single precision.
- `Float64(number) → floating point` Convert to double precision.
- `Graph` A set of RDF triples.
- `IRI` A name for a resource, written as an IRI.
- `Int` A whole number.
- `IntN` A signed integer of N bits, where N is 1 to 64.
- `Iri` Another spelling of IRI.
- `List` An ordered sequence of values.
- `LookupTable` A finite table of answers found by discovery.
- `Matrix` A rectangular matrix of scalar values.
- `Optimizer` The state that training keeps between steps.
- `Path` The values reached from a subject, with what is still unobserved.
- `Pattern` A description of a relation that can be matched, joined and solved.
- `Rational` An exact fraction.
- `Real` A real number.
- `Rows` The distinct result rows of a match, with their witnesses.
- `RuleDiscovery` The candidates that a rule search proposed and checked.
- `RulePlan` A theory extended with proved shortcuts.
- `RuleProof` The report of an attempt to prove a rule.
- `Snapshot` A fixed view of a graph, with its inference profile.
- `String` Unicode text.
- `Syntax` The parsed syntax of a program or expression.
- `Tensor` A multidimensional array of numbers.
- `Term` Any RDF term: an IRI, a literal, a blank node or a triple term.
- `Theory` An ordered list of rules.
- `Type` A type used as a value.
- `UIntN` An unsigned integer of N bits, where N is 1 to 64.
- `Validation` The report of a SHACL check.
- `VerifiedCode` Code whose proof was replayed against its source.

### std::ui

- `cards(watch, scope) / cards(view, pattern, scope) → cards` Build a keyed view from a watch or from a snapshot and a pattern.
- `diff(before, after) → change report` Compare two row results to see how membership changes after an edit.
- `diffByKey(before, after) → change report` Compare card views by logical key.
- `rankCards(cards, features, columns) → cards` Rank eligible cards using the requested feature order and a compatible host model.
- `recheck(selection, view) → decision` Revisit a selection in a later view.
- `scoreCards(cards, scores) → cards` Rank the original cards with one keyed score per eligible row.
- `selectCard(cards, key) → selection` Capture a selection against a revision using the full logical key, including its scope.

### std::xml

- `parseXml(text) → Record` Read a UTF-8 element into name, attributes and ordered children.
- `toXml(element) → String` Serialize the XML element tree with escaped text and attributes.

### std::zlib

- `compress(bytes) → Bytes` Wrap a byte buffer in a zlib stream with a checksum.
- `decompress(bytes[, maxBytes]) → Bytes` Decode one complete zlib stream and verify its checksum.
