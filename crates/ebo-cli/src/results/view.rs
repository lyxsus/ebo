//! What a printed page needs to know about a value: a word for its kind, then
//! its parts. `report.ebo` chooses every word and line of the page.
use super::{Json, evidence, json_value, tensor, trace, type_check};
use ebo_binary::{DType, Scalar, Tensor};
use ebo_modules::Program;
use ebo_runtime::{
    Ground,
    algebra::{Reason, listed},
    exact::{Atom, Family, Reduction, Solution},
    logic::{Clause, Part},
    program::{Value, traversal::Traversal},
    tensor::{Axis, Relation},
    types::Check,
};
use serde_json::json;
use std::{cell::RefCell, rc::Rc};

/// Larger tensors show how they start.
const CELLS: usize = 64;

pub(super) fn text(s: impl Into<String>) -> Value {
    Value::String(s.into().into())
}
pub(super) fn list(items: impl IntoIterator<Item = Value>) -> Value {
    Value::List(items.into_iter().collect::<Vec<_>>().into())
}
fn size(n: usize) -> Value {
    Value::Integer(n as i64)
}
fn texts<T: ToString>(items: impl IntoIterator<Item = T>) -> Value {
    list(items.into_iter().map(|x| text(x.to_string())))
}
fn terms<'a>(items: impl IntoIterator<Item = &'a Ground>) -> Value {
    list(items.into_iter().map(|g| text(g.text())))
}
pub(super) fn record<const N: usize>(fields: [(&str, Value); N]) -> Value {
    Value::Record(fields.map(|(k, v)| (k.to_owned(), v)).into_iter().collect())
}
fn kind(name: &'static str, parts: impl IntoIterator<Item = Value>) -> Value {
    list([tag(name)].into_iter().chain(parts))
}

