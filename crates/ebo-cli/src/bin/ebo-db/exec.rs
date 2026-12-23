//! SPARQL query forms and updates on top of the rows that Ebo returns.
use crate::{
    R,
    data::{self, Data, Loader},
    engine::{Engine, Rows, Session, Version},
};
use oxigraph::io::{RdfFormat, RdfSerializer};
use oxrdf::{BlankNode, GraphName, NamedOrBlankNode, Quad, Term, Triple, Variable};
use sparesults::{QueryResultsFormat, QueryResultsSerializer};
use spargebra::{
    GraphUpdateOperation, Query, SparqlParser,
    algebra::{GraphPattern, GraphTarget, QueryDataset},
    term::{
        GraphName as TemplateGraph, GraphNamePattern, GroundTerm, GroundTermPattern,
        NamedNodePattern, TermPattern, TriplePattern,
    },
};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

/// What a request asks to receive.
#[derive(Clone, Copy)]
pub struct Wanted {
    pub rows: QueryResultsFormat,
    pub graph: RdfFormat,
}
impl Default for Wanted {
    fn default() -> Self {
        Self {
            rows: QueryResultsFormat::Json,
            graph: RdfFormat::NTriples,
        }
    }
}

pub fn parse(text: &str) -> R<Query> {
    Ok(SparqlParser::new().parse_query(text)?)
}

/// Run a query and serialise its result. Returns the media type too.
pub fn query(
    session: &mut Session,
    version: &Version,
    query: &Query,
    dataset: Option<QueryDataset>,
    union: bool,
    wanted: Wanted,
) -> R<(&'static str, Vec<u8>)> {
    let mut out = vec![];
    let (Query::Select { base_iri, .. }
    | Query::Ask { base_iri, .. }
    | Query::Construct { base_iri, .. }
    | Query::Describe { base_iri, .. }) = query;
    let base = base_iri.as_ref().map(|i| i.as_str());
    match query {
        Query::Select {
            pattern,
            dataset: own,
            ..
        } => {
            let dataset = dataset.as_ref().or(own.as_ref());
            let rows = session.answer(version, pattern, dataset, union, base)?;
            let variables = projected(pattern).to_vec();
            let columns: Vec<_> = variables
                .iter()
                .map(|v| rows.columns.get(v.as_str()))
                .collect();
            let mut writer = QueryResultsSerializer::from_format(wanted.rows)
                .serialize_solutions_to_writer(&mut out, variables.clone())?;
            for i in 0..rows.size {
                let terms: Vec<Option<Term>> = columns
                    .iter()
                    .map(|c| c.and_then(|c| rows.reader.term(c[i])))
                    .collect();
                writer.serialize(
                    variables
                        .iter()
                        .zip(&terms)
                        .filter_map(|(v, t)| Some((v, t.as_ref()?))),
                )?;
            }
            writer.finish()?;
            Ok((wanted.rows.media_type(), out))
        }
        Query::Ask {
            pattern,
            dataset: own,
            ..
        } => {
            let dataset = dataset.as_ref().or(own.as_ref());
            let rows = session.answer(version, pattern, dataset, union, base)?;
            QueryResultsSerializer::from_format(wanted.rows)
                .serialize_boolean_to_writer(&mut out, rows.size > 0)?;
            Ok((wanted.rows.media_type(), out))
        }
        Query::Construct {
            template,
            pattern,
            dataset: own,
            ..
        } => {
            let dataset = dataset.as_ref().or(own.as_ref());
            let rows = session.answer(version, pattern, dataset, union, base)?;
            let mut triples = vec![];
            let mut seen = HashSet::new();
            for i in 0..rows.size {
                let mut fresh = HashMap::new();
                for t in template {
                    if let Some(t) = instance(t, &rows, i, &mut fresh)
                        && seen.insert(t.clone())
                    {
                        triples.push(t);
                    }
                }
            }
            Ok((wanted.graph.media_type(), graph(wanted.graph, &triples)?))
        }
        Query::Describe {
            pattern,
            dataset: own,
            ..
        } => {
            let dataset = dataset.as_ref().or(own.as_ref());
            let rows = session.answer(version, pattern, dataset, union, base)?;
            let triples = describe(&version.data, &rows, union);
            Ok((wanted.graph.media_type(), graph(wanted.graph, &triples)?))
        }
    }
}

fn projected(pattern: &GraphPattern) -> &[Variable] {
    use GraphPattern as G;
    match pattern {
        G::Project { variables, .. } => variables,
        G::Slice { inner, .. }
        | G::Distinct { inner }
        | G::Reduced { inner }
        | G::OrderBy { inner, .. } => projected(inner),
        _ => &[],
    }
}

