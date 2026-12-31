use super::{Value, keys::Key, ordered::stable};
use crate::{Ground, exact::Atom};
use std::{
    cell::RefCell,
    collections::{BTreeMap, HashMap},
    rc::Rc,
};
type Result<T> = std::result::Result<T, String>;
fn record<const N: usize>(fields: [(&str, Value); N]) -> Value {
    Value::Record(super::values::Fields::few(fields))
}

#[cfg(test)]
mod native_graph_tests {
    use super::*;
    use crate::Ground;
    fn fact(subject: Value, predicate: Value, object: Value) -> Value {
        record([
            ("subject", subject),
            ("predicate", predicate),
            ("object", object),
        ])
    }

    fn iri(value: &str) -> Value {
        Value::Iri(std::sync::Arc::new(oxrdf::NamedNode::new(value).unwrap()))
    }

    #[test]
    fn from_triples_round_trips_and_collapses_duplicates() {
        let fact = fact(
            iri("urn:s"),
            iri("urn:p"),
            Value::Term(Ground::Other("\"lexical value\"@en".into())),
        );
        let Value::Graph(graph) = run(
            "fromTriples",
            &[Value::List(vec![fact.clone(), fact].into())],
        )
        .unwrap() else {
            panic!("fromTriples did not return a graph")
        };
        assert_eq!(graph.dataset.triple_count(), 1);
        let rows = run("triples", &[Value::Graph(graph.clone())]).unwrap();
        let Value::Graph(copy) = run("fromTriples", &[rows]).unwrap() else {
            panic!("fromTriples did not return a graph")
        };
        assert!(graph.dataset.is_isomorphic_to(&copy.dataset));
    }

    #[test]
    fn from_triples_rejects_invalid_positions_and_accepts_empty_input() {
        assert!(matches!(
            run("fromTriples", &[Value::List(vec![fact(
                Value::Term(Ground::Other("\"literal\"".into())),
                iri("urn:p"),
                iri("urn:o"),
            )]
            .into())]),
            Err(message) if message.contains("subject must be an IRI or blank node")
        ));
        assert!(matches!(
            run("fromTriples", &[Value::List(vec![fact(
                iri("urn:s"),
                Value::String("urn:p".into()),
                iri("urn:o"),
            )]
            .into())]),
            Err(message) if message.contains("predicate must be an RDF term")
        ));
        let Value::Graph(empty) = run("fromTriples", &[Value::List(Default::default())]).unwrap()
        else {
            panic!("fromTriples did not return a graph")
        };
        assert_eq!(empty.dataset.triple_count(), 0);
    }
}
fn key(v: &Value) -> Result<Ground> {
    let k = v.as_ground().ok_or("expected an RDF scalar key")?;
    stable(&k)?;
    Ok(k)
}
pub(super) fn digest(data: &crate::view::Data) -> Result<String> {
    if data.dataset.named_graphs().len() != 0 {
        return Err("select a default graph".into());
    }
    let mut triples = data
        .dataset
        .default_graph()
        .triples()
        .map(|t| t.to_string())
        .collect::<Vec<_>>();
    triples.sort();
    Ok(ebo_modules::content_id(
        &serde_json::to_vec(&triples).map_err(|e| e.to_string())?,
    ))
}
fn triple([s, p, o]: [Ground; 3]) -> Value {
    let term = |t| Value::from_atom(Atom::Term(t));
    record([
        ("subject", term(s)),
        ("predicate", term(p)),
        ("object", term(o)),
    ])
}
/// Short terms whose parts are remembered.
const TERMS: usize = 4096;
thread_local! {
    static KNOWN: RefCell<HashMap<Ground, Value>> = RefCell::default();
}

/// A resident handler may see an unlimited stream of distinct term IDs.
/// Share repeated lookups inside this call and release them when it ends.
pub(super) fn local_terms<T>(work: impl FnOnce() -> T) -> T {
    struct Restore(HashMap<Ground, Value>);
    impl Drop for Restore {
        fn drop(&mut self) {
            KNOWN.replace(std::mem::take(&mut self.0));
        }
    }
    let _restore = Restore(KNOWN.take());
    work()
}

