//! The decoder consumes a closed RDF shape. Every reachable slot has one
//! meaning. Unexpected properties, cycles and detached statements fail.
use super::*;
use crate::exact::Number;
use num_bigint::BigInt;
use oxrdf::{
    BlankNode, Literal, NamedNode, NamedOrBlankNode, Term, Triple,
    vocab::{rdf, xsd},
};
use std::collections::{HashMap, HashSet};

fn rx(local: &str) -> NamedNode {
    NamedNode::new_unchecked(format!("{VOCABULARY}{local}"))
}
fn iri(s: &str) -> Term {
    Term::NamedNode(NamedNode::new_unchecked(s))
}
fn literal(value: &Atom) -> Term {
    match value {
        Atom::Bool(b) => Literal::from(*b).into(),
        Atom::Num(n) if n.is_integer() => {
            Literal::new_typed_literal(n.to_string(), xsd::INTEGER).into()
        }
        Atom::Num(n) => Literal::new_typed_literal(n.to_string(), rx("Rational")).into(),
        _ => unreachable!("validated scalar"),
    }
}
#[derive(Default)]
struct Writer {
    triples: Vec<Triple>,
    slots: BTreeMap<String, Term>,
    memo: HashMap<usize, Term>,
}
impl Writer {
    fn put(&mut self, s: &BlankNode, p: &str, o: impl Into<Term>) {
        self.triples.push(Triple::new(s.clone(), rx(p), o.into()));
    }
    fn node(&mut self, class: &str) -> BlankNode {
        let s = BlankNode::default();
        self.triples
            .push(Triple::new(s.clone(), rdf::TYPE, rx(class)));
        s
    }
    fn list(&mut self, items: Vec<Term>) -> Term {
        let mut tail = Term::NamedNode(rdf::NIL.into_owned());
        for item in items.into_iter().rev() {
            let head = BlankNode::default();
            self.triples
                .push(Triple::new(head.clone(), rdf::FIRST, item));
            self.triples
                .push(Triple::new(head.clone(), rdf::REST, tail));
            tail = head.into();
        }
        tail
    }
    fn term(&mut self, e: &Expr) -> Term {
        if let Some(t) = self.memo.get(&e.id()) {
            return t.clone();
        }
        let term = match e.op() {
            Op::Var(name) => {
                if let Some(t) = self.slots.get(name) {
                    return t.clone();
                }
                let node = self.node("Free");
                self.put(&node, "label", Literal::new_simple_literal(&name[1..]));
                self.slots.insert(name.clone(), node.clone().into());
                Term::from(node)
            }
            Op::Value(v) => literal(v),
            op => {
                let node = self.node("Application");
                self.put(&node, "operator", rx(operator(op).unwrap().0));
                let args = e.args().iter().map(|arg| self.term(arg)).collect();
                let list = self.list(args);
                self.put(&node, "arguments", list);
                node.into()
            }
        };
        self.memo.insert(e.id(), term.clone());
        term
    }
}
pub(super) fn encode(d: &Description) -> Dataset {
    let mut w = Writer::default();
    let root = w.node(&format!("{:?}", d.form));
    w.put(&root, "version", Literal::new_simple_literal(VERSION));
    for request in &d.requires {
        w.put(&root, "requires", iri(request));
    }
    for (name, pin) in &d.versions {
        let dep = w.node("Dependency");
        w.put(&dep, "module", iri(name));
        w.put(&dep, "version", Literal::new_simple_literal(pin));
        w.put(&root, "dependency", dep);
    }
    let mut params = Vec::new();
    for (i, p) in d.params.iter().enumerate() {
        let id = w.node("Parameter");
        w.put(&id, "label", Literal::new_simple_literal(p.label.as_str()));
        w.put(
            &id,
            "domain",
            rx(&p.domain.map_or_else(|| "Scalar".into(), |d| d.to_string())),
        );
        w.slots.insert(format!("@{i}"), id.clone().into());
        params.push(id.into());
    }
    let list = w.list(params);
    w.put(&root, "parameters", list);
    for (name, v) in &d.captures {
        let id = w.node("Capture");
        w.put(&id, "label", Literal::new_simple_literal(name.as_str()));
        w.put(&id, "value", literal(v));
        w.slots.insert(format!("#{name}"), id.clone().into());
        w.put(&root, "capture", id);
    }
    let body = w.term(&d.body);
    w.put(&root, "body", body);
    Dataset::from_triples(w.triples)
}

