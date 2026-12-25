//! ebo-order/1. Ground's derived order puts IRIs before other RDF terms.
//! Rows are already indexed by their complete public key. Enumerating
//! occurrences and requesting a proven minimum are different observations.
use super::{Engine, Env, Value, binary::integer, calls::Args, neural::LIMIT};
use crate::{
    Ground,
    algebra::{Key, Operation},
    exact::Atom,
    reason::Regime,
    view::Data,
};
use ebo_syntax::Node;
use oxrdf::{GraphName, Term};
use std::{
    collections::{BTreeSet, BinaryHeap},
    sync::Arc,
};

type Result<T> = std::result::Result<T, String>;

pub(super) fn signature(name: &str, n: usize) -> Option<(usize, &'static [&'static str])> {
    Some(match name {
        "ordered" | "first" | "orderCapabilities" => (1, &[]),
        "minimum" if n == 3 => (3, &[]),
        "minimum" | "take" | "position" => (2, &[]),
        _ => return None,
    })
}

pub(super) fn stable(k: &Ground) -> Result<()> {
    if let Ground::Other(s) = k
        && (s.starts_with("_:") || s.starts_with("<<") && s.contains("_:"))
    {
        return Err("stable ordering requires explicit keys for blank nodes".into());
    }
    Ok(())
}

fn item(key: &[Ground]) -> Value {
    let term = |k: &Ground| Value::from_atom(Atom::Term(k.clone()));
    match key {
        [one] => term(one),
        many => Value::List(many.iter().map(term).collect()),
    }
}
fn key(v: &Value) -> Result<Key> {
    let term = |v: &Value| {
        v.as_ground()
            .ok_or_else(|| "expected an RDF key".to_string())
    };
    match v {
        Value::List(xs) => xs.iter().map(term).collect(),
        v => Ok(vec![term(v)?]),
    }
}

pub(super) fn graph_eq(a: &Data, b: &Data) -> bool {
    a.dataset.graphs().len() == b.dataset.graphs().len()
        && a.dataset.graphs().all(|(name, g)| {
            b.dataset.graph(name).is_some_and(|other| {
                g.triples().len() == other.triples().len() && g.triples().all(|t| other.contains(t))
            })
        })
}

fn graph_keys(data: &Data) -> impl Iterator<Item = Key> + '_ {
    data.dataset.graphs().flat_map(|(name, g)| {
        g.triples().map(move |t| {
            let mut row = Vec::with_capacity(4);
            match name {
                GraphName::DefaultGraph => (),
                GraphName::NamedNode(i) => row.push(Ground::Iri(Arc::new(i.clone()))),
                GraphName::BlankNode(b) => row.push(Ground::from(Term::BlankNode(b.clone()))),
            }
            row.push(Term::from(t.subject).into());
            row.push(Ground::Iri(Arc::new(t.predicate.into_owned())));
            row.push(t.object.into_owned().into());
            row
        })
    })
}

pub(super) fn count(v: &Value) -> Result<usize> {
    Ok(match v {
        Value::List(xs) => xs.len(),
        Value::Axis(a) => a.keys().len(),
        Value::Rows(r) => r.keys.len(),
        Value::Graph(g) => g.dataset.triple_count(),
        Value::Fixed(f) => f.values.len(),
        Value::Exact(atom) if let Atom::Set(s) = &**atom => s.len(),
        _ => return Err("expected finite rows, a graph, set, axis or list".into()),
    })
}

fn ensure_keys(v: &Value) -> Result<()> {
    match v {
        Value::Rows(r) => r.keys.keys().flatten().try_for_each(stable),
        Value::Graph(g) if g.dataset.blank_count() > 0 => {
            Err("stable graph order requires explicit keys for blank nodes".into())
        }
        Value::Fixed(f) => f.values.iter().try_for_each(stable),
        Value::Exact(atom) if let Atom::Set(s) = &**atom => s.iter().try_for_each(stable),
        _ => Ok(()),
    }
}

// Graphs keep their source occurrence order in storage. The heap holds only
// the requested prefix. Existing tree indexes need no intermediate sort.
pub(super) fn window(v: &Value, start: usize, n: usize) -> Result<Vec<Value>> {
    let total = count(v)?;
    let n = n.min(total.saturating_sub(start));
    if n > LIMIT {
        return Err("order materialization budget exceeded".into());
    }
    ensure_keys(v)?;
    if n == 0 {
        return Ok(vec![]);
    }
    let term = |k: &Ground| Value::from_atom(Atom::Term(k.clone()));
    Ok(match v {
        Value::List(xs) => xs[start..start + n].to_vec(),
        Value::Rows(r) => r
            .keys
            .keys()
            .skip(start)
            .take(n)
            .map(|k| item(&k.to_vec()))
            .collect(),
        Value::Fixed(f) => f.values.iter().skip(start).take(n).map(term).collect(),
        Value::Exact(atom) if let Atom::Set(s) = &**atom => {
            s.iter().skip(start).take(n).map(term).collect()
        }
        Value::Axis(a) => a.keys()[start..start + n].iter().map(term).collect(),
        Value::Graph(g) => {
            if start + n > LIMIT {
                return Err("ordered graph prefix exceeds budget".into());
            }
            let mut heap = BinaryHeap::new();
            for row in graph_keys(g) {
                if heap.len() < start + n {
                    heap.push(row)
                } else if heap.peek().is_some_and(|prev| &row < prev) {
                    heap.pop();
                    heap.push(row)
                }
            }
            heap.into_sorted_vec()
                .iter()
                .skip(start)
                .map(|k| item(k))
                .collect()
        }
        _ => unreachable!(),
    })
}