thread_local! {
    static TAGS: RefCell<Vec<(&'static str, Value)>> = const { RefCell::new(Vec::new()) };
}

/// One of the few words of this module, which every value shares.
fn tag(name: &'static str) -> Value {
    TAGS.with_borrow_mut(|tags| {
        if let Some((_, v)) = tags.iter().find(|(known, _)| *known == name) {
            return v.clone();
        }
        let v = text(name);
        tags.push((name, v.clone()));
        v
    })
}

/// Plain text, with its number of characters.
fn plain(s: impl Into<String>) -> Value {
    let s = s.into();
    let count = size(s.chars().count());
    kind("text", [text(s), count])
}

/// JSON with the digits of each number as they are.
pub(super) fn data(v: &Json) -> Value {
    match v {
        Json::Null => kind("none", []),
        Json::String(s) => kind("string", [text(s)]),
        Json::Array(items) => kind("array", [list(items.iter().map(data))]),
        Json::Object(fields) => {
            let fields = fields.iter().map(|(k, v)| list([text(k), data(v)]));
            kind("object", [list(fields)])
        }
        _ => kind("number", [text(v.to_string())]),
    }
}

/// JSON as records and lists, for reports whose fields are known. A number
/// that is not a whole one is a text with its digits.
fn known(v: &Json) -> Value {
    match v {
        Json::Null => Value::Null,
        Json::Bool(b) => Value::Bool(*b),
        Json::String(s) => text(s),
        Json::Array(items) => list(items.iter().map(known)),
        Json::Object(fields) => {
            Value::Record(fields.iter().map(|(k, v)| (k.clone(), known(v))).collect())
        }
        Json::Number(n) => n
            .as_i64()
            .map_or_else(|| text(n.to_string()), Value::Integer),
    }
}

/// Decimals print their digits when they have finitely many.
fn decimal(n: &str) -> Option<String> {
    let (top, bottom) = n.split_once('/').unwrap_or((n, "1"));
    let (mut top, mut bottom): (i128, i128) = (top.parse().ok()?, bottom.parse().ok()?);
    let mut places = 0;
    while bottom % 10 == 0 {
        bottom /= 10;
        places += 1;
    }
    while bottom != 1 {
        let (by, over) = match (bottom % 2, bottom % 5) {
            (0, _) => (5, 2),
            (_, 0) => (2, 5),
            _ => return None,
        };
        top = top.checked_mul(by).filter(|_| places < 30)?;
        bottom /= over;
        places += 1;
    }
    let digits = format!("{:0>width$}", top.unsigned_abs(), width = places + 1);
    let (whole, part) = digits.split_at(digits.len() - places);
    let part = part.trim_end_matches('0');
    let sign = if top < 0 { "-" } else { "" };
    Some(format!(
        "{sign}{whole}.{}",
        if part.is_empty() { "0" } else { part }
    ))
}

fn scalar(dtype: DType, value: Scalar) -> String {
    match value {
        Scalar::Bool(b) => b.to_string(),
        Scalar::Int(n) => n.to_string(),
        // Show the digits that identify the stored number, without the noise
        // that widening adds.
        Scalar::Float(v) if dtype.to_string() == "Float32" => format!("{:?}", v as f32),
        Scalar::Float(v) => format!("{v:?}"),
    }
}
fn scalars(t: &Tensor, count: usize) -> Value {
    texts((0..count).map(|i| scalar(t.dtype(), t.get(i).expect("inside the shape"))))
}
fn dense(t: &Tensor) -> Value {
    let whole = t.len() <= CELLS && !t.is_empty();
    kind(
        "dense",
        [
            text(t.dtype().to_string()),
            list(t.shape().iter().map(|n| size(*n))),
            Value::Bool(whole),
            scalars(t, if whole { t.len() } else { t.len().min(6) }),
        ],
    )
}

// ---- Exact mathematics ----

fn atom(a: &Atom) -> Value {
    match a {
        Atom::Term(t) => kind("term", [text(t.text())]),
        Atom::Set(values) => kind("set", [terms(values)]),
        Atom::List(xs) => kind("list", [list(xs.iter().map(atom))]),
        Atom::Decimal(n, _) if n.to_string() != "0" => {
            plain(decimal(&n.to_string()).unwrap_or_else(|| a.to_string()))
        }
        _ => plain(a.to_string()),
    }
}
/// The answers of mathematics keep fractions.
fn exact(a: &Atom) -> Value {
    match a {
        Atom::Term(_) | Atom::Set(_) => atom(a),
        _ => plain(a.to_string()),
    }
}

fn solution(s: &Solution) -> Value {
    let named = |a: &std::collections::BTreeMap<String, Atom>| {
        list(a.iter().map(|(k, v)| list([text(k), exact(v)])))
    };
    let family = match &s.family {
        Some(Family::Interval { variable, interval }) => list([
            text(interval.describe(variable)),
            text(interval.domain.to_string()),
        ]),
        Some(Family::Linear(f)) => {
            let m = s.linear.as_ref().expect("a linear family has its rows");
            let name = m
                .vector
                .clone()
                .unwrap_or_else(|| format!("[{}]", m.variables.join(", ")));
            let domain = if f.integral { "Int" } else { "Rational" };
            list([text(format!("{name} = {f}")), text(domain)])
        }
        None => Value::Null,
    };
    record([
        ("status", text(s.status.name())),
        ("method", text(s.method.to_string())),
        ("answers", list(s.answers.iter().map(named))),
        ("fixed", named(&s.fixed)),
        ("family", family),
        ("steps", texts(&s.steps)),
        ("resolved", Value::Bool(s.status.resolved())),
        ("goal", text(s.goal.to_string())),
    ])
}

pub(super) fn reductions<'a>(all: impl IntoIterator<Item = &'a Rc<Reduction>>) -> Value {
    list(all.into_iter().map(|r| {
        list([
            text(r.input.to_string()),
            text(r.result.to_string()),
            list(r.steps.iter().map(|s| {
                record([
                    ("id", text(s.id.to_string())),
                    ("operation", text(s.operation.to_string())),
                    ("inputs", text(format!("{:?}", s.inputs))),
                    ("value", text(s.value.to_string())),
                    ("reused", text(s.reused.to_string())),
                ])
            })),
        ])
    }))
}

