// Pure library modules do not print an answer. Append a visible, editable
// caller in the playground. Keep the repository file intact for CLI parity.
export const callers = {
  "quickstart/copy.ebo": 'result = request("input")::key.',
  "quickstart/server.ebo": 'result = hello(graph {}, graph {}).',
  'features/columns.ebo': `
sample = graph { ada { age 27; paper x, y }.
x citations 5.
y citations 5. }.
result = [publications(sample[::ada]), citations(sample[::ada])].`,
  'scopes/metrics.ebo': 'result = distance(12, 8).',
  'scopes/people.ebo': 'result = find().',
  'scopes/prelude.ebo': 'result = [distance(7, 5), metrics::energy([1, 2, 3])].',
  'scopes/facets.ebo': `
graphOnly = selectGraph(raw).
tree = syntax(people).
api = exports(people).
inside = api::find().`,
  'logic/context.ebo': `
# The playground grants no research files. Both attempted reads return errors.
page = evaluate(root, "std::logic::resourcePage(0, 1)").
words = evaluate(root, "std::logic::resourceRead(0, 1, 0, 10)").
denied = [!page::ok, !words::ok].`,
  'paths/open.ebo': `
reported = known(bo::employer).
settled = complete(bo::employer).`,
  'paths/relations.ebo': `
press parent campus.
campus parent federation.
result = known(ancestor(self[::press])).`,
  'training/meta-controller.ebo': `
# A tiny support and query set with the full 28 hypotheses.
repeat(n, x) = map(i => x, arange(n)).
h: Float32[28, 8] = map(i => map(j => if(i == j, 1, 0), arange(8)), arange(28)).
x: Float32[1, 2, 8, 14] = [repeat(2, map(i => repeat(14, i / 8), arange(8)))].
y: Float32[1, 2, 4, 28] = [repeat(2, repeat(4, map(i => if(i == 5, 1, 0), arange(28))))].
w: Float32[1, 14] = [repeat(14, 0.1)].
params = [w, Float32[0], Float32[[1]], Float32[0]].
initial = adamw(params, rate: 0.01).
plan = (innerRate: 0.25, decay: 0.0005, direct: false, chunkSize: 1).
batch = (x: x, y: y).
result = step(initial, batch, batch, h, plan)::loss.`,
  'transformers/adapter-feedback.ebo': `
# This tiny two-class head supplies the same prepare/scores interface.
head = {
    pub prepare(ids, table) = {
        pub scores(p) = table + p::scale * (p::q[0] * p::q[1] + p::v[0] * p::v[1]).
    }.
}.
p0 = [Float32[1, 0], Float32[0, 0], Float32[0, 1], Float32[0, 0]].
changed = feedback(head, Float32[1, 0], [0], p0, 1, 0.5).
result = toList(changed::scores).`,
}
