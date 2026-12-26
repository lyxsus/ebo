//! Finite native dependency replay. A source program declares the DAG and
//! supplies its pure evaluator; only changed values enter subsequent receipts.
use super::{Engine, Env, Fields, Items, Value, calls::Args, names::same};
use crate::{
    exact::Atom,
    incremental::dependency::{Dependencies, Node as Dependency, Snapshot},
};
use ebo_syntax::Node;
use std::{cell::RefCell, collections::BTreeMap};

type Result<T> = std::result::Result<T, String>;
const NODES: usize = 4096;
const BATCHES: usize = 256;
const FUEL: usize = 100_000;

struct Budget {
    items: usize,
    bytes: usize,
}
impl Budget {
    fn new() -> Self {
        Self {
            items: 65_536,
            bytes: 4 * 1024 * 1024,
        }
    }
    fn spend(left: &mut usize, count: usize) -> Result<()> {
        *left = left
            .checked_sub(count)
            .ok_or("dependency replay data budget exceeded")?;
        Ok(())
    }
    fn check(&mut self, value: &Value, depth: usize) -> Result<()> {
        if depth > 32 {
            return Err("dependency replay data nesting exceeded".into());
        }
        Self::spend(&mut self.items, 1)?;
        match value {
            Value::Null | Value::Integer(_) | Value::Bool(_) => (),
            Value::String(s) => Self::spend(&mut self.bytes, s.len())?,
            Value::Iri(i) => Self::spend(&mut self.bytes, i.as_str().len())?,
            Value::Term(t) => Self::spend(&mut self.bytes, t.text().len())?,
            Value::Exact(a) => {
                let size = match a.as_ref() {
                    Atom::Num(n) | Atom::Decimal(n, ..) => n.to_string().len(),
                    Atom::Term(t) => t.text().len(),
                    Atom::Bool(_) => 0,
                    _ => return Err("dependency replay requires concrete values".into()),
                };
                Self::spend(&mut self.bytes, size)?;
            }
            Value::List(items) | Value::Tuple(items) => {
                for item in items.iter() {
                    self.check(item, depth + 1)?;
                }
            }
            Value::Record(fields) => {
                for (name, item) in fields.iter() {
                    Self::spend(&mut self.bytes, name.len())?;
                    self.check(item, depth + 1)?;
                }
            }
            _ => return Err(format!("dependency replay cannot compare {}", value.kind())),
        }
        Ok(())
    }
}

struct Observable(Value);
impl PartialEq for Observable {
    fn eq(&self, other: &Self) -> bool {
        fn identical(a: &Value, b: &Value) -> bool {
            match (a, b) {
                (Value::List(a), Value::List(b)) | (Value::Tuple(a), Value::Tuple(b)) => {
                    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| identical(a, b))
                }
                (Value::Record(a), Value::Record(b)) => {
                    a.len() == b.len()
                        && a.iter()
                            .all(|(k, v)| b.get(k).is_some_and(|w| identical(v, w)))
                }
                (Value::Null, Value::Null)
                | (Value::Integer(_), Value::Integer(_))
                | (Value::Bool(_), Value::Bool(_))
                | (Value::String(_), Value::String(_))
                | (Value::Iri(_), Value::Iri(_))
                | (Value::Term(_), Value::Term(_))
                | (Value::Exact(_), Value::Exact(_)) => same(a, b),
                _ => false,
            }
        }
        identical(&self.0, &other.0)
    }
}
impl Eq for Observable {}

fn field<'a>(value: &'a Value, key: &str) -> Result<&'a Value> {
    let Value::Record(fields) = value else {
        return Err("expected dependency record".into());
    };
    fields
        .get(key)
        .ok_or_else(|| format!("missing dependency field {key}"))
}
fn string(value: &Value) -> Result<String> {
    match value {
        Value::String(s) => Ok(s.to_string()),
        _ => Err("expected dependency string".into()),
    }
}
fn boolean(value: &Value) -> Result<bool> {
    match value {
        Value::Bool(b) => Ok(*b),
        _ => Err("expected dependency boolean".into()),
    }
}
fn position(value: &Value) -> Result<usize> {
    match value {
        Value::Integer(n) => {
            usize::try_from(*n).map_err(|_| "expected nonnegative dependency position".into())
        }
        _ => Err("expected dependency integer position".into()),
    }
}
fn list(value: &Value) -> Result<&Items> {
    match value {
        Value::List(items) => Ok(items),
        _ => Err("expected dependency list".into()),
    }
}
fn record<const N: usize>(fields: [(&str, Value); N]) -> Value {
    Value::Record(Fields::few(fields))
}
fn indices(values: &[usize]) -> Value {
    Value::List(values.iter().map(|&i| Value::Integer(i as i64)).collect())
}
fn receipt(state: &Snapshot<'_, Observable, String>) -> Value {
    let changes = state.changes();
    record([
        ("revision", Value::Integer(state.revision().number() as i64)),
        ("evaluated", indices(&changes.evaluated)),
        ("edgesVisited", Value::Integer(changes.edges_visited as i64)),
        (
            "changes",
            Value::List(
                changes
                    .changed
                    .iter()
                    .map(|&i| {
                        record([
                            ("index", Value::Integer(i as i64)),
                            ("id", Value::String(state.nodes()[i].id().into())),
                            ("value", state.value(i).unwrap().0.clone()),
                        ])
                    })
                    .collect(),
            ),
        ),
    ])
}

