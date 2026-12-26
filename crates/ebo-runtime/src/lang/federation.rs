//! SPARQL 1.1 service leaves for the existing SPARQL algebra. Planning and
//! decoding are pure. Only the caller supplies authority, transport and data.
//! An endpoint name in the source is never a network destination by itself.
mod pattern;
mod results;

use crate::program::{Value, encode};
use oxrdf::{NamedNode, Term, Variable};
use std::collections::HashSet;
use url::Url;

/// Local policy and evidence errors stay visible even for SILENT.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Syntax,
    Unsupported,
    Variable,
    Nested,
    Denied,
    Redirect,
    Stale,
    Partial,
    Cancelled,
    ByteLimit,
    RowLimit,
    CellLimit,
    Malformed,
    ScopedBlank,
    Service(Failure),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    Unavailable,
    Http(u16),
}

/// One query leaf. The body is a complete SELECT without caller bindings.
/// Send it as application/sparql-query and accept application/sparql-results+json.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub service: NamedNode,
    pub select: String,
    pub variables: Vec<Variable>,
    pub silent: bool,
}

/// The host grants this exact subquery access to a particular dataset and
/// revision. Transport must omit credentials, forbid redirects, bound the
/// response while reading, and respect the host's deadline and cancellation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    pub dataset: NamedNode,
    pub endpoint: String,
    pub revision: String,
    pub max_bytes: usize,
    pub max_rows: usize,
    /// Maximum materialized cells, including unbound positions.
    pub max_cells: usize,
}

