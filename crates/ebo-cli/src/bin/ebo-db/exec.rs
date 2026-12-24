//! SPARQL query forms and updates on top of the rows that Ebo returns.
use crate::{
    R,
    data::NONE,
    engine::{Engine, Rows, Session, Version},
    load::{Delta, Loader},
};
use oxrdf::{
    BlankNode, GraphName, Literal, NamedOrBlankNode, Quad, Term, Triple, Variable, vocab::xsd,
};
use oxrdfio::{RdfFormat, RdfSerializer};
use sparesults::{QueryResultsFormat, QueryResultsSerializer};
use crate::sparql::{
    GraphUpdateOperation, Query, SparqlParser,
    algebra::{GraphPattern, GraphTarget, QueryDataset},
    term::{
        GraphName as TemplateGraph, GraphNamePattern, GroundTerm, GroundTermPattern,
        NamedNodePattern, TermPattern, TriplePattern,
    },
};
use std::collections::{HashMap, HashSet};

/// What a request asks to receive.
#[derive(Clone, Copy)]
pub struct Wanted {
    pub rows: QueryResultsFormat,
    pub graph: RdfFormat,
}
/// Which quads a query sees.
#[derive(Clone, Copy, Default)]
pub struct Scope {
    /// The default graph is the union of all graphs.
    pub union: bool,
    /// Leave out the derived quads.
    pub stated: bool,
}
impl Default for Wanted {
    fn default() -> Self {
        Self {
            rows: QueryResultsFormat::Json,
            graph: RdfFormat::NTriples,
        }
    }
}

/// The W3C tests expect TSV to write a double's exponent in lower case.
fn tsv_term(term: Term) -> Term {
    match term {
        Term::Literal(l) if l.datatype() == xsd::DOUBLE && l.value().contains('E') => {
            Literal::new_typed_literal(l.value().replace('E', "e"), xsd::DOUBLE).into()
        }
        term => term,
    }
}

/// `base` is what relative IRIs resolve against when the text names none.
fn parser(base: Option<&str>) -> R<SparqlParser> {
    let parser = SparqlParser::new();
    Ok(match base {
        Some(base) => parser.with_base_iri(base)?,
        None => parser,
    })
}

pub fn parse(text: &str, base: Option<&str>) -> R<Query> {
    Ok(parser(base)?.parse_query(text)?)
}

/// Run a query and serialise its result. Returns the media type too.
pub fn query(
    session: &mut Session,
    version: &Version,
    query: &Query,
    dataset: Option<QueryDataset>,
    scope: Scope,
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
            let rows = session.answer(version, pattern, dataset, scope, base)?;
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
                    .map(|t| {
                        if wanted.rows == QueryResultsFormat::Tsv {
                            t.map(tsv_term)
                        } else {
                            t
                        }
                    })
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
            let rows = session.answer(version, pattern, dataset, scope, base)?;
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
            let rows = session.answer(version, pattern, dataset, scope, base)?;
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
            let rows = session.answer(version, pattern, dataset, scope, base)?;
            let triples = describe(session, version, &rows, scope)?;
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
fn describe(session: &mut Session, version: &Version, rows: &Rows, scope: Scope) -> R<Vec<Triple>> {
    let mut todo: Vec<i64> = rows.columns.values().flatten().copied().collect();
    let mut done = HashSet::new();
    let mut seen = HashSet::new();
    let mut out = vec![];
    while !todo.is_empty() {
        todo.retain(|id| *id >= 0 && done.insert(*id));
        for row in session.outgoing(version, &std::mem::take(&mut todo), scope)? {
            if !seen.insert(row) {
                continue;
            }
            let [s, p, o] = row.map(|id| rows.reader.term(id));
            let (Some(subject), Some(Term::NamedNode(predicate)), Some(object)) =
                (s.and_then(resource), p, o)
            else {
                continue;
            };
            if matches!(object, Term::BlankNode(_)) {
                todo.push(row[2]);
            }
            out.push(Triple::new(subject, predicate, object));
        }
    }
    Ok(out)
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
    fn fill(
        t: &TermPattern,
        rows: &Rows,
        row: usize,
        fresh: &mut HashMap<String, BlankNode>,
    ) -> Option<Term> {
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
            TermPattern::Triple(t) => instance(t, rows, row, fresh).map(Term::from),
        }
    }
    let subject = resource(fill(&t.subject, rows, row, fresh)?)?;
    let object = fill(&t.object, rows, row, fresh)?;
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
        GroundTerm::Triple(t) => Triple::new(t.subject, t.predicate, ground(t.object)?).into(),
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
        GroundTermPattern::Triple(t) => TriplePattern {
            subject: delete_term(&t.subject)?,
            predicate: t.predicate.clone(),
            object: delete_term(&t.object)?,
        }
        .into(),
    })
}

