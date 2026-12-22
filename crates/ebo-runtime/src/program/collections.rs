use super::{Value, ordered::stable};
use crate::{Ground, exact::Atom};
use std::{collections::BTreeMap, rc::Rc};
type Result<T> = std::result::Result<T, String>;
fn record<const N: usize>(fields: [(&str, Value); N]) -> Value {
    Value::Record(fields.into_iter().map(|(n, v)| (n.to_owned(), v)).collect())
}
fn key(v: &Value) -> Result<Ground> {
    let k = v.as_ground().ok_or("expected an RDF scalar key")?;
    stable(&k)?;
    Ok(k)
}
pub(super) fn run(op: &str, args: &[Value]) -> Result<Value> {
    use Value::{Graph, List, Record, String as Text};
    match (op, args) {
        ("rowRecords", [Value::Rows(rows)]) => {
            let mut out = vec![];
            for (xs, proofs) in &rows.keys {
                let mut fields = BTreeMap::new();
                for (n, k) in rows.columns.iter().zip(xs) {
                    stable(k)?;
                    fields.insert(
                        n.trim_start_matches('?').to_owned(),
                        Value::from_atom(Atom::Term(k.clone())),
                    );
                }
                out.push(record([
                    ("fields", Record(fields)),
                    ("witnesses", Value::Integer(proofs.len() as i64)),
                ]));
            }
            Ok(List(out))
        }
        ("uniqueKeys", [List(items)]) => {
            let mut set = BTreeMap::new();
            for v in items {
                set.entry(key(v)?).or_insert_with(|| v.clone());
            }
            Ok(List(set.into_values().collect()))
        }
        ("groupByKey" | "indexByKey", [List(items), Text(field)]) => {
            let mut groups = BTreeMap::new();
            for v in items {
                let Record(r) = v else {
                    return Err("expected record".into());
                };
                let k = r.get(field).ok_or_else(|| format!("missing key {field}"))?;
                let (_, bucket) = groups
                    .entry(key(k)?)
                    .or_insert_with(|| (k.clone(), Vec::new()));
                if op == "indexByKey" && !bucket.is_empty() {
                    return Err(format!("duplicate key in {field}"));
                }
                bucket.push(v.clone())
            }
            Ok(List(
                groups
                    .into_values()
                    .map(|(k, mut vs)| {
                        if op == "indexByKey" {
                            record([("key", k), ("value", vs.pop().unwrap())])
                        } else {
                            record([("key", k), ("items", List(vs))])
                        }
                    })
                    .collect(),
            ))
        }
        ("graphDelta", [Graph(a), Graph(b)]) => Ok(record([
            ("before", args[0].clone()),
            ("after", args[1].clone()),
            ("inserted", Graph(Rc::new(b.difference(a)?))),
            ("removed", Graph(Rc::new(a.difference(b)?))),
        ])),
        ("applyDelta", [Graph(g), Record(d)]) => {
            let (Some(Graph(a)), Some(Graph(b))) = (d.get("before"), d.get("after")) else {
                return Err("expected graph patch".into());
            };
            if g.difference(a)?.dataset.triple_count() != 0
                || a.difference(g)?.dataset.triple_count() != 0
            {
                return Err("stale graph base".into());
            }
            Ok(Graph(b.clone()))
        }
        ("reverseDelta", [Record(d)]) => {
            let (Some(a), Some(b)) = (d.get("before"), d.get("after")) else {
                return Err("expected graph patch".into());
            };
            run("graphDelta", &[b.clone(), a.clone()])
        }
        _ => Err(format!("invalid arguments to {op}")),
    }
}