impl Source {
    fn validate(&self) -> Result<(), Error> {
        let url = Url::parse(&self.endpoint).map_err(|_| Error::Denied)?;
        if self.revision.is_empty()
            || url.as_str() != self.endpoint
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
            || !(url.scheme() == "https"
                || (url.scheme() == "http" && url.host_str() == Some("127.0.0.1")))
        {
            return Err(Error::Denied);
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Coverage {
    Complete,
    Partial,
    Unknown,
}

/// Coverage and revision require positive evidence from the authorized host.
/// A short page, by itself, conveys neither.
pub struct Reply {
    pub endpoint: String,
    pub status: u16,
    pub media_type: String,
    pub revision: String,
    pub coverage: Coverage,
    pub body: Vec<u8>,
}

/// Compile all leaves before requesting any authority. The outer query stays
/// with its existing planner. Unsupported SERVICE shapes fail before dispatch.
pub struct Services(Vec<Request>);

impl Services {
    pub fn parse(text: &str, base: Option<&str>) -> Result<Self, Error> {
        let parsed = super::sparql(text, false).map_err(|_| Error::Syntax)?;
        let doc = encode(parsed).map_err(|_| Error::Syntax)?;
        if doc["ok"] != true {
            return Err(Error::Syntax);
        }
        let body = &doc["body"];
        if body[0] != "Select" && body[0] != "Ask" {
            return Err(Error::Unsupported);
        }
        pattern::collect(&body[2], Some((&doc, base))).map(Self)
    }

    pub fn requests(&self) -> &[Request] {
        &self.0
    }

    /// The grant callback sees the exact subquery, including graph scope.
    /// No call to the transport is possible until every leaf has a grant.
    pub fn authorize(
        self,
        mut grant: impl FnMut(&Request) -> Option<Source>,
    ) -> Result<Authorized, Error> {
        let mut calls: Vec<(Request, Source)> = Vec::new();
        for request in self.0 {
            let source = grant(&request).ok_or(Error::Denied)?;
            source.validate()?;
            if calls
                .iter()
                .any(|(r, s)| r.service == request.service && s.dataset != source.dataset)
            {
                return Err(Error::Denied);
            }
            if calls
                .iter()
                .any(|(_, s)| s.dataset == source.dataset && s.revision != source.revision)
            {
                return Err(Error::Stale);
            }
            calls.push((request, source));
        }
        Ok(Authorized(calls))
    }
}

/// Lower service nodes in the resolved SPARQL algebra used by Ebonest.
/// This query-only entry takes the graph pattern, after IRI resolution and
/// local validation. Keep observations alongside the rewritten plan. Local
/// operators (including OPTIONAL, projection and joins) remain untouched.
pub fn resolve(
    tree: Value,
    grant: impl FnMut(&Request) -> Option<Source>,
    send: impl FnMut(&Request, &Source) -> Result<Reply, Error>,
) -> Result<(Value, Vec<Observation>), Error> {
    resolve_with_preflight(tree, grant, |_| Ok(()), send)
}

/// Resolve with one host gate after every leaf has a valid descriptor and
/// before the first send. The host must validate the complete ordered plan,
/// limits and live authority here. A failure is never silenced. Pure local
/// queries consume no permit. The host retains responsibility for readiness,
/// rechecking authority at dispatch and publication, and retiring tickets.
pub fn resolve_with_preflight(
    tree: Value,
    grant: impl FnMut(&Request) -> Option<Source>,
    preflight: impl FnOnce(&[(Request, Source)]) -> Result<(), Error>,
    send: impl FnMut(&Request, &Source) -> Result<Reply, Error>,
) -> Result<(Value, Vec<Observation>), Error> {
    resolve_using(tree, grant, |authorized| {
        if !authorized.0.is_empty() {
            checkpoint()?;
            preflight(&authorized.0)?;
        }
        authorized.execute(send)
    })
}

/// Only for independent reads explicitly permitted even if the first fails.
/// The host must verify the ordered descriptors and outer plan and atomically
/// spend both scoped grants in admit. Return one permit per slot in order.
/// live checks the whole ticket before each start, collection and return.
/// start must bind the permit to that exact slot and descriptor, recheck at
/// physical dispatch and return without waiting. Start errors abort the pair.
/// Carry service failures to finish for ordered decoding and SILENT handling.
/// Bound each reader at ingress. Dropping unfinished handles must retire and
/// drain work. The host owns blocking cancellation and final publication.
pub fn resolve_pair<P, T>(
    tree: Value,
    grant: impl FnMut(&Request) -> Option<Source>,
    admit: impl FnOnce(&[(Request, Source); 2]) -> Result<[P; 2], Error>,
    mut live: impl FnMut() -> Result<(), Error>,
    mut start: impl FnMut(usize, &Request, &Source, P) -> Result<T, Error>,
    mut finish: impl FnMut(usize, &Request, &Source, T) -> Result<Reply, Error>,
) -> Result<(Value, Vec<Observation>), Error> {
    let mut check = || {
        checkpoint()?;
        live()?;
        checkpoint()
    };
    let result = resolve_using(tree, grant, |authorized| {
        let pair: &[_; 2] = authorized
            .0
            .as_slice()
            .try_into()
            .map_err(|_| Error::Unsupported)?;
        checkpoint()?;
        let permits = admit(pair)?;
        let mut pending = Vec::with_capacity(2);
        for (slot, permit) in permits.into_iter().enumerate() {
            let (request, source) = &pair[slot];
            check()?;
            pending.push(start(slot, request, source, permit)?);
        }
        let mut handles = pending.into_iter().enumerate();
        authorized.execute(|request, source| {
            let (slot, handle) = handles.next().ok_or(Error::Denied)?;
            check()?;
            finish(slot, request, source, handle)
        })
    })?;
    check()?;
    Ok(result)
}

fn resolve_using(
    tree: Value,
    grant: impl FnMut(&Request) -> Option<Source>,
    execute: impl FnOnce(Authorized) -> Result<Vec<Observation>, Error>,
) -> Result<(Value, Vec<Observation>), Error> {
    let mut tree = encode(tree).map_err(|_| Error::Syntax)?;
    let services = Services(pattern::collect(&tree, None)?);
    let results = execute(services.authorize(grant)?)?;
    let mut leaves = results.iter();
    pattern::lower(&mut tree, &mut leaves)?;
    if leaves.next().is_some() {
        return Err(Error::Syntax);
    }
    let tree = crate::program::decode(tree).map_err(|_| Error::Syntax)?;
    Ok((tree, results))
}

pub struct Authorized(Vec<(Request, Source)>);

fn checkpoint() -> Result<(), Error> {
    crate::memory::checkpoint().map_err(|_| Error::Cancelled)
}

impl Authorized {
    /// Consume one set of grants. The host must check each grant is still
    /// current before dispatch. It can also supply recorded replies offline.
    /// A read scope is polled at each transport boundary and during decoding.
    /// The host is responsible for interrupting its own blocking operations.
    pub fn execute(
        self,
        mut send: impl FnMut(&Request, &Source) -> Result<Reply, Error>,
    ) -> Result<Vec<Observation>, Error> {
        let mut observations = Vec::new();
        for (request, source) in self.0 {
            let mut bytes = 0;
            checkpoint()?;
            let sent = send(&request, &source);
            checkpoint()?;
            let reply = sent
                .map_err(|error| match error {
                    Error::Service(Failure::Http(code)) => http_error(code),
                    other => other,
                })
                .and_then(|reply| {
                    bytes = reply.body.len();
                    receive(&request, &source, reply)
                });
            let (rows, failure) = match reply {
                Ok(rows) => (rows, None),
                Err(Error::Service(reason)) if request.silent => {
                    if source.max_rows == 0 {
                        return Err(Error::RowLimit);
                    }
                    if request.variables.len() > source.max_cells {
                        return Err(Error::CellLimit);
                    }
                    (vec![vec![None; request.variables.len()]], Some(reason))
                }
                Err(error) => return Err(error),
            };
            observations.push(Observation {
                request,
                source,
                rows,
                failure,
                bytes,
            });
        }
        checkpoint()?;
        Ok(observations)
    }
}

type Row = Vec<Option<Term>>;

fn http_error(code: u16) -> Error {
    match code {
        300..=399 => Error::Redirect,
        401 | 403 => Error::Denied,
        400..=599 => Error::Service(Failure::Http(code)),
        _ => Error::Partial,
    }
}

fn receive(request: &Request, source: &Source, reply: Reply) -> Result<Vec<Row>, Error> {
    if reply.endpoint != source.endpoint || (300..400).contains(&reply.status) {
        return Err(Error::Redirect);
    }
    if reply.body.len() > source.max_bytes {
        return Err(Error::ByteLimit);
    }
    if reply.status != 200 {
        return Err(http_error(reply.status));
    }
    if reply.revision != source.revision {
        return Err(Error::Stale);
    }
    if reply.coverage != Coverage::Complete {
        return Err(Error::Partial);
    }
    if !reply
        .media_type
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .eq_ignore_ascii_case("application/sparql-results+json")
    {
        return Err(Error::Malformed);
    }
    results::decode(&reply.body, &request.variables, source)
}

/// One solution per response row, in request column order. None is unbound.
/// SILENT failure has one empty mapping and a reason. Empty success has no rows.
#[derive(Debug)]
pub struct Observation {
    pub request: Request,
    pub source: Source,
    pub rows: Vec<Row>,
    pub failure: Option<Failure>,
    pub bytes: usize,
}

impl Observation {
    /// Standard inline data for a local provider. Never serialize a scoped
    /// blank as a SPARQL constant or send a binding on to another endpoint.
    pub fn values_clause(&self) -> Result<String, Error> {
        use std::fmt::Write;
        let mut text = String::from("VALUES (");
        for v in &self.request.variables {
            write!(text, "{v} ").unwrap();
        }
        text.push_str(") { ");
        for row in &self.rows {
            text.push('(');
            for cell in row {
                match cell {
                    None => text.push_str("UNDEF "),
                    Some(Term::BlankNode(_)) => return Err(Error::ScopedBlank),
                    Some(Term::Triple(_)) => return Err(Error::Unsupported),
                    Some(term) => write!(text, "{term} ").unwrap(),
                }
            }
            text.push_str(") ");
        }
        text.push('}');
        Ok(text)
    }

    /// Explicit set projection for Ebo consumers only. Keep SPARQL bags intact.
    pub fn distinct(&self, columns: &[Variable]) -> Result<HashSet<Row>, Error> {
        let positions = columns
            .iter()
            .map(|v| {
                self.request
                    .variables
                    .iter()
                    .position(|x| x == v)
                    .ok_or(Error::Unsupported)
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(self
            .rows
            .iter()
            .map(|row| positions.iter().map(|&i| row[i].clone()).collect())
            .collect())
    }
}
