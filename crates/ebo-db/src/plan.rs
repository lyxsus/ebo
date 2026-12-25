//! Turns a parsed query into the records that `sparql.ebo` evaluates. Nothing
//! is optimised here. GRAPH moves down into the patterns it contains.
use crate::sparql::{
    algebra::{
        AggregateExpression, AggregateFunction, Expression, Function, GraphPattern,
        OrderExpression, PropertyPathExpression, QueryDataset,
    },
    term::{GroundTerm, NamedNodePattern, TermPattern},
};
use crate::{R, data};
use ebo_runtime::program::Value;
use oxrdf::{BlankNode, Literal, NamedNode, NamedOrBlankNode, Term, Triple, Variable, vocab::xsd};
use std::collections::BTreeSet;

type Names = BTreeSet<String>;

pub fn record<const N: usize>(fields: [(&str, Value); N]) -> Value {
    Value::Record(fields.into_iter().map(|(k, v)| (k.to_owned(), v)).collect())
}
fn text(s: &str) -> Value {
    Value::String(s.into())
}
fn list(xs: Vec<Value>) -> Value {
    Value::List(xs.into())
}
fn names<'a>(xs: impl IntoIterator<Item = &'a String>) -> Value {
    list(xs.into_iter().map(|s| text(s)).collect())
}
fn number(n: usize) -> R<Value> {
    Ok(Value::Integer(i64::try_from(n)?))
}

fn slot(open: Option<&str>, term: Option<&Term>) -> R<Value> {
    let inline = term.and_then(data::inline);
    Ok(record([
        ("open", Value::Bool(open.is_some())),
        ("name", text(open.unwrap_or(""))),
        ("key", text(&term.map_or(Ok(String::new()), data::key)?)),
        ("inline", Value::Integer(inline.unwrap_or(data::NONE))),
        ("current", Value::Bool(false)),
    ]))
}
fn constant(term: impl Into<Term>) -> R<Value> {
    slot(None, Some(&term.into()))
}
fn ground(term: &GroundTerm) -> R<Term> {
    Ok(match term {
        GroundTerm::NamedNode(n) => n.clone().into(),
        GroundTerm::Literal(l) => l.clone().into(),
        GroundTerm::Triple(t) => {
            Triple::new(t.subject.clone(), t.predicate.clone(), ground(&t.object)?).into()
        }
    })
}
/// The variable that a blank node of a pattern stands for.
pub fn blank(b: &BlankNode) -> String {
    format!("_:{}", b.as_str())
}

/// Where a pattern looks for its triples.
#[derive(Clone)]
enum Graph {
    Default,
    Named(NamedNode),
    Open(String),
    /// The one graph that EachGraph is looking at.
    Current,
}