fn value(t: &Term) -> Result<Atom> {
    let Term::Literal(lit) = t else {
        return Err("expected a scalar literal".into());
    };
    let s = lit.value();
    if s.len() > 10000 {
        return Err("scalar too large".into());
    }
    let parse = |s: &str| s.parse::<BigInt>().map_err(|_| "invalid integer");
    let n = match lit.datatype() {
        xsd::BOOLEAN => match s {
            "true" | "1" => Atom::Bool(true),
            "false" | "0" => Atom::Bool(false),
            _ => return Err("invalid boolean".into()),
        },
        xsd::INTEGER => Atom::Num(Number::from_integer(parse(s)?)),
        ty if ty == rx("Rational") => {
            let (p, q) = s.split_once('/').ok_or("expected a rational p/q")?;
            let q = parse(q)?;
            if q <= BigInt::from(0) {
                return Err("expected a positive denominator".into());
            }
            Atom::Num(Number::new(parse(p)?, q))
        }
        _ => return Err("unknown scalar datatype".into()),
    };
    scalar(&n)?;
    Ok(n)
}
fn named(t: Term) -> Result<String> {
    match t {
        Term::NamedNode(n) => Ok(n.into_string()),
        _ => Err("expected an IRI".into()),
    }
}
fn local(t: Term) -> Result<String> {
    named(t)?
        .strip_prefix(VOCABULARY)
        .map(str::to_owned)
        .ok_or("wrong expression vocabulary".into())
}
fn string(t: Term) -> Result<String> {
    match t {
        Term::Literal(l) if l.datatype() == xsd::STRING && l.value().len() <= 256 => {
            Ok(l.value().to_string())
        }
        _ => Err("expected a short string".into()),
    }
}

struct Reader {
    fields: HashMap<Term, HashMap<NamedNode, Vec<Term>>>,
    memo: HashMap<Term, Expr>,
    free: HashSet<String>,
    active: HashSet<Term>,
}
impl Reader {
    fn take(&mut self, s: &Term, k: NamedNode) -> Vec<Term> {
        self.fields
            .get_mut(s)
            .and_then(|f| f.remove(&k))
            .unwrap_or_default()
    }
    fn single(&mut self, s: &Term, p: NamedNode) -> Result<Term> {
        let mut vs = self.take(s, p.clone());
        if vs.len() != 1 {
            return Err(format!("expected one {p} on {s}"));
        }
        Ok(vs.pop().unwrap())
    }
    fn field(&mut self, s: &Term, p: &str) -> Result<Term> {
        self.single(s, rx(p))
    }
    fn class(&mut self, s: &Term) -> Result<String> {
        local(self.single(s, rdf::TYPE.into_owned())?)
    }
    fn expect(&mut self, s: &Term, c: &str) -> Result<()> {
        if self.class(s)? != c {
            return Err(format!("expected {c} on {s}"));
        }
        Ok(())
    }
    fn list(&mut self, mut s: Term, max: usize) -> Result<Vec<Term>> {
        let mut items = vec![];
        while s != rdf::NIL.into() {
            if items.len() >= max {
                return Err("oversized or cyclic RDF list".into());
            }
            items.push(self.single(&s, rdf::FIRST.into_owned())?);
            s = self.single(&s, rdf::REST.into_owned())?;
        }
        Ok(items)
    }
    fn term(&mut self, t: Term, depth: usize) -> Result<Expr> {
        if depth >= 80 {
            return Err("expression deeper than 80".into());
        }
        if let Some(e) = self.memo.get(&t) {
            return Ok(e.clone());
        }
        if matches!(t, Term::Literal(_)) {
            return value(&t).map(Expr::constant);
        }
        if !self.active.insert(t.clone()) {
            return Err("cyclic expression".into());
        }
        let expr = match self.class(&t)?.as_str() {
            "Application" => {
                let name = local(self.field(&t, "operator")?)?;
                let (op, _, arity) = OPS
                    .iter()
                    .find(|(_, n, _)| *n == name)
                    .ok_or_else(|| format!("unknown operator {name}"))?;
                let head = self.field(&t, "arguments")?;
                let args = self.list(head, *arity)?;
                if args.len() != *arity {
                    return Err(format!("wrong arity for {name}"));
                }
                let args = args
                    .into_iter()
                    .map(|x| self.term(x, depth + 1))
                    .collect::<Result<_>>()?;
                Expr::new(op.clone(), args, "<description>").map_err(|e| e.to_string())?
            }
            "Free" => {
                let name = string(self.field(&t, "label")?)?;
                if !self.free.insert(name.clone()) {
                    return Err("two distinct free slots have the same label".into());
                }
                Expr::variable(&format!("?{name}"), "<free>")
            }
            _ => return Err("dangling binder or unsupported expression node".into()),
        };
        self.active.remove(&t);
        self.memo.insert(t, expr.clone());
        Ok(expr)
    }
}