/// The parts of a term. Programs ask for the same terms again and again.
fn term_info(term: &Ground) -> Result<Value> {
    if term.text().len() > 256 {
        return term_parts(term);
    }
    if let Some(known) = KNOWN.with_borrow(|known| known.get(term).cloned()) {
        return Ok(known);
    }
    let info = term_parts(term)?;
    KNOWN.with_borrow_mut(|known| {
        if known.len() >= TERMS {
            known.clear();
        }
        known.insert(term.clone(), info.clone());
    });
    Ok(info)
}

#[test]
fn local_terms_release_event_keys_and_preserve_the_outer_cache() {
    use std::sync::Arc;
    let key = |id| Ground::Iri(Arc::new(oxrdf::NamedNode::new(id).unwrap()));
    let outer = key("urn:outer");
    term_info(&outer).unwrap();
    for fail in [false, true] {
        let Ground::Iri(id) = key("urn:transient") else {
            unreachable!()
        };
        let weak = Arc::downgrade(&id);
        let result = local_terms(move || {
            term_info(&Ground::Iri(id)).unwrap();
            if fail { Err(()) } else { Ok(()) }
        });
        assert_eq!(result.is_err(), fail);
        assert!(weak.upgrade().is_none());
        assert!(KNOWN.with_borrow(|cache| cache.contains_key(&outer)));
    }
}