/// A translated operator with the variables it mentions and always binds.
struct Node {
    op: &'static str,
    fields: Vec<(&'static str, Value)>,
    vars: Names,
    sure: Names,
    /// Read by the operator's own expressions or its right side.
    seen: Names,
    /// Bound for certain where `seen` is read.
    known: Names,
}
impl Node {
    fn new(op: &'static str, vars: Names, sure: Names) -> Self {
        Self {
            op,
            fields: vec![],
            vars,
            sure,
            seen: Names::new(),
            known: Names::new(),
        }
    }
    fn with(mut self, name: &'static str, value: Value) -> Self {
        self.fields.push((name, value));
        self
    }
    fn reads(mut self, seen: Names, known: Names) -> Self {
        self.seen = seen;
        self.known = known;
        self
    }
}

pub struct Planner {
    /// What IRI() resolves relative references against.
    base: Option<String>,
    ids: i64,
    /// Variables of an inner SELECT that must not meet a graph variable of the
    /// same name outside it.
    renamed: Vec<(String, String)>,
    /// Triple term patterns that the patterns being read contain. Each is
    /// matched by taking apart what a hidden variable holds.
    quoted: Vec<(String, Value)>,
    /// Which solutions BNODE("label") is being called for.
    scope: String,
}
impl Planner {
    pub fn new(base: Option<String>) -> Self {
        Self {
            base,
            ids: 0,
            renamed: vec![],
            quoted: vec![],
            scope: String::new(),
        }
    }
    /// The record for `answer` of main.ebo.
    pub fn request(
        &mut self,
        pattern: &GraphPattern,
        // What plan.ebo made of the pattern, if it could.
        planned: Option<Value>,
        dataset: Option<&QueryDataset>,
        union: bool,
        stated: bool,
        [rep, same]: [i64; 2],
    ) -> R<Value> {
        let graphs = |list_of: &[NamedNode]| -> R<Value> {
            Ok(list(
                list_of
                    .iter()
                    .map(|n| constant(n.clone()))
                    .collect::<R<_>>()?,
            ))
        };
        let named = dataset.and_then(|d| d.named.as_deref());
        let node = match planned {
            Some(node) => node,
            None => {
                let node = self.pattern(pattern, &Graph::Default)?;
                self.finish(node)
            }
        };
        let now = Literal::new_typed_literal(now(), xsd::DATE_TIME);
        Ok(record([
            ("node", node),
            ("rep", Value::Integer(rep)),
            ("same", Value::Integer(same)),
            (
                "dataset",
                record([
                    ("given", Value::Bool(dataset.is_some())),
                    ("union", Value::Bool(union)),
                    ("graphs", graphs(dataset.map_or(&[], |d| &d.default))?),
                    ("named", graphs(named.unwrap_or(&[]))?),
                    ("everyNamed", Value::Bool(named.is_none())),
                    // Whether to leave out what was derived.
                    ("stated", Value::Bool(stated)),
                ]),
            ),
            ("now", text(&data::key(&now.into())?)),
            // Random for each request.
            ("seed", text(BlankNode::default().as_str())),
        ]))
    }