pub(super) fn decode(data: &Dataset) -> Result<Description> {
    if data.named_graphs().len() != 0 || data.triple_count() > 300_000 {
        return Err("expected one default expression graph within 300000 triples".into());
    }
    let mut r = Reader {
        fields: HashMap::new(),
        memo: HashMap::new(),
        free: HashSet::new(),
        active: HashSet::new(),
    };
    let mut root = None;
    for triple in data.default_graph().triples() {
        let s = match &triple.subject {
            NamedOrBlankNode::NamedNode(n) => Term::NamedNode(n.clone()),
            NamedOrBlankNode::BlankNode(n) => Term::BlankNode(n.clone()),
        };
        let o = &triple.object;
        if triple.predicate == rdf::TYPE
            && [Form::Expression, Form::Function, Form::Exists]
                .iter()
                .any(|f| *o == Term::NamedNode(rx(&format!("{f:?}"))))
            && root.replace(s.clone()).is_some()
        {
            return Err("multiple expression roots".into());
        }
        r.fields
            .entry(s)
            .or_default()
            .entry(triple.predicate.clone())
            .or_default()
            .push(o.clone());
    }
    for (subject, props) in &r.fields {
        if (props.contains_key(&rdf::FIRST.into_owned())
            || props.contains_key(&rdf::REST.into_owned()))
            && (props.len() != 2
                || props.contains_key(&rdf::TYPE.into_owned())
                || *subject == rdf::NIL.into())
        {
            return Err("RDF list cells must have a distinct identity".into());
        }
    }
    let root = root.ok_or("no expression root")?;
    let form = match r.class(&root)?.as_str() {
        "Expression" => Form::Expression,
        "Function" => Form::Function,
        "Exists" => Form::Exists,
        _ => return Err("unexpected expression class".into()),
    };
    if string(r.field(&root, "version")?)? != VERSION {
        return Err("unsupported expression version".into());
    }
    let requires = r
        .take(&root, rx("requires"))
        .into_iter()
        .map(named)
        .collect::<Result<_>>()?;
    let mut versions = BTreeMap::new();
    for dep in r.take(&root, rx("dependency")) {
        r.expect(&dep, "Dependency")?;
        let name = named(r.field(&dep, "module")?)?;
        let version = string(r.field(&dep, "version")?)?;
        if version.is_empty() || versions.insert(name, version).is_some() {
            return Err("missing pin or duplicate dependency".into());
        }
    }
    let mut params = vec![];
    let head = r.field(&root, "parameters")?;
    for id in r.list(head, 128)? {
        r.expect(&id, "Parameter")?;
        let label = string(r.field(&id, "label")?)?;
        let domain = match local(r.field(&id, "domain")?)?.as_str() {
            "Scalar" => None,
            d => Some(Domain::named(d).ok_or("unknown parameter domain")?),
        };
        r.memo.insert(
            id,
            Expr::variable(&format!("@{}", params.len()), "<binder>"),
        );
        params.push(Parameter { label, domain });
    }
    let mut captures = BTreeMap::new();
    for id in r.take(&root, rx("capture")) {
        r.expect(&id, "Capture")?;
        let name = string(r.field(&id, "label")?)?;
        let v = value(&r.field(&id, "value")?)?;
        r.memo
            .insert(id, Expr::variable(&format!("#{name}"), "<capture>"));
        if captures.insert(name, v).is_some() {
            return Err("duplicate capture".into());
        }
    }
    let body = r.field(&root, "body")?;
    let body = r.term(body, 0)?;
    if r.fields.values().any(|v| !v.is_empty()) {
        return Err("unexpected or unreachable RDF statements".into());
    }
    let d = Description {
        form,
        params,
        body,
        captures,
        requires,
        versions,
        source: Some(Rc::new(data.clone())),
    };
    d.validate()?;
    Ok(d)
}