fn term_parts(term: &Ground) -> Result<Value> {
    let text = |s: &str| Value::String(s.into());
    let literal = crate::datatype::literal(term);
    let kind = match term {
        Ground::Iri(_) => "iri",
        Ground::Other(_) if literal.is_some() => "literal",
        Ground::Other(s) if s.starts_with("_:") => "blank",
        Ground::Other(_) => "triple",
    };
    let (mut value, mut datatype, mut language, mut well_formed) =
        (term.text().to_owned(), Value::Null, String::new(), true);
    if let Some(l) = &literal {
        let d = l.datatype();
        value = l.value().to_owned();
        datatype = Value::Iri(ebo_core::Iri::new(d.into_owned()));
        language = l.language().unwrap_or_default().to_owned();
        well_formed =
            crate::datatype::supported(d.as_str()) && crate::datatype::accepts(term, d.as_str());
    }
    Ok(record([
        ("kind", text(kind)),
        ("text", text(term.text())),
        ("value", text(&value)),
        ("datatype", datatype),
        ("language", text(&language)),
        ("wellFormed", Value::Bool(well_formed)),
    ]))
}
pub(super) fn run(op: &str, args: &[Value]) -> Result<Value> {
    use Value::{Graph, List, Record, String as Text};
    match (op, args) {
        ("remember", [f]) if super::neural::callable(f) => Ok(Value::Remembered(Rc::new(
            super::remember::Remembered::new(f.clone()),
        ))),
        ("emptyMap", []) => Ok(Value::Map(Default::default())),
        ("put", [Value::Map(m), k, v]) => {
            let mut m = m.clone();
            m.insert(Key::new(k)?, v.clone());
            Ok(Value::Map(m))
        }
        ("drop", [Value::Map(m), k]) => {
            let mut m = m.clone();
            m.remove(&Key::new(k)?);
            Ok(Value::Map(m))
        }
        ("get", [Value::Map(m), k]) => Ok(match m.get(&Key::new(k)?) {
            Some(v) => record([("tag", Text("Some".into())), ("value", v.clone())]),
            None => record([("tag", Text("None".into()))]),
        }),
        ("fromEntries", [List(rows)]) => super::records::from_entries(rows).map(Record),
        ("revise", [Record(current), Record(updates)]) => super::records::revise(
            current,
            updates.iter().map(|(k, v)| (k.to_string(), v.clone())),
        )
        .map(Record),
        ("entries", [Value::Map(m)]) => Ok(List(
            m.entries()
                .map(|(k, v)| record([("key", k), ("value", v.clone())]))
                .collect(),
        )),
        ("get", [Record(fields), Text(name)]) => Ok(match fields.get(name) {
            Some(v) => record([("tag", Text("Some".into())), ("value", v.clone())]),
            None => record([("tag", Text("None".into()))]),
        }),
        ("entries", [Record(fields)]) => Ok(List(
            fields
                .iter()
                .map(|(k, v)| record([("key", Text(k.clone().into())), ("value", v.clone())]))
                .collect(),
        )),
        ("rowTensors", [Value::Rows(rows)]) => super::relations::tensors(rows),
        (
            "tensorGraph",
            [
                List(terms),
                Value::Dense(subjects),
                predicate,
                Value::Dense(objects),
            ],
        ) => super::relations::graph(terms.as_slice(), subjects, &key(predicate)?, objects),
        ("materializeCounts", [Value::Watch(w), Value::Iri(predicate)]) => {
            if w.incomplete() || w.unproven() {
                return Err("unresolved watch obligations".into());
            }
            let mut facts = Vec::new();
            for (key, count) in w.counts() {
                let [Ground::Iri(id)] = key.as_slice() else {
                    return Err("group by one IRI column".into());
                };
                facts.push(oxrdf::Triple::new(
                    id.as_ref().clone(),
                    predicate.as_ref().clone(),
                    oxrdf::Literal::from(*count as i64),
                ));
            }
            Ok(Graph(Rc::new(crate::view::Data::new(
                format!("counts@{}", w.view().identity()),
                ebo_data::Dataset::from_triples(facts),
            ))))
        }
        ("watchChanges", [Value::Watch(w)]) => {
            let changes = w.changes();
            let keys = |xs: &std::collections::BTreeSet<crate::algebra::Key>| -> Result<Value> {
                let mut items = vec![];
                for key in xs {
                    let mut row = vec![];
                    for k in key {
                        stable(k)?;
                        row.push(Value::from_atom(Atom::Term(k.clone())))
                    }
                    items.push(List(row.into()))
                }
                Ok(List(items.into()))
            };
            Ok(record([
                ("revision", Text(w.view().identity().into())),
                ("added", keys(&changes.added)?),
                ("removed", keys(&changes.removed)?),
                ("evidence", keys(&changes.evidence)?),
                ("reasons", keys(&changes.reason_changed)?),
                (
                    "insertedWitnesses",
                    Value::Integer(changes.inserted_witnesses as i64),
                ),
                (
                    "deletedWitnesses",
                    Value::Integer(changes.deleted_witnesses as i64),
                ),
                ("strategy", Text(w.strategy().into())),
                ("incomplete", Value::Bool(w.incomplete() || w.unproven())),
            ]))
        }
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
                    ("fields", Record(fields.into())),
                    ("witnesses", Value::Integer(proofs.len() as i64)),
                ]));
            }
            Ok(List(out.into()))
        }
        ("triples", [Graph(data)]) => {
            if data.dataset.named_graphs().len() != 0 {
                return Err("select a default graph".into());
            }
            let rows = data.dataset.default_graph().triples().map(|t| {
                let s = oxrdf::Term::from(t.subject.into_owned());
                let p = oxrdf::Term::from(t.predicate.into_owned());
                triple([s.into(), p.into(), t.object.into_owned().into()])
            });
            Ok(List(rows.collect()))
        }
        ("fromTriples", [List(facts)]) => {
            if facts.len() > super::graph_program::ITEMS {
                return Err("fromTriples fact budget exceeded".into());
            }
            let mut remaining = super::graph_program::TRANSFER_BYTES;
            let mut term = |value: &Value, position: &str| -> Result<oxrdf::Term> {
                let bytes = match value {
                    Value::Iri(iri) => iri.as_str().len(),
                    Value::Term(t) => t.text().len(),
                    _ => return Err(format!("fromTriples {position} must be an RDF term")),
                };
                remaining = remaining
                    .checked_sub(bytes)
                    .ok_or("fromTriples byte budget exceeded")?;
                match value {
                    Value::Iri(iri) | Value::Term(Ground::Iri(iri)) => {
                        Ok(iri.as_ref().clone().into())
                    }
                    Value::Term(Ground::Other(text)) => text
                        .parse()
                        .map_err(|e| format!("fromTriples {position} is not an RDF term: {e}")),
                    _ => unreachable!(),
                }
            };
            let mut rows = Vec::with_capacity(facts.len());
            for (index, fact) in facts.iter().enumerate() {
                let Value::Record(fields) = fact else {
                    return Err(format!("fromTriples fact {index} must be a record"));
                };
                if let Some(extra) = fields
                    .keys()
                    .find(|key| !matches!(key.as_str(), "subject" | "predicate" | "object"))
                {
                    return Err(format!(
                        "fromTriples fact {index} has unexpected field {extra}. Only subject, predicate and object belong in a default graph fact"
                    ));
                }
                let field = |name: &str| {
                    fields
                        .get(name)
                        .ok_or_else(|| format!("fromTriples fact {index} is missing {name}"))
                };
                let subject = match term(field("subject")?, "subject")? {
                    oxrdf::Term::NamedNode(iri) => oxrdf::NamedOrBlankNode::NamedNode(iri),
                    oxrdf::Term::BlankNode(blank) => oxrdf::NamedOrBlankNode::BlankNode(blank),
                    _ => {
                        return Err(format!(
                            "fromTriples fact {index} subject must be an IRI or blank node"
                        ));
                    }
                };
                let predicate = match term(field("predicate")?, "predicate")? {
                    oxrdf::Term::NamedNode(iri) => iri,
                    _ => return Err(format!("fromTriples fact {index} predicate must be an IRI")),
                };
                let object = term(field("object")?, "object")?;
                rows.push(crate::rdf::Fact::new(subject, predicate, object));
            }
            Ok(Graph(Rc::new(crate::rdf::from_triples(rows))))
        }
        ("triples", [Value::Snapshot(view)]) => Ok(List(
            view.facts()
                .map(|f| triple(f.triple.map(Ground::clone)))
                .collect(),
        )),
        ("termInfo", [value]) => term_info(&value.as_ground().ok_or("expected an RDF term")?),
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
                            record([("key", k), ("items", List(vs.into()))])
                        }
                    })
                    .collect(),
            ))
        }
        ("compactDelta", [Graph(a), Graph(b)]) => {
            let changes = |left: &crate::view::Data, right: &crate::view::Data| {
                let keep = left
                    .dataset
                    .default_graph()
                    .triples()
                    .filter(|t| !right.dataset.default_graph().contains(*t))
                    .map(oxrdf::TripleRef::into_owned);
                Graph(Rc::new(crate::view::Data::new(
                    left.source.clone(),
                    ebo_data::Dataset::from_triples(keep),
                )))
            };
            Ok(record([
                ("base", Text(digest(a)?.into())),
                ("target", Text(digest(b)?.into())),
                ("inserted", changes(b, a)),
                ("removed", changes(a, b)),
            ]))
        }
        ("applyDelta", [Graph(g), Record(d)]) if d.contains_key("base") => {
            let (Some(Text(base)), Some(Text(target)), Some(Graph(add)), Some(Graph(remove))) = (
                d.get("base"),
                d.get("target"),
                d.get("inserted"),
                d.get("removed"),
            ) else {
                return Err("invalid compact patch".into());
            };
            if *digest(g)? != **base {
                return Err("stale graph base".into());
            }
            let next = g
                .difference(remove)?
                .add(&oxrdf::GraphName::DefaultGraph, add)?;
            if *digest(&next)? != **target {
                return Err("graph target mismatch".into());
            }
            Ok(Graph(Rc::new(next)))
        }
        ("reverseDelta", [Record(d)]) if d.contains_key("base") => {
            let mut reverse = BTreeMap::new();
            for (a, b) in [("base", "target"), ("inserted", "removed")] {
                reverse.insert(a.into(), d.get(b).ok_or("missing patch field")?.clone());
                reverse.insert(b.into(), d.get(a).ok_or("missing patch field")?.clone());
            }
            Ok(Record(reverse.into()))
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
