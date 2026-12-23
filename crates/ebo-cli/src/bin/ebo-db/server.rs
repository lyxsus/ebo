//! The SPARQL 1.1 protocol over HTTP, at /sparql.
use crate::{
    R,
    data::Data,
    engine::{Code, Engine},
    exec,
};
use oxigraph::io::RdfFormat;
use sparesults::QueryResultsFormat;
use spargebra::{Query, algebra::QueryDataset};
use std::{io::Read, path::Path, sync::Arc, time::Instant};
use tiny_http::{Header, Method, Request, Response, Server};

pub struct Options {
    pub port: u16,
    pub workers: usize,
    pub writable: bool,
    pub union: bool,
}

const LIMIT: u64 = 16 << 20;

pub fn serve(code: &Code, dir: &Path, options: Options) -> R<()> {
    let data = match Data::open(dir)? {
        Some(data) => data,
        None if options.writable => {
            let engine = Engine::start(code, Data::default(), 1)?;
            let data = engine.run(|s| s.build(Default::default()).map_err(|e| e.to_string()))?;
            data.save(dir)?;
            data
        }
        None => return Err(format!("no database in {}", dir.display()).into()),
    };
    let quads = data.quads();
    let engine = Arc::new(Engine::start(code, data, options.workers)?);
    let server = Server::http(("127.0.0.1", options.port)).map_err(|e| e.to_string())?;
    let address = server
        .server_addr()
        .to_ip()
        .ok_or("expected an IP address")?;
    eprintln!("{quads} quads, {} workers", options.workers);
    eprintln!("http://{address}/sparql");
    let (server, options) = (Arc::new(server), Arc::new(options));
    let threads: Vec<_> = (0..options.workers * 2)
        .map(|_| {
            let (server, engine, options) = (server.clone(), engine.clone(), options.clone());
            let dir = dir.to_owned();
            std::thread::spawn(move || {
                while let Ok(request) = server.recv() {
                    handle(request, &engine, &dir, &options, address.port());
                }
            })
        })
        .collect();
    for t in threads {
        let _ = t.join();
    }
    Ok(())
}

struct Reply {
    status: u16,
    media: &'static str,
    body: Vec<u8>,
}
fn error(status: u16, message: impl ToString) -> Reply {
    Reply {
        status,
        media: "text/plain; charset=utf-8",
        body: format!("{}\n", message.to_string()).into_bytes(),
    }
}

fn header<'a>(request: &'a Request, name: &'static str) -> Option<&'a str> {
    request
        .headers()
        .iter()
        .find(|h| h.field.equiv(name))
        .map(|h| h.value.as_str())
}

/// The first type the client lists that can be written.
fn wanted(accept: &str) -> exec::Wanted {
    let mut wanted = exec::Wanted::default();
    let types = || accept.split(',').filter_map(|t| t.split(';').next());
    if let Some(f) = types().find_map(|t| QueryResultsFormat::from_media_type(t.trim())) {
        wanted.rows = f;
    }
    if let Some(f) = types().find_map(|t| {
        let t = t.trim();
        // Generic types name a results format, not a graph format.
        (!["application/json", "application/xml", "text/plain"].contains(&t))
            .then(|| RdfFormat::from_media_type(t))
            .flatten()
    }) {
        wanted.graph = f;
    }
    wanted
}

fn handle(mut request: Request, engine: &Engine, dir: &Path, options: &Options, port: u16) {
    let start = Instant::now();
    let reply = respond(&mut request, engine, dir, options, port);
    eprintln!(
        "{} {} {} bytes {:.1} ms",
        request.method(),
        reply.status,
        reply.body.len(),
        start.elapsed().as_secs_f64() * 1000.0
    );
    let response = Response::from_data(reply.body).with_status_code(reply.status);
    let response = match Header::from_bytes("Content-Type", reply.media) {
        Ok(h) => response.with_header(h),
        Err(()) => response,
    };
    let _ = request.respond(response);
}