fn replay(
    engine: &mut Engine<'_>,
    env: &Env,
    site: &Node,
    nodes: &Value,
    version: &Value,
    batches: &Value,
    evaluator: Value,
) -> Result<Value> {
    let mut budget = Budget::new();
    for value in [nodes, version, batches] {
        budget.check(value, 0)?;
    }
    let nodes = list(nodes)?;
    let batches = list(batches)?;
    if nodes.len() > NODES || batches.len() > BATCHES {
        return Err("dependency replay exceeds node or batch limit".into());
    }
    let version = string(version)?;
    if !matches!(evaluator, Value::Function(..)) {
        return Err("dependency replay expects a source-defined pure function".into());
    }
    let mut definitions = Vec::new();
    let mut metadata = BTreeMap::new();
    let mut initial = Vec::new();
    for (i, node) in nodes.iter().enumerate() {
        let id = string(field(node, "id")?)?;
        let input = boolean(field(node, "input")?)?;
        let pure = boolean(field(node, "pure")?)?;
        let dependencies = list(field(node, "deps")?)?
            .iter()
            .map(position)
            .collect::<Result<Vec<_>>>()?;
        metadata.insert(id.clone(), node);
        if input {
            if !pure || !dependencies.is_empty() {
                return Err("dependency inputs must be pure and have no dependencies".into());
            }
            initial.push((i, Observable(field(node, "value")?.clone())));
            definitions.push(Dependency::input(id));
        } else {
            definitions.push(Dependency::Derived {
                id,
                dependencies,
                pure,
            });
        }
    }
    // Parse every batch's structure before invoking any callback. The scheduler
    // itself validates edits against the immutable definition and exact base.
    let batches = batches
        .iter()
        .map(|batch| {
            list(batch)?
                .iter()
                .map(|edit| {
                    Ok((
                        position(field(edit, "index")?)?,
                        Observable(field(edit, "value")?.clone()),
                    ))
                })
                .collect::<Result<Vec<_>>>()
        })
        .collect::<Result<Vec<_>>>()?;
    let context = RefCell::new((engine, budget));
    let graph = Dependencies::new(
        version.clone(),
        definitions,
        |node, values: &[&Observable]| {
            let mut context = context.borrow_mut();
            let arguments = vec![
                metadata[node.id()].clone(),
                Value::List(values.iter().map(|v| v.0.clone()).collect()),
            ];
            let args = Args {
                positional: vec![site.clone(); 2],
                named: BTreeMap::new(),
            };
            let result = context
                .0
                .invoke(env, site, evaluator.clone(), &args, Some(arguments))
                .map_err(|e| e.to_string())?;
            context.1.check(&result, 0)?;
            Ok::<_, String>(Observable(result))
        },
    )
    .map_err(|e| e.to_string())?;
    let mut state = graph.rebuild(initial).map_err(|e| e.to_string())?;
    let mut receipts = vec![receipt(&state)];
    for edits in batches {
        state = state
            .advance(state.revision(), edits)
            .map_err(|e| e.to_string())?;
        let next = receipt(&state);
        // Include the output envelope in the cumulative transfer budget.
        context.borrow_mut().1.check(&next, 0)?;
        receipts.push(next);
    }
    context.borrow_mut().1.check(&receipts[0], 0)?;
    Ok(record([
        ("version", Value::String(version.into())),
        ("receipts", Value::List(receipts.into())),
    ]))
}

impl Engine<'_> {
    pub(super) fn dependency_builtin(
        &mut self,
        env: &Env,
        site: &Node,
        args: &Args,
    ) -> ebo_modules::Result<Value> {
        self.signature(env, site, args, 4, &[])?;
        let values = args
            .positional
            .iter()
            .map(|arg| self.eval(env, arg))
            .collect::<ebo_modules::Result<Vec<_>>>()?;
        let [nodes, version, batches, evaluator] = values.as_slice() else {
            unreachable!()
        };
        // Reuse the dynamically enforced graph-program capability allowlist and
        // metered evaluator. Deliberately not a proof of host closure purity;
        // callers still declare immutable, deterministic dependency functions.
        let previous = self.graph_fuel.replace(FUEL);
        let result = replay(self, env, site, nodes, version, batches, evaluator.clone());
        self.graph_fuel = previous;
        result.map_err(|e| self.error(env, site, "J002", e))
    }
}
