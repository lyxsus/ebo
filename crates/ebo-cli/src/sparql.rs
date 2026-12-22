use oxigraph::{
    sparql::{QueryResults, QuerySolutionIter, ServiceHandler, SparqlEvaluator},
    store::Store,
};
use oxrdf::{GraphName, NamedNode, Quad};
use sparesults::{QueryResultsFormat, QueryResultsParser, QueryResultsSerializer};
use std::{
    io::{self, Read, Write},
    time::Duration,
};
type R<T> = Result<T, Box<dyn std::error::Error>>;
const JSON: &str = "application/sparql-results+json";
fn remote(endpoint: &str, text: &str) -> R<Vec<u8>> {
    let response = ureq::AgentBuilder::new()
        .redirects(0)
        .timeout(Duration::from_secs(20))
        .build()
        .post(endpoint)
        .set("Content-Type", "application/sparql-query")
        .set("Accept", JSON)
        .send_string(text)?;
    if response.status() != 200 {
        return Err("unexpected SPARQL response".into());
    }
    let mut data = vec![];
    response
        .into_reader()
        .take(16777217)
        .read_to_end(&mut data)?;
    if data.len() > 16777216 {
        return Err("response limit".into());
    }
    Ok(data)
}
struct Endpoint(String);
impl ServiceHandler for Endpoint {
    type Error = io::Error;
    fn handle(
        &self,
        pattern: &spargebra::algebra::GraphPattern,
        base: Option<&oxiri::Iri<String>>,
    ) -> io::Result<QuerySolutionIter<'static>> {
        let query = spargebra::Query::Select {
            dataset: None,
            pattern: pattern.clone(),
            base_iri: base.cloned(),
        };
        let data =
            remote(&self.0, &query.to_string()).map_err(|e| io::Error::other(e.to_string()))?;
        let parsed = QueryResultsParser::from_format(QueryResultsFormat::Json)
            .for_reader(io::Cursor::new(data))
            .map_err(io::Error::other)?;
        match QueryResults::from(parsed) {
            QueryResults::Solutions(s) => Ok(s),
            _ => Err(io::Error::other("expected solutions")),
        }
    }
}
fn load(file: &str, rev: &str) -> R<(u64, Store)> {
    let (id, text) = crate::db::snapshot(file, rev)?;
    let data = crate::db::parse(&text)?;
    let store = Store::new()?;
    for (g, graph) in data.graphs() {
        match g {
            GraphName::NamedNode(n) => {
                store.insert_named_graph(n)?;
            }
            GraphName::BlankNode(b) => {
                store.insert_named_graph(b)?;
            }
            _ => {}
        }
        for t in graph.triples() {
            store.insert(&Quad::new(
                t.subject.clone(),
                t.predicate.clone(),
                t.object.clone(),
                g.clone(),
            ))?;
        }
    }
    Ok((id, store))
}
fn encode(result: QueryResults<'_>) -> R<(&'static str, Vec<u8>)> {
    let serializer = QueryResultsSerializer::from_format(QueryResultsFormat::Json);
    let mut bytes = vec![];
    match result {
        QueryResults::Boolean(b) => {
            serializer.serialize_boolean_to_writer(&mut bytes, b)?;
        }
        QueryResults::Solutions(rows) => {
            let mut writer =
                serializer.serialize_solutions_to_writer(&mut bytes, rows.variables().to_vec())?;
            for r in rows {
                writer.serialize(&r?)?;
            }
            writer.finish()?;
        }
        QueryResults::Graph(triples) => {
            for t in triples {
                writeln!(bytes, "{} .", t?)?;
            }
            return Ok(("application/n-triples", bytes));
        }
    }
    Ok((JSON, bytes))
}
fn query(store: &Store, text: &str, services: &[String]) -> R<(&'static str, Vec<u8>)> {
    let mut evaluator = SparqlEvaluator::new();
    for url in services {
        evaluator = evaluator.with_service_handler(NamedNode::new(url)?, Endpoint(url.clone()));
    }
    encode(evaluator.parse_query(text)?.on_store(store).execute()?)
}
fn source(path: &str) -> R<String> {
    if path.ends_with(".ebo") {
        let p = crate::app::link(path)?;
        return Ok(crate::app::call(&p, "query", vec![])?
            .as_str()
            .ok_or("query() must return a string")?
            .into());
    }
    Ok(std::fs::read_to_string(path)?)
}
fn command(args: &[String]) -> R<()> {
    match args {
        [op, file, rev, path, services @ ..] if op == "query" => {
            let (_, store) = load(file, rev)?;
            io::stdout().write_all(&query(&store, &source(path)?, services)?.1)?;
        }
        [op, url, path] if op == "client" => {
            let data = remote(url, &source(path)?)?;
            let parsed =
                QueryResultsParser::from_format(QueryResultsFormat::Json).for_slice(&data)?;
            io::stdout().write_all(&encode(parsed.into())?.1)?;
        }
        [op, file, rev, port] if op == "serve" => {
            use tiny_http::{Header, Method, Response, Server};
            let (id, store) = load(file, rev)?;
            let server =
                Server::http(("127.0.0.1", port.parse::<u16>()?)).map_err(|e| e.to_string())?;
            let addr = server.server_addr().to_string();
            eprintln!("http://{addr}/sparql");
            for mut r in server.incoming_requests() {
                let header = |name: &'static str| {
                    r.headers()
                        .iter()
                        .find(|h| h.field.equiv(name))
                        .map(|h| h.value.as_str())
                };
                let mut body = String::new();
                let request = if header("Host") != Some(&addr) || header("Origin").is_some() {
                    None
                } else if *r.method() == Method::Get && r.url().starts_with("/sparql?") {
                    url::form_urlencoded::parse(&r.url().as_bytes()[8..])
                        .find(|(k, _)| k == "query")
                        .map(|(_, v)| v.into_owned())
                } else if *r.method() == Method::Post
                    && r.url() == "/sparql"
                    && header("Content-Type")
                        .is_some_and(|h| h.split(';').next() == Some("application/sparql-query"))
                    && r.as_reader()
                        .take(1048577)
                        .read_to_string(&mut body)
                        .is_ok()
                    && body.len() <= 1048576
                {
                    Some(body)
                } else {
                    None
                };
                let (status, kind, bytes) = match request.and_then(|q| query(&store, &q, &[]).ok())
                {
                    Some((kind, b)) => (200, kind, b),
                    None => (400, "text/plain", b"expected local SPARQL query".to_vec()),
                };
                let _ = r.respond(
                    Response::from_data(bytes)
                        .with_status_code(status)
                        .with_header(Header::from_bytes("Content-Type", kind).unwrap())
                        .with_header(Header::from_bytes("Ebo-Revision", id.to_string()).unwrap()),
                );
            }
        }
        _ => {
            return Err(
                "sparql query DB REV FILE [SERVICE_URL ...] | client URL FILE | serve DB REV PORT"
                    .into(),
            );
        }
    }
    Ok(())
}
pub fn run(args: Vec<String>) -> Result<bool, String> {
    command(&args).map(|_| true).map_err(|e| e.to_string())
}