fn respond(
    request: &mut Request,
    engine: &Engine,
    dir: &Path,
    options: &Options,
    port: u16,
) -> Reply {
    // A web page that reaches this server under another name is refused.
    let host = header(request, "Host").unwrap_or("");
    if ![format!("127.0.0.1:{port}"), format!("localhost:{port}")].contains(&host.to_owned()) {
        return error(403, "unexpected Host header");
    }
    let url = request.url().to_owned();
    let (path, search) = url.split_once('?').unwrap_or((&url, ""));
    if path == "/" && *request.method() == Method::Get {
        let data = engine.version().data;
        return Reply {
            status: 200,
            media: "application/json",
            body: format!("{}\n", data.summary()).into_bytes(),
        };
    }
    if path != "/sparql" {
        return error(404, "the endpoint is /sparql");
    }
    let content = header(request, "Content-Type")
        .and_then(|h| h.split(';').next())
        .unwrap_or("")
        .trim()
        .to_owned();
    let wanted = wanted(header(request, "Accept").unwrap_or(""));
    let origin = header(request, "Origin").is_some();
    let mut params: Vec<(String, String)> = url::form_urlencoded::parse(search.as_bytes())
        .into_owned()
        .collect();
    let mut body = String::new();
    if *request.method() == Method::Post {
        let read = request
            .as_reader()
            .take(LIMIT + 1)
            .read_to_string(&mut body);
        if read.is_err() || body.len() as u64 > LIMIT {
            return error(400, "expected at most 16 MiB of UTF-8");
        }
        match content.as_str() {
            "application/sparql-query" => params.push(("query".into(), body)),
            "application/sparql-update" => params.push(("update".into(), body)),
            "application/x-www-form-urlencoded" => {
                params.extend(url::form_urlencoded::parse(body.as_bytes()).into_owned());
            }
            _ => return error(415, "unsupported content type"),
        }
    } else if *request.method() != Method::Get {
        return error(405, "use GET or POST");
    }
    let value = |name: &str| params.iter().find(|(k, _)| k == name).map(|(_, v)| v);
    if let Some(text) = value("update") {
        if !options.writable {
            return error(403, "start the server with --writable to allow updates");
        }
        if origin || *request.method() != Method::Post {
            return error(403, "updates are not accepted from web pages");
        }
        let chosen = match dataset(&params, "using-graph-uri", "using-named-graph-uri") {
            Ok(d) => d,
            Err(e) => return error(400, e),
        };
        return match exec::update(engine, dir, text, chosen, options.union) {
            Ok(()) => Reply {
                status: 204,
                media: "text/plain",
                body: vec![],
            },
            Err(e) => error(400, e),
        };
    }
    let Some(text) = value("query") else {
        return error(400, "expected a query");
    };
    let query: Query = match exec::parse(text) {
        Ok(q) => q,
        Err(e) => return error(400, e),
    };
    let dataset = match dataset(&params, "default-graph-uri", "named-graph-uri") {
        Ok(d) => d,
        Err(e) => return error(400, e),
    };
    let version = engine.version();
    let union = options.union;
    match engine.run(move |session| {
        exec::query(session, &version, &query, dataset, union, wanted).map_err(|e| e.to_string())
    }) {
        Ok((media, body)) => Reply {
            status: 200,
            media,
            body,
        },
        Err(e) => error(400, e),
    }
}

/// The dataset that protocol parameters choose, which replaces the query's own.
fn dataset(params: &[(String, String)], default: &str, named: &str) -> R<Option<QueryDataset>> {
    let graphs = |name: &str| {
        params
            .iter()
            .filter(|(k, _)| k == name)
            .map(|(_, v)| oxrdf::NamedNode::new(v.as_str()))
            .collect::<Result<Vec<_>, _>>()
    };
    let (default, named) = (graphs(default)?, graphs(named)?);
    Ok(
        (!default.is_empty() || !named.is_empty()).then_some(QueryDataset {
            default,
            named: Some(named),
        }),
    )
}
