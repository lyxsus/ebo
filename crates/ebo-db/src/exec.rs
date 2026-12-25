//! SPARQL query forms and updates on top of the rows that Ebo returns.
use crate::sparql::Parsed;
use crate::sparql::{
    GraphUpdateOperation, Query, SparqlParser,
    GraphTarget, QueryDataset,
    term::{
        GraphName as TemplateGraph, GraphNamePattern, GroundTerm, GroundTermPattern,
        NamedNodePattern, TermPattern, TriplePattern,
    },
};
use crate::{
    R,
    data::NONE,
    engine::{Engine, Rows, Session, Version},
    load::{Delta, Loader},
};
use oxrdf::{
    BlankNode, GraphName, Literal, NamedOrBlankNode, Quad, Term, Triple, Variable, vocab::xsd,
};
use ebo_runtime::memory::{self, Allowance};
use oxrdfio::{RdfFormat, RdfSerializer};
use sparesults::{QueryResultsFormat, QueryResultsSerializer};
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

/// What a query finds.
pub enum Answer {
    /// `SELECT`: the values of the variables in each solution. One that a
    /// solution leaves unbound is `None`.
    Solutions {
        variables: Vec<Variable>,
        rows: Vec<Vec<Option<Term>>>,
    },
    /// `ASK`.
    Boolean(bool),
    /// `CONSTRUCT` and `DESCRIBE`.
    Graph(Vec<Triple>),
}
impl Answer {
    /// Write it out. Returns the media type too.
    pub fn serialize(&self, wanted: Wanted) -> R<(&'static str, Vec<u8>)> {
        let mut out = vec![];
        match self {
            Self::Solutions { variables, rows } => {
                let mut writer = QueryResultsSerializer::from_format(wanted.rows)
                    .serialize_solutions_to_writer(&mut out, variables.clone())?;
                for row in rows {
                    let terms: Vec<Option<Term>> = if wanted.rows == QueryResultsFormat::Tsv {
                        row.iter().map(|t| t.clone().map(tsv_term)).collect()
                    } else {
                        row.clone()
                    };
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
            Self::Boolean(found) => {
                QueryResultsSerializer::from_format(wanted.rows)
                    .serialize_boolean_to_writer(&mut out, *found)?;
                Ok((wanted.rows.media_type(), out))
            }
            Self::Graph(triples) => Ok((wanted.graph.media_type(), graph(wanted.graph, triples)?)),
        }
    }
}

/// Run a query.
pub fn answer(
    session: &mut Session,
    version: &Version,
    query: &Query,
    dataset: Option<QueryDataset>,
    scope: Scope,
) -> R<Answer> {
    let (Query::Select {
        base_iri,
        dataset: own,
        tree,
    }
    | Query::Ask {
        base_iri,
        dataset: own,
        tree,
    }
    | Query::Construct {
        base_iri,
        dataset: own,
        tree,
        ..
    }
    | Query::Describe {
        base_iri,
        dataset: own,
        tree,
    }) = query;
    let base = base_iri.as_ref().map(|i| i.as_str());
    let dataset = dataset.as_ref().or(own.as_ref());
    let rows = session.answer(version, tree, dataset, scope, base)?;
    Ok(match query {
        Query::Select { .. } => {
            let variables = projected(tree)?;
            let columns: Vec<_> = variables
                .iter()
                .map(|v| rows.columns.get(v.as_str()))
                .collect();
            let found = (0..rows.size)
                .map(|i| {
                    columns
                        .iter()
                        .map(|c| c.and_then(|c| rows.reader.term(c[i])))
                        .collect()
                })
                .collect();
            Answer::Solutions {
                variables,
                rows: found,
            }
        }
        Query::Ask { .. } => Answer::Boolean(rows.size > 0),
        Query::Construct { template, .. } => {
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
            Answer::Graph(triples)
        }
        Query::Describe { .. } => Answer::Graph(describe(session, version, &rows, scope)?),
    })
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
    answer(session, version, query, dataset, scope)?.serialize(wanted)
}

/// [`query`] under an allowance. A query that uses it up fails with what ran out.
pub fn query_within(
    allowance: Allowance,
    session: &mut Session,
    version: &Version,
    asked: &Query,
    dataset: Option<QueryDataset>,
    scope: Scope,
    wanted: Wanted,
) -> R<(&'static str, Vec<u8>)> {
    let (done, passed) = memory::within(allowance, || {
        query(session, version, asked, dataset, scope, wanted)
    });
    match passed {
        Some(why) => Err(format!("the query was stopped: {why}").into()),
        None => done,
    }
}

/// The variables of a SELECT, which its Project lists.
fn projected(mut tree: &Parsed) -> R<Vec<Variable>> {
    let bad = || "the query has no list of variables";
    loop {
        let Parsed::List(items) = tree else {
            return Err(bad().into());
        };
        match items.as_slice() {
            [Parsed::Text(kind), _, Parsed::List(names)] if kind == "Project" => {
                return names
                    .iter()
                    .map(|name| match name {
                        Parsed::List(v) => match v.as_slice() {
                            [_, Parsed::Text(name)] => Ok(Variable::new_unchecked(name.clone())),
                            _ => Err(bad().into()),
                        },
                        _ => Err(bad().into()),
                    })
                    .collect();
            }
            [_, inner, ..] => tree = inner,
            _ => return Err(bad().into()),
        }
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
    // What others committed is read first, and none can commit until the end.
    let mut writing = engine.writing()?;
    let start = engine.version();
    let reasoning = engine.reasoning();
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
    engine.commit(&mut writing, version, &Delta::joined(deltas)?)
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
            tree,
        } => {
            let scope = Scope {
                union,
                stated: false,
            };
            let rows = session.answer(version, &tree, using.as_ref(), scope, base)?;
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
            if default {
                let rows = session.answer(version, &Parsed::all(None), None, Scope::default(), None)?;
                rows.quads(["s", "p", "o", ""])
                    .for_each(|row| loader.remove_row(row));
            }
            if let Some(name) = named {
                let graph = match &name {
                    NamedNodePattern::NamedNode(n) => loader.known(&n.clone().into())?,
                    NamedNodePattern::Variable(_) => None,
                };
                let tree = Parsed::all(Some(match &name {
                    NamedNodePattern::NamedNode(n) => n.as_str(),
                    NamedNodePattern::Variable(_) => "?g",
                }));
                let rows = session.answer(version, &tree, None, Scope::default(), None)?;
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
    let mut delta = loader.finish()?;
    session.number(&mut delta)?;
    Ok(delta)
}
fn variable(name: &str) -> Variable {
    Variable::new_unchecked(name)
}