// ---- Values in a line ----

fn clause(c: &Clause) -> Value {
    let part = |p: &Part| match p {
        Part::Name(i) => kind("term", [text(i.as_str())]),
        Part::Var(v) => plain(v.clone()),
    };
    let triple = |t: &[Part; 3]| kind("list", [list(t.iter().map(part))]);
    kind(
        "rule",
        [list(c.body().iter().map(triple)), triple(c.head())],
    )
}

fn axis(a: &Axis) -> Value {
    terms(a.keys())
}

pub(super) fn checks(all: &[Check]) -> Value {
    list(all.iter().map(|c| known(&type_check(c))))
}

/// The name of a field, as source writes it.
fn field(name: &str) -> Value {
    if super::plain(name) {
        plain(name)
    } else {
        plain(Json::from(name).to_string())
    }
}

pub(super) struct View<'a> {
    pub(super) program: &'a Program,
    /// How many items of a list or map the text shows.
    pub(super) shown: usize,
}

impl View<'_> {
    fn all<'v>(&self, items: impl IntoIterator<Item = &'v Value>) -> Value {
        list(items.into_iter().map(|v| self.inline(v)))
    }

    /// The first items of a long collection, then how many are left out.
    fn first(&self, len: usize, items: impl Iterator<Item = Value>) -> Value {
        let more = (len > self.shown).then(|| kind("more", [size(len - self.shown)]));
        list(items.take(self.shown).chain(more))
    }

    fn path(&self, p: &Traversal) -> Value {
        let one = p.bounds.max == Some(1);
        kind("path", [self.all(&p.known()), Value::Bool(one)])
    }

    /// A value as a part of another one.
    fn inline(&self, value: &Value) -> Value {
        match value {
            Value::Iri(i) => kind("term", [text(i.as_str())]),
            Value::Term(t) => kind("term", [text(t.text())]),
            Value::Vocabulary(i) => plain(i.to_string()),
            Value::String(s) => plain(Json::from(&**s).to_string()),
            Value::Null => plain("null"),
            Value::Bool(b) => plain(b.to_string()),
            Value::Integer(n) => plain(n.to_string()),
            Value::Float(x) if x.precision() == ebo_runtime::tensor::Precision::Float32 => {
                plain(format!("{:?}", x.value() as f32))
            }
            Value::Float(x) => plain(format!("{:?}", x.value())),
            Value::Tracked(x) => self.inline(&x.primal().expect("validated array")),
            Value::List(items) => {
                let each = items.iter().map(|v| self.inline(v));
                kind("list", [self.first(items.len(), each)])
            }
            Value::Tuple(items) => kind("tuple", [self.all(items.iter())]),
            Value::Record(fields) => {
                let fields = fields
                    .iter()
                    .map(|(k, v)| list([field(k), self.inline(v)]));
                kind("record", [list(fields)])
            }
            Value::Map(m) => {
                let pairs = m.values();
                let pairs = pairs.map(|(k, v)| list([self.inline(k), self.inline(v)]));
                kind("map", [self.first(m.values().count(), pairs)])
            }
            Value::Exact(a) => atom(a),
            Value::Dense(t) => dense(t),
            Value::Labeled(t) => dense(&t.positional().expect("validated axes")),
            Value::Bytes(b) => {
                let shown = b.slice(0..b.len().min(32)).expect("inside the bytes");
                kind("bytes", [text(shown.hex()), size(b.len())])
            }
            Value::Axis(a) => kind("axis", [axis(a)]),
            Value::Keyed(k) => {
                let values = k.values().iter().map(|n| plain(n.to_string()));
                kind("keyed", [axis(k.axis()), list(values)])
            }
            Value::Mapped(a, values) => kind("keyed", [axis(a), self.all(values.iter())]),
            Value::Clause(c) => clause(c),
            Value::Theory(t) => kind("theory", [list(t.rules().iter().map(clause))]),
            Value::Derivation(d) => kind("derivation", [known(&d.report())]),
            Value::Traversal(p) => self.path(p),
            Value::Relationship(r) => kind("relationship", [text(&*r.label)]),
            Value::Shape(s) => {
                let most = |b: Option<usize>| b.map_or(Value::Null, size);
                let fields = s.fields();
                let fields =
                    fields.map(|(name, _, b)| list([text(name), size(b.min), most(b.max)]));
                kind("shape", [list(fields)])
            }
            Value::Projection(_, keys) => kind("projection", [texts(keys.iter())]),
            Value::Pattern(p) => kind("pattern", [texts(&p.columns)]),
            Value::Type(t) => kind("type", [text(t.to_string())]),
            Value::Function(_, id) => plain(self.program.binding(*id).key().to_string()),
            Value::Compiled(_) => plain("function"),
            Value::Unary(op) => kind("operation", [text(format!("{op:?}"))]),
            Value::Linear(dtype, op) => {
                kind("linear", [text(op.name()), text(format!("{dtype:?}"))])
            }
            Value::Remembered(memo) => kind("of", [text("remember"), self.inline(&memo.function)]),
            Value::Gradient(f) => kind("of", [text("gradient"), self.inline(f)]),
            Value::Jacobian(f) => kind("of", [text("jacobian"), self.inline(f)]),
            Value::Distribution(xs) => {
                let items = kind("list", [self.all(xs.iter())]);
                kind("of", [text("uniform"), items])
            }
            Value::Shard(pairs) => {
                let pair = |x: String, y: String| kind("list", [list([plain(x), plain(y)])]);
                let pairs = pairs
                    .iter()
                    .map(|(x, y)| pair(x.to_string(), y.to_string()));
                kind("list", [list(pairs)])
            }
            Value::DotCheck(d) => kind(
                "dotCheck",
                [
                    text(format!("{:?}", d.candidate)),
                    text(format!("{:?}", d.precision)),
                    Value::Bool(d.within_tolerance()),
                    text(d.error.to_string()),
                    text(d.bound.to_string()),
                ],
            ),
            Value::Module(_) => plain("module"),
            Value::Namespace(v) => kind("names", [size(v.len())]),
            Value::Single(one) => {
                let origin = texts([&*one.origin]);
                kind("from", [plain(&*one.name), origin])
            }
            Value::Candidates(c) => {
                let items = c
                    .iter()
                    .map(|x| kind("from", [self.inline(&x.value), texts(x.origins.iter())]));
                kind("list", [list(items)])
            }
            Value::Native(n) => plain(match n {
                ebo_modules::standard::Native::Declaration(n)
                | ebo_modules::standard::Native::Namespace(n) => n.to_string(),
            }),
            Value::ResourceRoot(_, n) => plain(n.to_string()),
            Value::Description(d) => kind(
                "description",
                [
                    text(d.expression_text()),
                    list(d.parameters().iter().map(|p| {
                        let domain = p.domain.map_or(Value::Null, |d| text(d.to_string()));
                        list([text(&*p.label), domain])
                    })),
                    list(
                        d.captures()
                            .iter()
                            .map(|(k, v)| list([text(&**k), text(v.to_string())])),
                    ),
                    text(format!("{:?}", d.form())),
                ],
            ),
            Value::Syntax(s) => {
                let r = s.report();
                let names = r["bindings"].as_object();
                let nodes = r["nodes"].as_array().map_or(0, Vec::len);
                kind(
                    "syntax",
                    [texts(names.into_iter().flat_map(|b| b.keys())), size(nodes)],
                )
            }
            Value::ResourceSyntax(s) => kind("resourceSyntax", [text(s.text())]),
            Value::VerifiedCode(c) => kind("verified", [data(&c.receipt())]),
            Value::Graph(g) => kind(
                "graph",
                [
                    size(g.dataset.triple_count()),
                    size(g.dataset.blank_count()),
                ],
            ),
            Value::Snapshot(v) => kind(
                "snapshot",
                [
                    text(v.name.to_string()),
                    text(v.profile.name()),
                    size(v.facts().len()),
                ],
            ),
            _ => data(&json_value(value)),
        }
    }

    // ---- Values with lines of their own ----

    /// A value under a name of its own.
    pub(super) fn describe(&self, value: &Value) -> Value {
        match value {
            Value::List(items) | Value::Tuple(items) if items.iter().any(block) => {
                let each = items.iter().take(self.shown);
                let each = list(each.map(|v| self.describe(v)));
                let more = items.len().saturating_sub(self.shown);
                kind("items", [each, size(more)])
            }
            Value::Record(fields) if fields.values().any(block) => {
                let fields = fields
                    .iter()
                    .map(|(k, v)| list([text(k), self.describe(v)]));
                kind("fields", [list(fields)])
            }
            Value::Vocabulary(i) => kind("vocabulary", [text(i.to_string())]),
            Value::Function(_, id) => {
                kind("signature", [text(self.program.signature(*id).to_string())])
            }
            Value::Graph(_)
            | Value::Snapshot(_)
            | Value::Derivation(_)
            | Value::Module(_)
            | Value::Namespace(_)
            | Value::Single(_)
            | Value::Description(_)
            | Value::DotCheck(_)
            | Value::Syntax(_)
            | Value::ResourceSyntax(_)
            | Value::VerifiedCode(_) => kind("about", [self.inline(value)]),
            _ => self
                .block(value)
                .unwrap_or_else(|| kind("is", [self.inline(value)])),
        }
    }

    fn block(&self, value: &Value) -> Option<Value> {
        Some(match value {
            Value::Training(step) => kind(
                "training",
                [
                    text(step.before.to_string()),
                    text(step.after.to_string()),
                    text(step.rate.to_string()),
                    text(step.model.expected.revision.to_string()),
                ],
            ),
            Value::Watch(w) => {
                let delta = w.changes();
                kind(
                    "watch",
                    [record([
                        ("strategy", text(w.strategy())),
                        ("keys", size(w.keys().len())),
                        ("witnesses", size(w.witness_count())),
                        ("added", size(delta.added.len())),
                        ("removed", size(delta.removed.len())),
                        ("proofs", size(delta.evidence.len())),
                        ("rejections", size(delta.reason_changed.len())),
                        ("evaluated", text(delta.partitions_evaluated.to_string())),
                        ("reused", text(delta.partitions_reused.to_string())),
                        (
                            "fallback",
                            w.fallback().map_or(Value::Null, |s| text(s.to_string())),
                        ),
                        ("incomplete", Value::Bool(w.incomplete())),
                        ("unproven", Value::Bool(w.unproven())),
                    ])],
                )
            }
            Value::Cards(c) => {
                let render = c.render();
                let work = c.rank_work().map_or(Value::Null, |(evaluated, reused)| {
                    texts([evaluated.to_string(), reused.to_string()])
                });
                let items = render.items.iter().map(|item| {
                    let score = item.score.map_or(Value::Null, |s| text(s.to_string()));
                    list([text(item.rank.to_string()), texts(&item.key), score])
                });
                kind(
                    "cards",
                    [text(render.ranking.to_string()), work, list(items)],
                )
            }
            Value::Exact(a) => kind("is", [exact(a)]),
            Value::Partial(_) => kind("about", [plain("partial function")]),
            Value::Solution(s) => kind("solution", [solution(s)]),
            Value::Calculation {
                subject,
                reductions: all,
            } => kind(
                "calculation",
                [self.describe(subject), reductions(all.iter())],
            ),
            Value::Residual(_)
            | Value::Claim(_)
            | Value::Proof(_)
            | Value::Rule(_)
            | Value::Fixed(_)
            | Value::Check(_)
            | Value::Validation(_)
            | Value::Explanation { .. }
            | Value::Explanations { .. } => {
                let mut report = json_value(value);
                let name = report["kind"].take();
                list([text(name.as_str().expect("a kind")), known(&report)])
            }
            Value::Rows(rows) => {
                let open = rows.rejected.iter().filter_map(|(k, r)| match r {
                    Reason::Incomplete { pattern, missing } => Some(list([
                        terms(k.iter()),
                        text(&**pattern),
                        texts(missing.iter().map(|p| p.as_str())),
                    ])),
                    _ => None,
                });
                let unproven = rows.unproven().into_iter().map(|o| {
                    list([
                        text(&*o.variable),
                        text(o.value.text()),
                        text(o.status.name()),
                        text(o.reason.to_string()),
                    ])
                });
                kind(
                    "rows",
                    [
                        texts(&rows.columns),
                        size(rows.witness_count()),
                        list(rows.keys.keys().map(|k| terms(k.iter()))),
                        list(unproven),
                        list(open),
                    ],
                )
            }
            Value::LookupTable(t) => kind("lookup", [data(&t.report()["layout"])]),
            Value::PoolPlan(p) => discovery(p.report()),
            Value::PoolRun(e) => discovery(e.report()),
            Value::Representation(p) => discovery(p.report()),
            Value::Index(e) => discovery(&e.report()),
            Value::Deployment(p) => discovery(p.report()),
            Value::QueryPlan(p) => discovery(p.report()),
            Value::Execution(e) => discovery(&e.report()),
            Value::CountPlan(p) => discovery(&p.summary()),
            Value::Discovery(r) => discovery(r),
            Value::Preview(p) => discovery(p.report()),
            Value::Tensor(t) => kind("relation", [relation(t)]),
            Value::Placement(p) => kind(
                "placement",
                [
                    Value::Bool(p.cached),
                    text(p.direct_work.to_string()),
                    text(p.cached_work.to_string()),
                    p.refused.map_or(Value::Null, |why| text(why.to_string())),
                    list(p.outputs.iter().map(relation)),
                ],
            ),
            Value::Labeled(t) => {
                let shape = t.shape();
                let positional = t.positional().expect("validated axes");
                if shape.len() > 2 || shape.is_empty() || positional.len() > 200 {
                    return None;
                }
                kind(
                    "labeled",
                    [
                        text(t.dtype().to_string()),
                        list(shape.iter().map(|n| size(*n))),
                        axes(&t.axis_values(), shape),
                        scalars(&positional, positional.len()),
                    ],
                )
            }
            Value::Cells(c) => {
                let shape = c.shape();
                let entries = c.entries().take(200).map(|(status, v, reason)| {
                    list([
                        text(status),
                        v.map_or(Value::Null, |v| self.inline(v)),
                        reason.map_or(Value::Null, |r| text(r.to_string())),
                    ])
                });
                kind(
                    "cells",
                    [
                        text(c.dtype().map_or(String::new(), |d| d.to_string())),
                        list(shape.iter().map(|n| size(*n))),
                        axes(&c.axis_values(), &shape),
                        list(entries),
                    ],
                )
            }
            Value::RuleProof(p) => kind(
                "ruleProof",
                [text(p.status()), clause(p.claim()), data(&p.report())],
            ),
            Value::RuleDiscovery(d) => {
                let proved = d.results().iter().filter(|p| p.status() == "proved");
                kind(
                    "ruleDiscovery",
                    [data(&d.report()), list(proved.map(|p| clause(p.claim())))],
                )
            }
            Value::RulePlan(p) => kind(
                "rulePlan",
                [
                    data(&p.report()),
                    list(p.shortcuts().iter().map(|p| clause(p.claim()))),
                ],
            ),
            Value::Evidence(e) => kind("evidence", [data(&e.report())]),
            Value::Traversal(p) if block(value) => {
                let issues = p.obligations.iter();
                let issues = issues.map(|(k, all)| list([text(k.name()), texts(all)]));
                let why = p.explain.then(|| {
                    let keys = p.keys.iter();
                    list([
                        list(keys.map(|(k, all)| {
                            let all = json!(evidence(listed(all)));
                            list([text(k.text()), known(&all)])
                        })),
                        list(p.existential.iter().map(|t| known(&trace(t)))),
                        checks(&p.checks),
                    ])
                });
                kind(
                    "traversal",
                    [
                        Value::Bool(p.complete() && p.valid()),
                        text(p.status()),
                        Value::Bool(p.keys.is_empty()),
                        self.path(p),
                        list(issues),
                        why.unwrap_or(Value::Null),
                    ],
                )
            }
            _ => return None,
        })
    }
}