    fn finish(&mut self, node: Node) -> Value {
        self.ids += 1;
        let mut fields: Vec<(String, Value)> = node
            .fields
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v))
            .collect();
        fields.extend([
            ("op".to_owned(), text(node.op)),
            ("id".to_owned(), Value::Integer(self.ids)),
            ("vars".to_owned(), names(&node.vars)),
            ("seen".to_owned(), names(&node.seen)),
            ("sure".to_owned(), names(&node.known)),
        ]);
        Value::Record(fields.into_iter().collect())
    }
    fn var(&self, v: &Variable) -> String {
        self.renamed
            .iter()
            .rev()
            .find(|(old, _)| old == v.as_str())
            .map_or_else(|| v.as_str().to_owned(), |(_, new)| new.clone())
    }

    fn term(&mut self, t: &TermPattern, vars: &mut Names) -> R<Value> {
        let name = match t {
            TermPattern::NamedNode(n) => return constant(n.clone()),
            TermPattern::Literal(l) => return constant(l.clone()),
            TermPattern::Triple(t) => {
                if let Some(ground) = fixed(t) {
                    return constant(ground);
                }
                self.ids += 1;
                let name = format!("?{}", self.ids);
                // Outer patterns go before the ones inside them.
                let at = self.quoted.len();
                self.quoted.push((name.clone(), Value::Bool(false)));
                let s = self.term(&t.subject, vars)?;
                let p = match &t.predicate {
                    NamedNodePattern::NamedNode(n) => constant(n.clone())?,
                    NamedNodePattern::Variable(v) => {
                        self.term(&TermPattern::Variable(v.clone()), vars)?
                    }
                };
                let o = self.term(&t.object, vars)?;
                self.quoted[at].1 = record([("name", text(&name)), ("s", s), ("p", p), ("o", o)]);
                return slot(Some(&name), None);
            }
            TermPattern::BlankNode(b) => blank(b),
            TermPattern::Variable(v) => self.var(v),
        };
        let value = slot(Some(&name), None);
        vars.insert(name);
        value
    }
    fn graph(graph: &Graph, vars: &mut Names) -> R<Value> {
        let (kind, slot) = match graph {
            Graph::Default => return Ok(record([("kind", text("default"))])),
            Graph::Named(n) => ("slot", constant(n.clone())?),
            Graph::Current => {
                let mut current = slot(None, None)?;
                if let Value::Record(fields) = &mut current {
                    fields.insert("current".to_owned(), Value::Bool(true));
                }
                ("slot", current)
            }
            Graph::Open(v) => {
                vars.insert(v.clone());
                ("slot", slot(Some(v), None)?)
            }
        };
        Ok(record([("kind", text(kind)), ("slot", slot)]))
    }
    fn path(p: &PropertyPathExpression) -> R<Value> {
        use PropertyPathExpression as P;
        let one = |op: &str, a: &P| -> R<Value> {
            Ok(record([("op", text(op)), ("path", Self::path(a)?)]))
        };
        let two = |op: &str, a: &P, b: &P| -> R<Value> {
            Ok(record([
                ("op", text(op)),
                ("left", Self::path(a)?),
                ("right", Self::path(b)?),
            ]))
        };
        match p {
            P::NamedNode(n) => Ok(record([
                ("op", text("Step")),
                ("term", constant(n.clone())?),
            ])),
            P::Reverse(a) => one("Reverse", a),
            P::Sequence(a, b) => two("Sequence", a, b),
            P::Alternative(a, b) => two("Alternative", a, b),
            P::ZeroOrMore(a) => one("ZeroOrMore", a),
            P::OneOrMore(a) => one("OneOrMore", a),
            P::ZeroOrOne(a) => one("ZeroOrOne", a),
            P::NegatedPropertySet(ns) => Ok(record([
                ("op", text("Not")),
                (
                    "terms",
                    list(ns.iter().map(|n| constant(n.clone())).collect::<R<_>>()?),
                ),
            ])),
        }
    }
    /// The graphs themselves, for GRAPH ?g around something without a triple.
    fn graphs(graph: &Graph) -> R<Option<Node>> {
        let mut vars = Names::new();
        Ok(match Self::graph(graph, &mut vars)? {
            Value::Record(mut r) => r
                .remove("slot")
                .map(|s| Node::new("Graphs", vars.clone(), vars).with("slot", s)),
            _ => None,
        })
    }

    fn pattern(&mut self, p: &GraphPattern, graph: &Graph) -> R<Node> {
        use GraphPattern as G;
        let node = match p {
            G::Bgp { patterns } => {
                if patterns.is_empty()
                    && let Some(node) = Self::graphs(graph)?
                {
                    return Ok(node);
                }
                let mut vars = Names::new();
                let mut goals = vec![];
                for t in patterns {
                    let predicate = match &t.predicate {
                        NamedNodePattern::NamedNode(n) => constant(n.clone())?,
                        NamedNodePattern::Variable(v) => {
                            self.term(&TermPattern::Variable(v.clone()), &mut vars)?
                        }
                    };
                    goals.push(record([
                        ("s", self.term(&t.subject, &mut vars)?),
                        ("p", predicate),
                        ("o", self.term(&t.object, &mut vars)?),
                        ("g", Self::graph(graph, &mut vars)?),
                    ]));
                }
                let hidden: Names = self.quoted.iter().map(|q| q.0.clone()).collect();
                let all = &vars | &hidden;
                let node = Node::new("Bgp", all.clone(), all).with("patterns", list(goals));
                self.unquoted(node, vars)
            }
            G::Path {
                subject,
                path,
                object,
            } => {
                let mut vars = Names::new();
                let s = self.term(subject, &mut vars)?;
                let o = self.term(object, &mut vars)?;
                let g = Self::graph(graph, &mut vars)?;
                let hidden: Names = self.quoted.iter().map(|q| q.0.clone()).collect();
                let all = &vars | &hidden;
                let node = Node::new("Path", all.clone(), all)
                    .with("s", s)
                    .with("o", o)
                    .with("g", g)
                    .with("path", Self::path(path)?);
                self.unquoted(node, vars)
            }
            G::Join { left, right } => self.both("Join", left, right, graph)?,
            G::Union { left, right } => self.both("Union", left, right, graph)?,
            G::Minus { left, right } => {
                let shared = match graph {
                    Graph::Open(v) => v.as_str(),
                    _ => "",
                };
                self.both("Minus", left, right, graph)?
                    .with("shared", text(shared))
            }
            G::LeftJoin {
                left,
                right,
                expression,
            } => {
                let mut node = self.both("LeftJoin", left, right, graph)?;
                let (tests, seen) = self.tests(expression.as_ref(), graph)?;
                node.seen.extend(seen);
                node.with("tests", tests)
            }
            G::Filter { expr, inner } => {
                let inner = self.pattern(inner, graph)?;
                let (tests, seen) = self.tests(Some(expr), graph)?;
                self.around("Filter", inner, seen).with("tests", tests)
            }
            G::Extend {
                inner,
                variable,
                expression,
            } => {
                // BIND and SELECT expressions that follow one another see the
                // same solutions.
                let mut base = inner.as_ref();
                while let G::Extend { inner, .. } = base {
                    base = inner;
                }
                let inner = self.pattern(inner, graph)?;
                self.scope = format!("{base:p}");
                let (expression, seen) = self.expression(expression, graph)?;
                let name = self.var(variable);
                let mut node = self.around("Extend", inner, seen);
                node.vars.insert(name.clone());
                node.with("name", text(&name))
                    .with("expression", expression)
            }
            G::Graph { name, inner } => {
                return match name {
                    NamedNodePattern::NamedNode(n) => {
                        let graph = Graph::Named(n.clone());
                        let node = self.pattern(inner, &graph)?;
                        // A graph that is not there matches nothing, not even
                        // a pattern without triples.
                        if needs_triple(inner) {
                            return Ok(node);
                        }
                        let there = Self::graphs(&graph)?.ok_or("expected a graph")?;
                        Ok(self.pair("Join", there, node))
                    }
                    NamedNodePattern::Variable(v) => {
                        // Inside, ?g is a variable like any other: the graph is
                        // matched to it only after the pattern is solved.
                        let used = format!("{v:?}");
                        let v = self.var(v);
                        if !at_once(inner, &used) {
                            let node = self.pattern(inner, &Graph::Current)?;
                            let mut vars = node.vars.clone();
                            let mut sure = node.sure.clone();
                            vars.insert(v.clone());
                            sure.insert(v.clone());
                            return Ok(Node::new("EachGraph", vars, sure)
                                .with("name", text(&v))
                                .with("inner", self.finish(node)));
                        }
                        if !format!("{inner:?}").contains(&used) {
                            return self.in_graphs(inner, v);
                        }
                        self.ids += 1;
                        let hidden = format!("{v}#{}", self.ids);
                        let node = self.in_graphs(inner, hidden.clone())?;
                        let mut vars = node.vars.clone();
                        let mut sure = node.sure.clone();
                        vars.remove(&hidden);
                        sure.remove(&hidden);
                        vars.insert(v.clone());
                        sure.insert(v.clone());
                        Ok(Node::new("GraphName", vars, sure)
                            .with("name", text(&v))
                            .with("hidden", text(&hidden))
                            .with("inner", self.finish(node)))
                    }
                };
            }
            G::Values {
                variables,
                bindings,
            } => {
                let columns: Vec<String> = variables.iter().map(|v| self.var(v)).collect();
                let mut rows = vec![];
                for row in bindings {
                    let cells = row
                        .iter()
                        .map(|c| match c {
                            Some(t) => Ok(text(&data::key(&ground(t)?)?)),
                            None => Ok(text("E\u{1}")),
                        })
                        .collect::<R<_>>()?;
                    rows.push(list(cells));
                }
                let sure = (0..columns.len())
                    .filter(|k| bindings.iter().all(|r| r[*k].is_some()))
                    .map(|k| columns[k].clone())
                    .collect();
                Node::new("Values", columns.iter().cloned().collect(), sure)
                    .with("names", names(&columns))
                    .with("rows", list(rows))
            }
            G::OrderBy { inner, expression } => {
                let inner = self.pattern(inner, graph)?;
                let mut keys = vec![];
                for e in expression {
                    let (e, down) = match e {
                        OrderExpression::Asc(e) => (e, false),
                        OrderExpression::Desc(e) => (e, true),
                    };
                    let (value, _) = self.expression(e, graph)?;
                    keys.push(record([("expression", value), ("down", Value::Bool(down))]));
                }
                self.around("OrderBy", inner, Names::new())
                    .with("keys", list(keys))
            }
            G::Project { inner, variables } => {
                let mut columns: Vec<String> = variables.iter().map(|v| self.var(v)).collect();
                let depth = self.renamed.len();
                if let Graph::Open(g) = graph
                    && !columns.contains(g)
                {
                    self.ids += 1;
                    self.renamed.push((g.clone(), format!("{g}#{}", self.ids)));
                    columns.push(g.clone());
                }
                let inner = self.pattern(inner, graph);
                self.renamed.truncate(depth);
                let mut node = self.around("Project", inner?, Names::new());
                node.sure.retain(|n| columns.contains(n));
                node.vars = columns.iter().cloned().collect();
                node.with("names", names(&columns))
            }
            G::Distinct { inner } | G::Reduced { inner } => {
                let inner = self.pattern(inner, graph)?;
                self.around("Distinct", inner, Names::new())
            }
            G::Slice {
                inner,
                start,
                length,
            } => {
                if matches!(graph, Graph::Open(_)) {
                    return Err("LIMIT and OFFSET inside GRAPH ?variable are not supported".into());
                }
                let inner = self.pattern(inner, graph)?;
                self.around("Slice", inner, Names::new())
                    .with("low", number(*start)?)
                    .with("count", length.map_or(Ok(Value::Integer(-1)), number)?)
            }
            G::Group {
                inner,
                variables,
                aggregates,
            } => {
                let mut columns: Vec<String> = variables.iter().map(|v| self.var(v)).collect();
                if let Graph::Open(g) = graph {
                    if columns.is_empty() {
                        return Err(
                            "an aggregate without GROUP BY inside GRAPH ?variable is not supported"
                                .into(),
                        );
                    }
                    if !columns.contains(g) {
                        columns.push(g.clone());
                    }
                }
                let inner = self.pattern(inner, graph)?;
                let mut made = vec![];
                let mut vars: Names = columns.iter().cloned().collect();
                for (v, a) in aggregates {
                    let name = self.var(v);
                    made.push(self.aggregate(&name, a, graph)?);
                    vars.insert(name);
                }
                let mut node = self.around("Group", inner, Names::new());
                node.sure.retain(|n| columns.contains(n));
                node.vars = vars;
                node.with("names", names(&columns))
                    .with("aggregates", list(made))
            }
            G::Service { .. } => return Err("SERVICE is not supported".into()),
            #[allow(unreachable_patterns)] // LATERAL, from the sep-0006 feature of spargebra
            _ => return Err("LATERAL is not supported".into()),
        };
        Ok(node)
    }
    /// Take apart the triple terms that `node` bound, leaving `vars`.
    fn unquoted(&mut self, node: Node, vars: Names) -> Node {
        if self.quoted.is_empty() {
            return node;
        }
        let goals = std::mem::take(&mut self.quoted);
        Node::new("Unquote", vars.clone(), vars)
            .with("goals", list(goals.into_iter().map(|g| g.1).collect()))
            .with("inner", self.finish(node))
    }
    /// A pattern inside each named graph, with the graph in the variable `v`.
    fn in_graphs(&mut self, inner: &GraphPattern, v: String) -> R<Node> {
        let graph = Graph::Open(v.clone());
        let node = self.pattern(inner, &graph)?;
        // Something that binds no graph holds once for each graph.
        if node.sure.contains(&v) {
            return Ok(node);
        }
        let all = Self::graphs(&graph)?.ok_or("expected a graph")?;
        Ok(self.pair("Join", all, node))
    }
    /// An operator over one other, which it reads `seen` from.
    fn around(&mut self, op: &'static str, inner: Node, seen: Names) -> Node {
        Node::new(op, inner.vars.clone(), inner.sure.clone())
            .reads(seen, inner.sure.clone())
            .with("inner", self.finish(inner))
    }
    fn both(
        &mut self,
        op: &'static str,
        left: &GraphPattern,
        right: &GraphPattern,
        graph: &Graph,
    ) -> R<Node> {
        let left = self.pattern(left, graph)?;
        let right = self.pattern(right, graph)?;
        Ok(self.pair(op, left, right))
    }
    fn pair(&mut self, op: &'static str, left: Node, right: Node) -> Node {
        let vars = if op == "Minus" {
            left.vars.clone()
        } else {
            &left.vars | &right.vars
        };
        let sure = match op {
            "Join" => &left.sure | &right.sure,
            "Union" => &left.sure & &right.sure,
            _ => left.sure.clone(),
        };
        Node::new(op, vars, sure)
            .reads(right.vars.clone(), left.sure.clone())
            .with("left", self.finish(left))
            .with("right", self.finish(right))
    }

    /// The conditions of a filter, each on its own so it can apply early.
    fn tests(&mut self, e: Option<&Expression>, graph: &Graph) -> R<(Value, Names)> {
        let (mut parts, mut todo, mut seen) = (vec![], vec![], Names::new());
        todo.extend(e);
        while let Some(e) = todo.pop() {
            if let Expression::And(a, b) = e {
                todo.extend([b.as_ref(), a]);
            } else {
                let (value, vars) = self.expression(e, graph)?;
                parts.push(value);
                seen.extend(vars);
            }
        }
        Ok((list(parts), seen))
    }
    fn aggregate(&mut self, name: &str, a: &AggregateExpression, graph: &Graph) -> R<Value> {
        let (function, expression, distinct, separator) = match a {
            AggregateExpression::CountSolutions { distinct } => {
                ("CountRows", record([]), *distinct, " ")
            }
            AggregateExpression::FunctionCall {
                name,
                expr,
                distinct,
            } => {
                let (function, separator) = match name {
                    AggregateFunction::Count => ("Count", " "),
                    AggregateFunction::Sum => ("Sum", " "),
                    AggregateFunction::Avg => ("Avg", " "),
                    AggregateFunction::Min => ("Min", " "),
                    AggregateFunction::Max => ("Max", " "),
                    AggregateFunction::Sample => ("Sample", " "),
                    AggregateFunction::GroupConcat { separator } => {
                        ("GroupConcat", separator.as_deref().unwrap_or(" "))
                    }
                    AggregateFunction::Custom(n) => {
                        return Err(format!("the aggregate {n} is not supported").into());
                    }
                };
                (
                    function,
                    self.expression(expr, graph)?.0,
                    *distinct,
                    separator,
                )
            }
        };
        Ok(record([
            ("name", text(name)),
            ("fn", text(function)),
            ("expression", expression),
            ("distinct", Value::Bool(distinct)),
            ("separator", text(separator)),
        ]))
    }

    /// An expression and the variables it reads.
    fn expression(&mut self, e: &Expression, graph: &Graph) -> R<(Value, Names)> {
        use Expression as E;
        let mut vars = Names::new();
        let mut extra: Vec<(String, Value)> = vec![];
        let mut extra_args = vec![];
        let mut fresh = false;
        let mut set = |k: &str, v: Value| extra.push((k.to_owned(), v));
        let (op, args): (&str, Vec<&Expression>) = match e {
            E::NamedNode(n) => {
                set("key", text(&data::key(&n.clone().into())?));
                ("Constant", vec![])
            }
            E::Literal(l) => {
                set("key", text(&data::key(&l.clone().into())?));
                ("Constant", vec![])
            }
            E::Variable(v) | E::Bound(v) => {
                let name = self.var(v);
                set("name", text(&name));
                vars.insert(name);
                let bound = matches!(e, E::Bound(_));
                (if bound { "Bound" } else { "Variable" }, vec![])
            }
            E::Or(a, b) => ("Or", vec![a, b]),
            E::And(a, b) => ("And", vec![a, b]),
            E::Equal(a, b) => ("Equal", vec![a, b]),
            E::SameTerm(a, b) => ("SameTerm", vec![a, b]),
            E::Greater(a, b) => ("Greater", vec![a, b]),
            E::GreaterOrEqual(a, b) => ("GreaterOrEqual", vec![a, b]),
            E::Less(a, b) => ("Less", vec![a, b]),
            E::LessOrEqual(a, b) => ("LessOrEqual", vec![a, b]),
            E::In(a, xs) => ("In", std::iter::once(a.as_ref()).chain(xs).collect()),
            E::Add(a, b) => ("Add", vec![a, b]),
            E::Subtract(a, b) => ("Subtract", vec![a, b]),
            E::Multiply(a, b) => ("Multiply", vec![a, b]),
            E::Divide(a, b) => ("Divide", vec![a, b]),
            E::UnaryPlus(a) => ("Plus", vec![a]),
            E::UnaryMinus(a) => ("Negate", vec![a]),
            E::Not(a) => ("Not", vec![a]),
            E::Exists(p) => {
                let inner = self.pattern(p, graph)?;
                vars.extend(inner.vars.iter().cloned());
                set("inner", self.finish(inner));
                ("Exists", vec![])
            }
            E::If(a, b, c) => ("If", vec![a, b, c]),
            E::Coalesce(xs) => ("Coalesce", xs.iter().collect()),
            E::FunctionCall(Function::Now, _) => ("Now", vec![]),
            E::FunctionCall(f, xs) => {
                set("name", text(&function(f)?));
                if matches!(f, Function::Iri)
                    && let Some(base) = &self.base
                {
                    extra_args.push(plain(base)?);
                }
                if matches!(
                    f,
                    Function::Rand | Function::Uuid | Function::StrUuid | Function::BNode
                ) {
                    fresh = true;
                    let scope = if matches!(f, Function::BNode) && !xs.is_empty() {
                        self.scope.clone()
                    } else {
                        self.ids += 1;
                        self.ids.to_string()
                    };
                    extra_args.push(plain(&scope)?);
                }
                ("Call", xs.iter().collect())
            }
        };
        let mut values = vec![];
        for a in args {
            let (value, more) = self.expression(a, graph)?;
            fresh |= matches!(&value, Value::Record(r) if matches!(r.get("fresh"), Some(Value::Bool(true))));
            values.push(value);
            vars.extend(more);
        }
        values.append(&mut extra_args);
        extra.extend([
            ("op".to_owned(), text(op)),
            ("args".to_owned(), list(values)),
            ("vars".to_owned(), names(&vars)),
            ("fresh".to_owned(), Value::Bool(fresh)),
        ]);
        Ok((Value::Record(extra.into_iter().collect()), vars))
    }
}