/// Apply an update. New queries see all of its operations at once, and only
/// when every one succeeds. `chosen` is the dataset
/// that protocol parameters give the WHERE clauses.
pub fn update(
    engine: &Engine,
    text: &str,
    base: Option<&str>,
    chosen: Option<QueryDataset>,
    union: bool,
) -> R<()> {
    let parsed = parser(base)?.parse_update(text)?;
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
    let mut writer = engine
        .writer
        .lock()
        .map_err(|_| "an earlier update failed")?;
    let disk = writer.as_mut().ok_or("the store is open for reading")?;
    let start = engine.version();
    let reasoning = engine.reasoning.clone();
    // Each operation sees what follows from the ones before it.
    let (version, deltas) = engine.write(move |session| {
        let (mut version, mut deltas) = (start, vec![]);
        for operation in operations {
            let mut delta = apply(session, &version, operation, union, base.as_deref())?;
            if !delta.is_empty() {
                version = session.apply(&version, &mut delta, reasoning.as_ref())?;
                deltas.push(delta);
            }
        }
        Ok((version, deltas))
    })?;
    if deltas.is_empty() {
        return Ok(());
    }
    engine.commit(disk, version, &Delta::joined(deltas)?)
}

fn apply(
    session: &mut Session,
    version: &Version,
    operation: GraphUpdateOperation,
    union: bool,
    base: Option<&str>,
) -> R<Delta> {
    use GraphUpdateOperation as U;
    let mut loader = Loader::new(&version.data);
    match operation {
        U::InsertData { data } => {
            // Blank nodes of the request are new ones.
            let mut fresh: HashMap<BlankNode, BlankNode> = HashMap::new();
            fn renamed(t: Term, fresh: &mut HashMap<BlankNode, BlankNode>) -> Term {
                match t {
                    Term::BlankNode(b) => fresh.entry(b).or_default().clone().into(),
                    Term::Triple(t) => {
                        let subject = match t.subject {
                            NamedOrBlankNode::BlankNode(b) => {
                                fresh.entry(b).or_default().clone().into()
                            }
                            s => s,
                        };
                        Triple::new(subject, t.predicate, renamed(t.object, fresh)).into()
                    }
                    t => t,
                }
            }
            for q in data {
                let subject = match q.subject {
                    NamedOrBlankNode::BlankNode(b) => fresh.entry(b).or_default().clone().into(),
                    s => s,
                };
                let object = renamed(q.object, &mut fresh);
                let graph = template_graph(q.graph_name);
                loader.insert(Quad::new(subject, q.predicate, object, graph))?;
            }
        }
        U::DeleteData { data } => {
            for q in data {
                loader.remove(Quad::new(
                    q.subject,
                    q.predicate,
                    ground(q.object)?,
                    template_graph(q.graph_name),
                ))?;
            }
        }
        U::DeleteInsert {
            delete,
            insert,
            using,
            pattern,
        } => {
            let scope = Scope {
                union,
                stated: false,
            };
            let rows = session.answer(version, &pattern, using.as_ref(), scope, base)?;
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
                        loader.remove(t.in_graph(graph))?;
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
                        loader.insert(t.in_graph(graph))?;
                    }
                }
            }
        }
        U::Clear { graph, .. } | U::Drop { graph, .. } => {
            let (named, default) = match &graph {
                GraphTarget::NamedNode(n) => (Some(n.clone().into()), false),
                GraphTarget::DefaultGraph => (None, true),
                GraphTarget::NamedGraphs => {
                    (Some(NamedNodePattern::Variable(variable("g"))), false)
                }
                GraphTarget::AllGraphs => (Some(NamedNodePattern::Variable(variable("g"))), true),
            };
            let all = || GraphPattern::Bgp {
                patterns: vec![TriplePattern {
                    subject: variable("s").into(),
                    predicate: variable("p").into(),
                    object: variable("o").into(),
                }],
            };
            if default {
                let rows = session.answer(version, &all(), None, Scope::default(), None)?;
                rows.quads(["s", "p", "o", ""])
                    .for_each(|row| loader.remove_row(row));
            }
            if let Some(name) = named {
                let graph = match &name {
                    NamedNodePattern::NamedNode(n) => loader.known(&n.clone().into())?,
                    NamedNodePattern::Variable(_) => None,
                };
                let inner = all().into();
                let rows = session.answer(
                    version,
                    &GraphPattern::Graph { name, inner },
                    None,
                    Scope::default(),
                    None,
                )?;
                for [s, p, o, g] in rows.quads(["s", "p", "o", "g"]) {
                    let g = graph.unwrap_or(g);
                    if g != NONE {
                        loader.remove_row([s, p, o, g]);
                    }
                }
            }
        }
        // Only graphs that hold a triple are kept.
        U::Create { .. } => {}
        // Nothing is fetched, so a LOAD fails, which SILENT lets pass.
        U::Load { silent: true, .. } => {}
        U::Load { .. } => return Err("LOAD is not supported; use the import command".into()),
    }
    loader.finish()
}
fn variable(name: &str) -> Variable {
    Variable::new_unchecked(name)
}