fn graph(format: RdfFormat, triples: &[Triple]) -> R<Vec<u8>> {
    let mut writer = RdfSerializer::from_format(format).for_writer(vec![]);
    for t in triples {
        writer.serialize_triple(t)?;
    }
    Ok(writer.finish()?)
}

/// The subjects' own triples, following blank nodes. Reads the default graph,
/// or every graph under --union-default-graph.
fn describe(data: &Data, rows: &Rows, union: bool) -> Vec<Triple> {
    let [s, p, o, g] = data.index("spo").map(data::cells);
    let mut todo: Vec<i64> = rows.columns.values().flatten().copied().collect();
    todo.reverse();
    let mut done = HashSet::new();
    let mut seen = HashSet::new();
    let mut out = vec![];
    while let Some(id) = todo.pop() {
        if id < 0 || !done.insert(id) {
            continue;
        }
        let low = s.partition_point(|x| *x < id);
        for i in low..s.len() {
            if s[i] != id {
                break;
            }
            if (!union && g[i] >= 0) || !seen.insert((id, p[i], o[i])) {
                continue;
            }
            let (Some(subject), Some(Term::NamedNode(predicate)), Some(object)) = (
                rows.reader.term(id).and_then(resource),
                rows.reader.term(p[i]),
                rows.reader.term(o[i]),
            ) else {
                continue;
            };
            if matches!(object, Term::BlankNode(_)) {
                todo.push(o[i]);
            }
            out.push(Triple::new(subject, predicate, object));
        }
    }
    out
}

fn resource(term: Term) -> Option<NamedOrBlankNode> {
    match term {
        Term::NamedNode(n) => Some(n.into()),
        Term::BlankNode(b) => Some(b.into()),
        _ => None,
    }
}

/// Fill one template triple from a row. A row that leaves it incomplete, or
/// puts a term where RDF does not allow one, gives nothing.
fn instance(
    t: &TriplePattern,
    rows: &Rows,
    row: usize,
    fresh: &mut HashMap<String, BlankNode>,
) -> Option<Triple> {
    let mut fill = |t: &TermPattern| -> Option<Term> {
        match t {
            TermPattern::NamedNode(n) => Some(n.clone().into()),
            TermPattern::Literal(l) => Some(l.clone().into()),
            TermPattern::BlankNode(b) => Some(
                fresh
                    .entry(b.as_str().to_owned())
                    .or_default()
                    .clone()
                    .into(),
            ),
            TermPattern::Variable(v) => rows.reader.term(rows.id(v.as_str(), row)),
            #[allow(unreachable_patterns)]
            _ => None,
        }
    };
    let subject = resource(fill(&t.subject)?)?;
    let object = fill(&t.object)?;
    let predicate = match &t.predicate {
        NamedNodePattern::NamedNode(n) => n.clone(),
        NamedNodePattern::Variable(v) => match rows.reader.term(rows.id(v.as_str(), row))? {
            Term::NamedNode(n) => n,
            _ => return None,
        },
    };
    Some(Triple::new(subject, predicate, object))
}

fn ground(t: GroundTerm) -> R<Term> {
    Ok(match t {
        GroundTerm::NamedNode(n) => n.into(),
        GroundTerm::Literal(l) => l.into(),
        #[allow(unreachable_patterns)]
        _ => return Err("triple terms are not supported".into()),
    })
}
fn template_graph(g: TemplateGraph) -> GraphName {
    match g {
        TemplateGraph::NamedNode(n) => n.into(),
        TemplateGraph::DefaultGraph => GraphName::DefaultGraph,
    }
}
fn graph_of(g: &GraphNamePattern, rows: &Rows, row: usize) -> Option<GraphName> {
    match g {
        GraphNamePattern::NamedNode(n) => Some(n.clone().into()),
        GraphNamePattern::DefaultGraph => Some(GraphName::DefaultGraph),
        GraphNamePattern::Variable(v) => match rows.reader.term(rows.id(v.as_str(), row))? {
            Term::NamedNode(n) => Some(n.into()),
            Term::BlankNode(b) => Some(b.into()),
            _ => None,
        },
    }
}
fn delete_term(t: &GroundTermPattern) -> Option<TermPattern> {
    Some(match t {
        GroundTermPattern::NamedNode(n) => n.clone().into(),
        GroundTermPattern::Literal(l) => l.clone().into(),
        GroundTermPattern::Variable(v) => v.clone().into(),
        #[allow(unreachable_patterns)]
        _ => return None,
    })
}
fn hit(target: &GraphTarget, graph: Option<&Term>) -> bool {
    match target {
        GraphTarget::NamedNode(n) => graph.is_some_and(|g| *g == Term::from(n.clone())),
        GraphTarget::DefaultGraph => graph.is_none(),
        GraphTarget::NamedGraphs => graph.is_some(),
        GraphTarget::AllGraphs => true,
    }
}

