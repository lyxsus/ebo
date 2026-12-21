//! An inert reader for the two example RDF vocabularies. A host specifies
//! the graph order explicitly. Dataset graph enumeration has no time order.
use super::{Json, Result, explain};
use oxrdf::{
    GraphName, NamedNode, NamedOrBlankNode, Term,
    vocab::{rdf, xsd},
};
use rdfx_data::{Dataset, Graph};
use rdfx_runtime::interactive::{Item, Render, Screen};
use serde_json::json;
use std::collections::HashSet;
const NS: &str = "https://example.org/review/";
const CARD: &str = "https://example.org/ui/Card";
const GUESS: &str = "https://example.org/neural/Hypothesis";
fn field<'a>(g: &'a Graph, s: &NamedOrBlankNode, p: &str) -> Result<&'a Term> {
    let mut matches = g
        .triples()
        .filter(|t| t.subject == *s && t.predicate.as_str() == p);
    let v = matches
        .next()
        .ok_or_else(|| format!("missing {p} on {s}"))?;
    if matches.next().is_some() {
        return Err(format!("ambiguous {p} on {s}"));
    }
    Ok(&v.object)
}
fn iri(value: &Term) -> Result<String> {
    match value {
        Term::NamedNode(n) => Ok(n.as_str().into()),
        _ => Err("expected an IRI".into()),
    }
}
fn number(value: &Term) -> Result<f64> {
    if let Term::Literal(l) = value
        && [xsd::INTEGER, xsd::DECIMAL, xsd::DOUBLE].contains(&l.datatype())
        && let Ok(x) = l.value().parse::<f64>()
        && x.is_finite()
    {
        return Ok(x);
    }
    Err("expected a finite numeric literal".into())
}
fn list(g: &Graph, head: &Term) -> Result<Vec<String>> {
    let mut values = vec![];
    let mut cursor = head;
    let mut seen = HashSet::new();
    while cursor != &rdf::NIL.into() {
        if !seen.insert(cursor) || seen.len() > 4096 {
            return Err("cyclic or oversized list".into());
        }
        let cell = NamedOrBlankNode::try_from(cursor.clone()).map_err(explain)?;
        values.push(iri(field(g, &cell, rdf::FIRST.as_str())?)?);
        cursor = field(g, &cell, rdf::REST.as_str())?;
    }
    Ok(values)
}
fn cards(g: &Graph) -> Result<(Render, Vec<Json>)> {
    let mut items = vec![];
    let mut actions = vec![];
    let mut base = None;
    for t in g.triples().filter(|t| {
        t.predicate == rdf::TYPE && matches!(&t.object,Term::NamedNode(n) if n.as_str()==CARD)
    }) {
        let NamedOrBlankNode::NamedNode(id) = &t.subject else {
            return Err("card occurrence must be named".into());
        };
        let value = |p: &str| field(g, &t.subject, &format!("{NS}{p}"));
        let key = list(g, value("key")?)?;
        let evidence = list(g, value("evidence")?)?;
        let version = iri(value("base")?)?;
        if base
            .replace(version.clone())
            .is_some_and(|prior| prior != version)
        {
            return Err("mixed card revisions".into());
        }
        let action = NamedOrBlankNode::try_from(value("action")?.clone()).map_err(explain)?;
        let prop = |p: &str| field(g, &action, &format!("{NS}{p}"));
        if list(g, prop("key")?)? != key
            || iri(prop("base")?)? != version
            || iri(prop("intent")?)? != format!("{NS}select")
        {
            return Err("card and action disagree".into());
        }
        let Term::Literal(rank) = value("rank")? else {
            return Err("expected a rank".into());
        };
        if rank.datatype() != xsd::INTEGER {
            return Err("expected an integer rank".into());
        }
        actions.push(json!({"intent":"select","key":key,"base":version,"evidence":evidence,"occurrence":id.as_str()}));
        items.push(Item {
            key,
            occurrence: id.as_str().into(),
            proof_revision: rdfx_modules::content_id(
                &serde_json::to_vec(&evidence).map_err(explain)?,
            ),
            witnesses: evidence.len(),
            rank: rank.value().parse().map_err(explain)?,
            score: Some(number(value("score")?)?),
        });
    }
    items.sort_by(|a, b| a.rank.cmp(&b.rank).then_with(|| a.key.cmp(&b.key)));
    Ok((
        Render {
            base: base.ok_or("expected a card graph")?,
            ranking: "declared".into(),
            items,
        },
        actions,
    ))
}
pub(super) fn read(path: &str, order: &[&str]) -> Result<Json> {
    let d = Dataset::parse(&crate::neural::read(path, 4 << 20)?).map_err(|d| d.message)?;
    let mut frames = vec![];
    let mut screen = Screen::default();
    for graph in order {
        let graph = GraphName::NamedNode(NamedNode::new(*graph).map_err(explain)?);
        let (frame, actions) = cards(d.graph(&graph).ok_or("missing named graph")?)?;
        let first = frame.items[0].key.clone();
        let delta = screen.update(frame).map_err(explain)?;
        if frames.is_empty() {
            screen.select(first.clone()).map_err(explain)?;
            screen.focus(first).map_err(explain)?;
        }
        frames.push(json!({"display":screen.describe(),"actions":actions,"changes":delta}));
    }
    let mut suggestions = vec![];
    for (name, g) in d.graphs() {
        for t in g.triples().filter(|t| {
            t.predicate == rdf::TYPE && matches!(&t.object,Term::NamedNode(n) if n.as_str()==GUESS)
        }) {
            let Term::Triple(edge) = field(
                g,
                &t.subject,
                "http://www.w3.org/1999/02/22-rdf-syntax-ns#reifies",
            )?
            else {
                return Err("expected quoted statement".into());
            };
            let by = |p: &str| field(g, &t.subject, &format!("{NS}{p}"));
            let asserted: Vec<_> = d
                .graphs()
                .filter(|(_, g)| g.contains(edge))
                .map(|(n, _)| n.to_string())
                .collect();
            suggestions.push(json!({"graph":name.to_string(),"subject":t.subject.to_string(),"statement":edge.to_string(),
                "model":iri(by("model")?)?,"confidence":number(by("confidence")?)?,"base":iri(by("base")?)?,"assertedIn":asserted}));
        }
    }
    if frames.is_empty() && suggestions.is_empty() {
        return Err("supply ordered graph IRIs for card revisions".into());
    }
    Ok(json!({"frames":frames,"hypotheses":suggestions,"assertionsAdded":0}))
}
