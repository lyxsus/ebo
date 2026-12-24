//! Write any value the way an Ebo program would. `--json` keeps the full
//! record for other programs. Digests and snapshot labels stay there.
use super::{Render, json_value};
use ebo_binary::{DType, Scalar, Tensor};
use ebo_runtime::{
    exact::Atom,
    exchange::Form,
    logic::{Clause, Part},
    program::{Value, traversal::Traversal},
    tensor::{Axis, Relation},
};
use serde_json::Value as Json;
use std::fmt::Write;

const WIDTH: usize = 100;
const CELLS: usize = 64;

/// Text with places where a long value may break into lines.
pub(super) enum Doc {
    Text(String),
    Seq(String, Vec<Doc>, &'static str),
    Field(String, Box<Doc>),
}
use Doc::{Field, Seq, Text};

impl Doc {
    pub(super) fn flat(&self) -> String {
        match self {
            Text(s) => s.clone(),
            Field(name, v) => format!("{name}: {}", v.flat()),
            Seq(open, items, close) => {
                let items: Vec<_> = items.iter().map(Doc::flat).collect();
                format!("{open}{}{close}", items.join(", "))
            }
        }
    }
    fn write(&self, out: &mut String, indent: usize, column: usize) {
        let flat = self.flat();
        if column + flat.chars().count() <= WIDTH {
            out.push_str(&flat);
            return;
        }
        match self {
            Text(s) => out.push_str(s),
            Field(name, v) => {
                write!(out, "{name}: ").unwrap();
                v.write(out, indent, column + name.chars().count() + 2);
            }
            Seq(open, items, close) => {
                let inner = indent + 2;
                let pad = " ".repeat(inner);
                let words = items.iter().all(|i| matches!(i, Text(_)));
                write!(out, "{open}\n{pad}").unwrap();
                let mut at = inner;
                for (i, item) in items.iter().enumerate() {
                    let size = item.flat().chars().count() + 1;
                    if i > 0 {
                        // Short items share a line. Nested ones get their own.
                        if words && at + 1 + size <= WIDTH {
                            out.push(' ');
                            at += 1;
                        } else {
                            write!(out, "\n{pad}").unwrap();
                            at = inner;
                        }
                    }
                    item.write(out, inner, at);
                    if i + 1 < items.len() {
                        out.push(',');
                    }
                    at += size;
                }
                write!(out, "\n{}{close}", " ".repeat(indent)).unwrap();
            }
        }
    }
    pub(super) fn line(&self, out: &mut String, lead: &str) {
        out.push_str(lead);
        let indent = lead.len() - lead.trim_start().len();
        self.write(out, indent, lead.chars().count());
        out.push('\n');
    }
}

fn list(items: impl IntoIterator<Item = Doc>) -> Doc {
    Seq("[".into(), items.into_iter().collect(), "]")
}
fn call(name: &str, items: impl IntoIterator<Item = Doc>) -> Doc {
    let mut items: Vec<_> = items.into_iter().collect();
    // A lone list breaks inside its own brackets, not around them.
    if let [Seq(open, _, "]")] = items.as_slice()
        && open == "["
        && let Some(Seq(_, inner, _)) = items.pop()
    {
        return Seq(format!("{name}(["), inner, "])");
    }
    Seq(format!("{name}("), items, ")")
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
fn quoted(s: &str) -> String {
    Json::from(s).to_string()
}
fn field(name: &str) -> String {
    if super::plain(name) {
        name.into()
    } else {
        quoted(name)
    }
}

pub(super) fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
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

fn cells(t: &Tensor, shape: &[usize], at: &mut usize) -> Doc {
    let Some((n, rest)) = shape.split_first() else {
        let text = scalar(t.dtype(), t.get(*at).expect("index inside the shape"));
        *at += 1;
        return Text(text);
    };
    list((0..*n).map(|_| cells(t, rest, at)))
}

fn dense(t: &Tensor) -> Doc {
    if t.len() <= CELLS && !t.is_empty() {
        return match cells(t, t.shape(), &mut 0) {
            Seq(open, items, close) => Seq(format!("{}{open}", t.dtype()), items, close),
            doc => call(&t.dtype().to_string(), [doc]),
        };
    }
    let start: Vec<_> = (0..t.len().min(6))
        .map(|i| scalar(t.dtype(), t.get(i).expect("index inside the shape")))
        .collect();
    let mut text = format!("{}{:?}", t.dtype(), t.shape());
    if !start.is_empty() {
        write!(text, " starting {}", start.join(", ")).unwrap();
    }
    Text(text)
}

fn table(text: &mut String, rows: &[String], columns: &[String], cells: &[Vec<String>]) {
    let lead = rows.iter().map(|r| r.chars().count()).max().unwrap_or(0);
    let widths: Vec<_> = (0..cells.first().map_or(0, Vec::len))
        .map(|j| {
            cells
                .iter()
                .map(|r| &r[j])
                .chain(columns.get(j))
                .map(|s| s.chars().count())
                .max()
                .unwrap_or(0)
        })
        .collect();
    let mut line = |head: &str, row: &[String]| {
        write!(text, "  {head:lead$}").unwrap();
        for (cell, width) in row.iter().zip(&widths) {
            write!(text, "  {cell:>width$}").unwrap();
        }
        text.push('\n');
    };
    if !columns.is_empty() {
        line("", columns);
    }
    for (head, row) in rows.iter().zip(cells) {
        line(head, row);
    }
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

impl Render<'_> {
    fn part(&self, p: &Part) -> Doc {
        Text(match p {
            Part::Name(i) => self.written(i.as_str()),
            Part::Var(v) => v.clone(),
        })
    }
    pub(super) fn rule(&self, c: &Clause) -> Doc {
        let triple = |t: &[Part; 3]| list(t.iter().map(|p| self.part(p)));
        call(
            "rule",
            [list(c.body().iter().map(triple)), triple(c.head())],
        )
    }
    fn axis(&self, a: &Axis) -> Doc {
        list(a.keys().iter().map(|k| Text(self.value_term(k))))
    }
    fn atom(&self, a: &Atom) -> Doc {
        match a {
            Atom::Decimal(n, _) if n.to_string() != "0" => {
                Text(decimal(&n.to_string()).unwrap_or_else(|| a.to_string()))
            }
            Atom::List(xs) => list(xs.iter().map(|x| self.atom(x))),
            _ => Text(self.display_atom(a)),
        }
    }
    /// The endpoints of a finished path. One that can have at most one
    /// endpoint reads as that value.
    fn path(&self, p: &Traversal) -> Doc {
        let mut known: Vec<_> = p.known().iter().map(|v| self.value(v)).collect();
        if p.bounds.max == Some(1) && known.len() == 1 {
            return known.remove(0);
        }
        list(known)
    }
    /// Reports with no notation of their own read as named arguments.
    pub(super) fn data(&self, v: &Json) -> Doc {
        match v {
            Json::Null => Text("none".into()),
            Json::String(s) => {
                let short = self.written(s);
                Text(if short == *s || short.starts_with('<') {
                    quoted(s)
                } else {
                    short
                })
            }
            Json::Array(items) => list(items.iter().map(|x| self.data(x))),
            Json::Object(fields) => {
                let kind = fields
                    .get("kind")
                    .and_then(Json::as_str)
                    .filter(|k| super::plain(k));
                Seq(
                    format!("{}(", kind.unwrap_or("")),
                    fields
                        .iter()
                        .filter(|(k, _)| kind.is_none() || *k != "kind")
                        .map(|(k, v)| {
                            let short = self.short(k);
                            let name = if short == *k { field(k) } else { short };
                            Field(name, Box::new(self.data(v)))
                        })
                        .collect(),
                    ")",
                )
            }
            _ => Text(v.to_string()),
        }
    }

    pub(super) fn value(&self, value: &Value) -> Doc {
        let text = |s: String| Text(s);
        match value {
            Value::Iri(i) => text(self.written(i.as_str())),
            Value::Term(t) => text(self.value_term(t)),
            Value::Vocabulary(i) => text(i.to_string()),
            Value::String(s) => text(quoted(s)),
            Value::Null => text("null".into()),
            Value::Bool(b) => text(b.to_string()),
            Value::Integer(n) => text(n.to_string()),
            Value::Float(x) => {
                if x.precision() == ebo_runtime::tensor::Precision::Float32 {
                    text(format!("{:?}", x.value() as f32))
                } else {
                    text(format!("{:?}", x.value()))
                }
            }
            Value::Tracked(x) => self.value(&x.primal().expect("validated array")),
            Value::List(items) => list(items.iter().map(|v| self.value(v))),
            Value::Tuple(items) => {
                let mut items: Vec<_> = items.iter().map(|v| self.value(v)).collect();
                // One item keeps its comma, as in source.
                if let [one] = items.as_slice() {
                    items = vec![Text(format!("{},", one.flat()))];
                }
                Seq("(".into(), items, ")")
            }
            Value::Record(fields) => call(
                "",
                fields
                    .iter()
                    .map(|(k, v)| Field(field(k), Box::new(self.value(v)))),
            ),
            Value::Map(m) => call(
                "map",
                [list(
                    m.values()
                        .map(|(k, v)| list([self.value(k), self.value(v)])),
                )],
            ),
            Value::Exact(a) => self.atom(a),
            Value::Dense(t) => dense(t),
            Value::Labeled(t) => dense(&t.positional().expect("validated axes")),
            Value::Bytes(b) => {
                let shown = b.slice(0..b.len().min(32)).expect("inside the bytes").hex();
                text(if b.len() > 32 {
                    format!("hex\"{shown}…\" of {} bytes", b.len())
                } else {
                    format!("hex\"{shown}\"")
                })
            }
            Value::Axis(a) => call("axis", [self.axis(a)]),
            Value::Keyed(k) => call(
                "keyed",
                [
                    self.axis(k.axis()),
                    list(k.values().iter().map(|n| Text(n.to_string()))),
                ],
            ),
            Value::Mapped(a, values) => call(
                "keyed",
                [self.axis(a), list(values.iter().map(|v| self.value(v)))],
            ),
            Value::Clause(c) => self.rule(c),
            Value::Theory(t) => call("theory", [list(t.rules().iter().map(|c| self.rule(c)))]),
            Value::Derivation(d) => {
                let r = d.report();
                let given = r["given"].as_u64().unwrap_or(0);
                let facts = r["facts"].as_u64().unwrap_or(0);
                let mut s = format!(
                    "{given} given · {} derived in {}",
                    facts.saturating_sub(given),
                    count(
                        r["rounds"].as_u64().unwrap_or(0) as usize,
                        "round",
                        "rounds"
                    )
                );
                if let Some(n) = r["shortcutFirings"].as_u64().filter(|n| *n > 0) {
                    write!(
                        s,
                        " · {}",
                        count(n as usize, "shortcut used", "shortcuts used")
                    )
                    .unwrap();
                }
                text(s)
            }
            Value::Traversal(p) => self.path(p),
            Value::Relationship(r) => text(self.relationship(&r.label)),
            Value::Shape(s) => Seq(
                "shape { ".into(),
                s.fields()
                    .map(|(name, _, b)| {
                        let mark = match (b.min, b.max) {
                            (1, Some(1)) => "",
                            (0, Some(1)) => "?",
                            (0, None) => "*",
                            (_, None) => "+",
                            _ => "",
                        };
                        Text(format!("{name}{mark}"))
                    })
                    .collect(),
                " }",
            ),
            Value::Projection(_, keys) => Seq(
                "{ ".into(),
                keys.iter().map(|k| Text(k.clone())).collect(),
                " }",
            ),
            Value::Pattern(p) => text(format!("pattern({})", p.columns.join(", "))),
            Value::Type(t) => text(self.names(&t.to_string())),
            Value::Function(_, id) => text(self.program.binding(*id).key().to_string()),
            Value::Lambda(_) | Value::Compiled(_) => text("function".into()),
            Value::Unary(op) => {
                let name = format!("{op:?}");
                text(name[..1].to_lowercase() + &name[1..])
            }
            Value::Linear(dtype, op) => text(format!("{} in {dtype:?}", op.name())),
            Value::Remembered(memo) => call("remember", [self.value(&memo.function)]),
            Value::Gradient(f) => call("gradient", [self.value(f)]),
            Value::Jacobian(f) => call("jacobian", [self.value(f)]),
            Value::Distribution(xs) => call("uniform", [list(xs.iter().map(|v| self.value(v)))]),
            Value::Shard(pairs) => list(
                pairs
                    .iter()
                    .map(|(x, y)| list([Text(x.to_string()), Text(y.to_string())])),
            ),
            Value::DotCheck(d) => text(format!(
                "{:?} in {:?} · {} · error {} · bound {}",
                d.candidate,
                d.precision,
                if d.within_tolerance() {
                    "accepted"
                } else {
                    "rejected"
                },
                d.error,
                d.bound
            )),
            Value::Module(_) => text("module".into()),
            Value::Namespace(v) => text(format!(
                "names from {}",
                count(v.len(), "source", "sources")
            )),
            Value::Single { name, origin, .. } => {
                text(format!("{name} from {}", self.place(origin)))
            }
            Value::Candidates(c) => list(c.iter().map(|x| {
                let from: Vec<_> = x.origins.iter().map(|o| self.place(o)).collect();
                Text(format!(
                    "{} from {}",
                    self.value(&x.value).flat(),
                    from.join(" and ")
                ))
            })),
            Value::Native(n) => text(match n {
                ebo_modules::standard::Native::Declaration(n)
                | ebo_modules::standard::Native::Namespace(n) => n.to_string(),
            }),
            Value::ResourceRoot(_, n) => text(n.to_string()),
            Value::Description(d) => {
                let mut body = d.expression_text();
                let mut names = vec![];
                for (i, p) in d.parameters().iter().enumerate().rev() {
                    body = body.replace(&format!("@{i}"), &p.label);
                    names.push(match p.domain {
                        Some(domain) => format!("{}: {domain}", p.label),
                        None => p.label.clone(),
                    });
                }
                names.reverse();
                for name in d.captures().keys() {
                    body = body.replace(&format!("#{name}"), name);
                }
                let mut s = match d.form() {
                    Form::Exists => format!("exists {} · {body}", names.join(", ")),
                    _ if names.is_empty() => body,
                    _ => format!("({}) → {body}", names.join(", ")),
                };
                for (k, v) in d.captures() {
                    write!(s, " · {k} = {v}").unwrap();
                }
                text(s)
            }
            Value::Syntax(s) => {
                let r = s.report();
                let names = r["bindings"]
                    .as_object()
                    .map_or(vec![], |b| b.keys().cloned().collect());
                let nodes = r["nodes"].as_array().map_or(0, Vec::len);
                text(format!(
                    "syntax of {} · {}",
                    names.join(", "),
                    count(nodes, "node", "nodes")
                ))
            }
            Value::ResourceSyntax(s) => text(format!("syntax {}", quoted(s.text().trim()))),
            Value::VerifiedCode(c) => {
                let r = c.receipt();
                text(format!(
                    "{} · {} · verified · {} instructions",
                    self.data(&r["result"]).flat(),
                    r["resultType"].as_str().unwrap_or("?"),
                    r["instructions"]
                ))
            }
            Value::Graph(g) => text(format!(
                "{} · {}",
                count(g.dataset.triple_count(), "triple", "triples"),
                count(g.dataset.blank_count(), "blank node", "blank nodes")
            )),
            Value::Snapshot(v) => text(format!(
                "{} · {} · {}",
                v.name,
                v.profile.name(),
                count(v.facts().len(), "triple", "triples")
            )),
            _ => self.data(&json_value(value)),
        }
    }

    pub(super) fn block(&self, text: &mut String, name: &str, value: &Value) {
        match value {
            Value::List(items) | Value::Tuple(items) if items.iter().any(block) => {
                for (i, v) in items.iter().enumerate() {
                    self.describe(text, &format!("{name}[{i}]"), v);
                }
            }
            Value::Record(fields) if fields.values().any(block) => {
                for (k, v) in fields {
                    self.describe(text, &format!("{name}::{}", field(k)), v);
                }
            }
            Value::Vocabulary(i) => writeln!(text, "{name}:: = {i}").unwrap(),
            Value::Function(_, id) => {
                writeln!(text, "{name} · {}", self.program.signature(*id)).unwrap()
            }
            Value::Graph(_)
            | Value::Snapshot(_)
            | Value::Derivation(_)
            | Value::Module(_)
            | Value::Namespace(_)
            | Value::Single { .. }
            | Value::Description(_)
            | Value::DotCheck(_)
            | Value::Syntax(_)
            | Value::ResourceSyntax(_)
            | Value::VerifiedCode(_) => self.value(value).line(text, &format!("{name} · ")),
            Value::Labeled(t) => {
                let shape = t.shape();
                let positional = t.positional().expect("validated axes");
                if shape.len() > 2 || shape.is_empty() || positional.len() > 200 {
                    return self.value(value).line(text, &format!("{name} = "));
                }
                let keys: Vec<Vec<String>> = match t.axis_values() {
                    Value::List(axes) => axes
                        .iter()
                        .zip(shape)
                        .map(|(a, n)| match a {
                            Value::Axis(a) => a.keys().iter().map(|k| self.term(k)).collect(),
                            _ => (0..*n).map(|i| i.to_string()).collect(),
                        })
                        .collect(),
                    _ => unreachable!("axes are a list"),
                };
                let width = shape.get(1).copied().unwrap_or(1);
                let rows: Vec<Vec<_>> = (0..shape[0])
                    .map(|i| {
                        (0..width)
                            .map(|j| {
                                let at = i * width + j;
                                scalar(t.dtype(), positional.get(at).expect("inside the shape"))
                            })
                            .collect()
                    })
                    .collect();
                writeln!(text, "{name} · {}{shape:?}", t.dtype()).unwrap();
                table(
                    text,
                    &keys[0],
                    keys.get(1).map_or(&[], Vec::as_slice),
                    &rows,
                );
            }
            Value::Cells(c) => {
                let [m, n] = c.shape();
                let dtype = c.dtype().map_or(String::new(), |d| format!("{d}"));
                writeln!(text, "{name} · cells {dtype}[{m}, {n}]").unwrap();
                let keys: Vec<Vec<String>> = match c.axis_values() {
                    Value::List(axes) => axes
                        .iter()
                        .zip([m, n])
                        .map(|(a, n)| match a {
                            Value::Axis(a) => a.keys().iter().map(|k| self.term(k)).collect(),
                            _ => (0..n).map(|i| i.to_string()).collect(),
                        })
                        .collect(),
                    _ => return,
                };
                let shown: Vec<_> = c
                    .entries()
                    .take(200)
                    .map(|(status, v, _)| v.map_or(status.into(), |v| self.value(v).flat()))
                    .collect();
                if n == 0 || shown.len() < m * n {
                    return;
                }
                let rows: Vec<_> = shown.chunks(n).map(<[String]>::to_vec).collect();
                table(text, &keys[0], &keys[1], &rows);
                for (i, (status, _, reason)) in c.entries().enumerate() {
                    if let Some(reason) = reason {
                        writeln!(
                            text,
                            "  {} {} · {status} · {}",
                            keys[0][i / n],
                            keys[1][i % n],
                            self.names(reason)
                        )
                        .unwrap();
                    }
                }
            }
            Value::Placement(p) => {
                write!(
                    text,
                    "{name} · {} · {} work units direct · {} cached",
                    if p.cached { "cached" } else { "direct" },
                    p.direct_work,
                    p.cached_work
                )
                .unwrap();
                if let Some(why) = p.refused {
                    write!(text, " · {why}").unwrap();
                }
                text.push('\n');
                for (i, t) in p.outputs.iter().enumerate() {
                    self.relation(text, &format!("{name}[{i}]"), t);
                }
            }
            Value::RuleProof(p) => {
                self.rule(p.claim())
                    .line(text, &format!("{name} · {} · ", p.status()));
                let r = p.report();
                for (i, step) in r["proof"].as_array().into_iter().flatten().enumerate() {
                    if let Some(n) = step["assume"].as_u64() {
                        writeln!(text, "  #{i} premise {}", n + 1).unwrap();
                    } else {
                        let a = &step["apply"];
                        writeln!(text, "  #{i} rule {} from {}", a["rule"], a["inputs"]).unwrap();
                    }
                }
                let c = &r["counterexample"];
                let row = |t: &Json| {
                    t.as_array()
                        .into_iter()
                        .flatten()
                        .map(|x| match x["fresh"].as_u64() {
                            Some(n) => format!("x{n}"),
                            None => self.short(x.as_str().unwrap_or("?")),
                        })
                        .collect::<Vec<_>>()
                        .join(" ")
                };
                for t in c["premises"].as_array().into_iter().flatten() {
                    writeln!(text, "  given {}.", row(t)).unwrap();
                }
                for t in c["missing"].as_array().filter(|t| !t.is_empty()).iter() {
                    // One row or several rows, depending on the claim.
                    if t[0].is_array() {
                        for t in *t {
                            writeln!(text, "  no {}.", row(t)).unwrap();
                        }
                    } else {
                        writeln!(text, "  no {}.", row(&c["missing"])).unwrap();
                    }
                }
            }
            Value::RuleDiscovery(d) => {
                let r = d.report();
                writeln!(
                    text,
                    "{name} · {} · {} of {} rules proved",
                    r["status"].as_str().unwrap_or("?"),
                    r["proved"],
                    r["checked"]
                )
                .unwrap();
                for p in d.results().iter().filter(|p| p.status() == "proved") {
                    self.rule(p.claim()).line(text, "  ");
                }
            }
            Value::RulePlan(p) => {
                let r = p.report();
                let shortcuts = p.shortcuts();
                writeln!(
                    text,
                    "{name} · {} rules · {}",
                    r["base"],
                    count(shortcuts.len(), "shortcut", "shortcuts")
                )
                .unwrap();
                for p in shortcuts {
                    self.rule(p.claim()).line(text, "  ");
                }
            }
            Value::Evidence(e) => {
                let r = e.report();
                let row = |t: &Json| {
                    t.as_array()
                        .into_iter()
                        .flatten()
                        .map(|x| self.short(x.as_str().unwrap_or("?")))
                        .collect::<Vec<_>>()
                        .join(" ")
                };
                writeln!(
                    text,
                    "{name} · {} · {}.",
                    r["status"].as_str().unwrap_or("?"),
                    row(&r["goal"])
                )
                .unwrap();
                for node in r["nodes"].as_array().into_iter().flatten() {
                    write!(text, "  #{} {}.", node["id"], row(&node["triple"])).unwrap();
                    let supports = node["supports"].as_array().map_or(&[][..], Vec::as_slice);
                    if supports.is_empty() || node["origins"].is_array() {
                        text.push_str(" asserted");
                    }
                    for (i, s) in supports.iter().enumerate() {
                        let or = if i == 0 { "" } else { " or" };
                        let from = self.data(&s["inputs"]).flat();
                        write!(text, "{or} rule {} from {from}", s["rule"]).unwrap();
                    }
                    text.push('\n');
                }
            }
            Value::Traversal(p) if block(value) => {
                write!(text, "{name}").unwrap();
                if p.complete() && p.valid() && !p.keys.is_empty() {
                    self.path(p).line(text, " = ");
                } else {
                    write!(text, " · {}", p.status()).unwrap();
                    if p.keys.is_empty() {
                        text.push('\n');
                    } else {
                        self.path(p).line(text, " · found ");
                    }
                }
                for (issue, reasons) in &p.obligations {
                    for reason in reasons {
                        writeln!(text, "  {} · {}", issue.name(), self.names(reason)).unwrap();
                    }
                }
                if p.explain {
                    for (key, proofs) in &p.keys {
                        writeln!(text, "  why {}", self.value_term(key)).unwrap();
                        self.proofs(text, ebo_runtime::algebra::listed(proofs), "  ");
                    }
                    self.derivations(text, &p.existential, "  ");
                    for check in &p.checks {
                        self.check(text, check, "  ");
                    }
                }
            }
            _ => self.value(value).line(text, &format!("{name} = ")),
        }
    }

    pub(super) fn relation(&self, text: &mut String, name: &str, t: &Relation) {
        let (m, n) = t.dimensions();
        write!(
            text,
            "{name} · {:?} {m}×{n} · {} nonzero",
            t.algebra(),
            t.entries().len()
        )
        .unwrap();
        if let Some(chosen) = t.plan().iter().find(|p| p.selected) {
            write!(text, " · {:?} · {} work units", chosen.kernel, chosen.work).unwrap();
        }
        text.push('\n');
        if m > 0 && m * n.max(1) <= CELLS {
            let keys = |a: &Axis| a.keys().iter().map(|k| self.term(k)).collect::<Vec<_>>();
            let rows: Vec<Vec<_>> = (0..m)
                .map(|i| {
                    (0..t.columns().map_or(1, |_| n))
                        .map(|j| super::tensor::weight(t, t.get(i, j).unwrap()).to_string())
                        .collect()
                })
                .collect();
            let columns = t.columns().map(keys).unwrap_or_default();
            table(text, &keys(t.rows()), &columns, &rows);
        }
        for p in t.plan().iter().filter(|p| !p.measured_ns.is_empty()) {
            writeln!(
                text,
                "  {:?} · {} layout bytes · {:?} ns",
                p.kernel, p.layout_bytes, p.measured_ns
            )
            .unwrap();
        }
    }
}