pub(super) fn nth(v: &Value, i: usize) -> Result<Value> {
    window(v, i, 1)?
        .pop()
        .ok_or_else(|| format!("ordered index {i} out of bounds"))
}

fn contains(v: &Value, k: &Value) -> Result<bool> {
    Ok(match v {
        Value::Rows(r) => r.keys.contains_key(&key(k)?),
        Value::Graph(g) => {
            let k = key(k)?;
            graph_keys(g).any(|x| x == k)
        }
        Value::List(xs) => xs.iter().any(|x| super::names::same(x, k)),
        _ => {
            let k = k.as_ground().ok_or("expected a single RDF key")?;
            match v {
                Value::Fixed(f) => f.values.contains(&k),
                Value::Exact(atom) if let Atom::Set(s) = &**atom => s.contains(&k),
                Value::Axis(a) => a.keys().contains(&k),
                _ => return Err("unsupported membership test".into()),
            }
        }
    })
}

fn minimum(args: &[Value]) -> Result<Value> {
    let [Value::Snapshot(view), Value::Pattern(p), parts @ ..] = args else {
        return Err("minimum expects a snapshot and a pattern".into());
    };
    if !matches!(view.profile, Regime::None | Regime::Subclass)
        || !matches!(p.op.as_ref(),Operation::Leaf{contracts,..} if contracts.is_empty())
    {
        return Err(
            "minimum requires an unguarded basic pattern and simple or subclass inference".into(),
        );
    }
    let rows = view.evaluate(p).map_err(|e| e.message)?;
    if !view.paths_closed && !rows.predicates.is_subset(&view.complete) {
        return Err("incomplete predicates: first gives only the smallest known key".into());
    }
    if let [parts] = parts {
        let Value::List(shards) = parts else {
            return Err("expected a list of shard results".into());
        };
        // A checked partition of *answer keys*. No assumption that joining
        // locally on arbitrary source partitions is complete.
        let mut seen = BTreeSet::new();
        for shard in shards {
            let Value::Rows(r) = shard else {
                return Err("expected shard rows".into());
            };
            if r.columns != rows.columns
                || r.keys
                    .keys()
                    .map(|k| k.to_vec())
                    .any(|k| !rows.keys.contains_key(&k) || !seen.insert(k))
            {
                return Err("shard schema, keys or disjointness failed".into());
            }
        }
        if seen.len() != rows.keys.len() {
            return Err("shard coverage incomplete".into());
        }
    }
    nth(&Value::Rows(rows.into()), 0)
}

pub(super) fn apply(name: &str, xs: &[Value]) -> Result<Value> {
    match (name, xs) {
        ("minimum", _) => minimum(xs),
        ("orderCapabilities", [v]) => {
            let mut caps = Vec::new();
            if let Ok(n) = count(v) {
                caps.push("Finite");
                if n > 0 {
                    caps.push("NonEmpty")
                }
                if ensure_keys(v).is_ok() {
                    caps.extend(["Enumerable", "Ordered", "Indexed", "ebo-order/1"])
                }
            }
            Ok(Value::List(
                caps.into_iter().map(|s| Value::String(s.into())).collect(),
            ))
        }
        ("contains", [v, k]) => contains(v, k).map(Value::Bool),
        ("ordered" | "enumerate", [v]) => {
            window(v, 0, count(v)?).map(|items| Value::List(items.into()))
        }
        ("first", [v]) => nth(v, 0),
        ("take", [v, n]) => window(v, 0, integer(n)?).map(|items| Value::List(items.into())),
        ("position", [v, k]) => window(v, 0, count(v)?)?
            .iter()
            .position(|x| super::names::same(x, k))
            .map(|i| Value::Integer(i as i64))
            .ok_or_else(|| "missing ordered key".into()),
        _ => Err(format!("invalid arguments to {name}")),
    }
}

impl Engine<'_> {
    pub(super) fn ordered_builtin(
        &mut self,
        env: &Env,
        node: &Node,
        name: &str,
        args: &Args,
    ) -> ebo_modules::Result<Value> {
        let xs = args
            .positional
            .iter()
            .map(|n| self.eval(env, n))
            .collect::<ebo_modules::Result<Vec<_>>>()?;
        if self.graph_fuel.is_some()
            && name == "take"
            && let [v, n] = xs.as_slice()
        {
            let count = integer(n)
                .and_then(|n| Ok(n.min(count(v)?)))
                .map_err(|e| self.error(env, node, "O001", e))?;
            if count > super::graph_program::ITEMS {
                return Err(self.error(env, node, "M009", "graph program take budget exceeded"));
            }
            self.graph_reserve(env, node, count)?;
        }
        apply(name, &xs).map_err(|e| self.error(env, node, "O001", e))
    }
}