/// A constant string as an expression.
fn plain(value: &str) -> R<Value> {
    let literal = Literal::new_simple_literal(value);
    Ok(record([
        ("op", text("Constant")),
        ("key", text(&data::key(&literal.into())?)),
        ("args", list(vec![])),
        ("vars", list(vec![])),
        ("fresh", Value::Bool(false)),
    ]))
}

/// Whether GRAPH around this pattern can be answered for all graphs at once.
/// The rest is answered one graph at a time. `used` is how the debug form of
/// the pattern writes the graph variable.
fn at_once(p: &GraphPattern, used: &str) -> bool {
    use GraphPattern as G;
    let absent = |x: &dyn std::fmt::Debug| !format!("{x:?}").contains(used);
    match p {
        G::Bgp { .. } | G::Path { .. } | G::Values { .. } => true,
        G::Join { left, right } | G::Union { left, right } => {
            at_once(left, used) && at_once(right, used)
        }
        G::LeftJoin { left, right, .. } => absent(p) && at_once(left, used) && at_once(right, used),
        G::Filter { expr, inner } => absent(expr) && at_once(inner, used),
        G::Extend {
            inner, expression, ..
        } => absent(expression) && at_once(inner, used),
        G::Graph { inner, .. }
        | G::Distinct { inner }
        | G::Reduced { inner }
        | G::OrderBy { inner, .. }
        | G::Project { inner, .. } => at_once(inner, used),
        G::Group {
            inner, variables, ..
        } => !variables.is_empty() && at_once(inner, used),
        _ => false,
    }
}