/// Apply an update. Each changing operation rebuilds the store, and the result
/// replaces the old one only when all of them succeed. `chosen` is the dataset
/// that protocol parameters give the WHERE clauses.
pub fn update(
    engine: &Engine,
    dir: &Path,
    text: &str,
    chosen: Option<QueryDataset>,
    union: bool,
) -> R<()> {
    let parsed = SparqlParser::new().parse_update(text)?;
    let base = parsed.base_iri.map(|i| i.as_str().to_owned());
    let mut operations = parsed.operations;
    if let Some(chosen) = chosen {
        for operation in &mut operations {
            if let GraphUpdateOperation::DeleteInsert { using, .. } = operation {
                if using.is_some() {
                    return Err("using-graph-uri cannot go with WITH, USING or USING NAMED".into());
                }
                *using = Some(chosen.clone());
            }
        }
    }
    let _writer = engine
        .writer
        .lock()
        .map_err(|_| "an earlier update failed")?;
    let start = engine.version();
    let data = engine.run(move |session| {
        let mut version = start;
        for operation in operations {
            apply(session, &mut version, operation, union, base.as_deref())
                .map_err(|e| e.to_string())?;
        }
        Ok((*version.data).clone())
    })?;
    engine.replace(data, dir)
}

fn apply(
    session: &mut Session,
    version: &mut Version,
    operation: GraphUpdateOperation,
    union: bool,
    base: Option<&str>,
) -> R<()> {
    use GraphUpdateOperation as U;
    let mut loader;
    match operation {
        U::InsertData { data } => {
            loader = Loader::from_data(&version.data)?;
            // Blank nodes of the request are new ones.
            let mut fresh: HashMap<BlankNode, BlankNode> = HashMap::new();
            let mut renamed = |b: BlankNode| fresh.entry(b).or_default().clone();
            for q in data {
                let subject = match q.subject {
                    NamedOrBlankNode::BlankNode(b) => renamed(b).into(),
                    s => s,
                };
                let object = match q.object {
                    Term::BlankNode(b) => renamed(b).into(),
                    o => o,
                };
                let graph = template_graph(q.graph_name);
                loader.insert(Quad::new(subject, q.predicate, object, graph))?;
            }
        }
        U::DeleteData { data } => {
            loader = Loader::from_data(&version.data)?;
            let gone = data
                .into_iter()
                .map(|q| {
                    Ok(Quad::new(
                        q.subject,
                        q.predicate,
                        ground(q.object)?,
                        template_graph(q.graph_name),
                    ))
                })
                .collect::<R<Vec<_>>>()?;
            loader.remove(gone)?;
        }
        U::DeleteInsert {
            delete,
            insert,
            using,
            pattern,
        } => {
            let rows = session.answer(version, &pattern, using.as_ref(), union, base)?;
            let (mut gone, mut new) = (vec![], vec![]);
            for i in 0..rows.size {
                let mut fresh = HashMap::new();
                for q in &delete {
                    let (Some(subject), Some(object), Some(graph)) = (
                        delete_term(&q.subject),
                        delete_term(&q.object),
                        graph_of(&q.graph_name, &rows, i),
                    ) else {
                        continue;
                    };
                    let pattern = TriplePattern {
                        subject,
                        predicate: q.predicate.clone(),
                        object,
                    };
                    if let Some(t) = instance(&pattern, &rows, i, &mut fresh) {
                        gone.push(t.in_graph(graph));
                    }
                }
                for q in &insert {
                    let pattern = TriplePattern {
                        subject: q.subject.clone(),
                        predicate: q.predicate.clone(),
                        object: q.object.clone(),
                    };
                    if let (Some(t), Some(graph)) = (
                        instance(&pattern, &rows, i, &mut fresh),
                        graph_of(&q.graph_name, &rows, i),
                    ) {
                        new.push(t.in_graph(graph));
                    }
                }
            }
            if gone.is_empty() && new.is_empty() {
                return Ok(());
            }
            loader = Loader::from_data(&version.data)?;
            loader.remove(gone)?;
            for q in new {
                loader.insert(q)?;
            }
        }
        U::Clear { graph, .. } | U::Drop { graph, .. } => {
            loader = Loader::from_data(&version.data)?;
            loader.clear(|g| hit(&graph, g));
        }
        // Only graphs that hold a triple are kept.
        U::Create { .. } => return Ok(()),
        U::Load { .. } => return Err("LOAD is not supported; use the import command".into()),
    }
    let data = session.build(loader)?;
    *version = Version {
        // Never the number of a stored version, so no thread reuses it.
        number: version.number.wrapping_add(1 << 32),
        data: std::sync::Arc::new(data),
    };
    Ok(())
}