fn discovery(report: &Json) -> Value {
    kind("discovery", [data(report)])
}

/// The keys of each axis. One without keys has nothing.
fn axes(all: &Value, shape: &[usize]) -> Value {
    let Value::List(all) = all else {
        return list([]);
    };
    list(all.iter().zip(shape).map(|(a, _)| match a {
        Value::Axis(a) => axis(a),
        _ => Value::Null,
    }))
}

fn relation(t: &Relation) -> Value {
    let (m, n) = t.dimensions();
    let chosen = t.plan().iter().find(|p| p.selected);
    let chosen = chosen.map_or(Value::Null, |p| {
        texts([format!("{:?}", p.kernel), p.work.to_string()])
    });
    let cells = if m > 0 && m * n.max(1) <= CELLS {
        let width = t.columns().map_or(1, |_| n);
        list((0..m).map(|i| {
            texts((0..width).map(|j| tensor::weight(t, t.get(i, j).expect("inside the shape"))))
        }))
    } else {
        Value::Null
    };
    let timed = t.plan().iter().filter(|p| !p.measured_ns.is_empty());
    record([
        ("algebra", text(format!("{:?}", t.algebra()))),
        ("rows", size(m)),
        ("columns", size(n)),
        ("nonzero", size(t.entries().len())),
        ("chosen", chosen),
        ("cells", cells),
        ("above", t.columns().map_or(Value::Null, axis)),
        ("beside", axis(t.rows())),
        (
            "timed",
            list(timed.map(|p| {
                texts([
                    format!("{:?}", p.kernel),
                    p.layout_bytes.to_string(),
                    format!("{:?}", p.measured_ns),
                ])
            })),
        ),
    ])
}

/// These values need several lines of their own, even inside a list.
fn block(v: &Value) -> bool {
    match v {
        Value::Watch(_)
        | Value::Cards(_)
        | Value::Rows(_)
        | Value::Explanation { .. }
        | Value::Explanations { .. }
        | Value::Calculation { .. }
        | Value::Validation(_)
        | Value::Solution(_)
        | Value::Fixed(_)
        | Value::Claim(_)
        | Value::Residual(_)
        | Value::Tensor(_)
        | Value::Placement(_)
        | Value::RuleProof(_)
        | Value::RuleDiscovery(_)
        | Value::RulePlan(_)
        | Value::Evidence(_)
        | Value::Cells(_)
        | Value::Training(_)
        | Value::Check(_) => true,
        Value::Labeled(t) => t.shape().len() <= 2,
        Value::Traversal(p) => p.explain || !p.complete() || !p.valid(),
        Value::List(items) | Value::Tuple(items) => items.iter().any(block),
        Value::Record(fields) => fields.values().any(block),
        _ => false,
    }
}