/// The triple term that a pattern without variables names.
fn fixed(t: &crate::sparql::term::TriplePattern) -> Option<Term> {
    let part = |t: &TermPattern| -> Option<Term> {
        match t {
            TermPattern::NamedNode(n) => Some(n.clone().into()),
            TermPattern::Literal(l) => Some(l.clone().into()),
            TermPattern::Triple(t) => fixed(t),
            _ => None,
        }
    };
    let subject: NamedOrBlankNode = match part(&t.subject)? {
        Term::NamedNode(n) => n.into(),
        _ => return None,
    };
    let NamedNodePattern::NamedNode(predicate) = &t.predicate else {
        return None;
    };
    Some(Triple::new(subject, predicate.clone(), part(&t.object)?).into())
}

/// Whether every solution needs a triple of the active graph.
fn needs_triple(p: &GraphPattern) -> bool {
    use GraphPattern as G;
    match p {
        G::Bgp { patterns } => !patterns.is_empty(),
        G::Join { left, right } => needs_triple(left) || needs_triple(right),
        G::Union { left, right } => needs_triple(left) && needs_triple(right),
        G::LeftJoin { left, .. } | G::Minus { left, .. } => needs_triple(left),
        G::Filter { inner, .. }
        | G::Extend { inner, .. }
        | G::Distinct { inner }
        | G::Reduced { inner }
        | G::Project { inner, .. }
        | G::OrderBy { inner, .. }
        | G::Slice { inner, .. } => needs_triple(inner),
        _ => false,
    }
}

/// The names that `call` of terms.ebo knows.
fn function(f: &Function) -> R<String> {
    use Function as F;
    Ok(match f {
        F::IsBlank => "isBlank".into(),
        F::IsLiteral => "isLiteral".into(),
        F::IsNumeric => "isNumeric".into(),
        // One that is not a cast is an error for each solution.
        F::Custom(n) => n.as_str().into(),
        F::Str
        | F::Lang
        | F::LangMatches
        | F::Datatype
        | F::Iri
        | F::Abs
        | F::Ceil
        | F::Floor
        | F::Round
        | F::Concat
        | F::SubStr
        | F::StrLen
        | F::Replace
        | F::UCase
        | F::LCase
        | F::EncodeForUri
        | F::Contains
        | F::StrStarts
        | F::StrEnds
        | F::StrBefore
        | F::StrAfter
        | F::Year
        | F::Month
        | F::Day
        | F::Hours
        | F::Minutes
        | F::Seconds
        | F::Timezone
        | F::Tz
        | F::Md5
        | F::Sha1
        | F::Sha256
        | F::Sha384
        | F::Sha512
        | F::Rand
        | F::Uuid
        | F::StrUuid
        | F::BNode
        | F::LangDir
        | F::HasLang
        | F::HasLangDir
        | F::StrLangDir
        | F::StrLang
        | F::StrDt
        | F::IsIri
        | F::Triple
        | F::Subject
        | F::Predicate
        | F::Object
        | F::IsTriple
        | F::Regex => f.to_string(),
        _ => return Err(format!("the function {f} is not supported").into()),
    })
}

/// The time in UTC, as xsd:dateTime writes it.
fn now() -> String {
    let since = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let seconds = since.as_secs() as i64;
    let (days, time) = (seconds.div_euclid(86400), seconds.rem_euclid(86400));
    format!(
        "{}T{:02}:{:02}:{:02}.{:03}Z",
        ebo_runtime::program::date(days),
        time / 3600,
        time / 60 % 60,
        time % 60,
        since.subsec_millis()
    )
}
