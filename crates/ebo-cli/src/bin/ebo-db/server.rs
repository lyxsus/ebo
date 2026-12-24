//! The SPARQL 1.1 protocol over HTTP, at /sparql.
use crate::{
    R,
    disk::{self, Disk},
    engine::{Code, Engine},
    exec,
};
use oxrdfio::RdfFormat;
use sparesults::QueryResultsFormat;
use crate::sparql::{Query, algebra::QueryDataset};
use std::{
    io::Read,
    path::Path,
    sync::{Arc, mpsc::Sender},
    time::Instant,
};
use tiny_http::{Header, Method, Request, Response, Server};

pub struct Options {
    pub port: u16,
    pub workers: usize,
    pub writable: bool,
    /// Move commits from the log into files once it has this many bytes.
    pub log_limit: u64,
    pub union: bool,
}

const LIMIT: u64 = 16 << 20;

pub fn serve(code: &Code, dir: &Path, options: Options) -> R<()> {
    let (disk, opened) = if options.writable {
        let (disk, opened) = Disk::claim(dir, true)?;
        (Some(disk), opened)
    } else {
        let opened = disk::open(dir)?;
        (
            None,
            opened.ok_or_else(|| format!("no database in {}", dir.display()))?,
        )
    };
    let engine = Engine::start(code, dir.to_owned(), opened, disk, options.workers)?;
    let engine = Arc::new(engine);
    let upkeep = if options.writable {
        let wake = engine.upkeep(code, options.log_limit)?;
        let _ = wake.send(());
        Some(wake)
    } else {
        None
    };
    let summary = summary(&engine)?;
    let server = Server::http(("127.0.0.1", options.port)).map_err(|e| e.to_string())?;
    let address = server
        .server_addr()
        .to_ip()
        .ok_or("expected an IP address")?;
    eprintln!("{} quads, {} workers", summary["quads"], options.workers);
    eprintln!("http://{address}/sparql");
    let (server, options) = (Arc::new(server), Arc::new(options));
    let threads: Vec<_> = (0..options.workers * 2)
        .map(|_| {
            let (server, engine, options) = (server.clone(), engine.clone(), options.clone());
            let upkeep = upkeep.clone();
            std::thread::spawn(move || {
                while let Ok(request) = server.recv() {
                    handle(request, &engine, upkeep.as_ref(), &options, address.port());
                }
            })
        })
        .collect();
    for t in threads {
        let _ = t.join();
    }
    Ok(())
}

pub fn summary(engine: &Engine) -> R<serde_json::Value> {
    let version = engine.version();
    engine.run(move |session| session.summary(&version))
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

fn handle(
    mut request: Request,
    engine: &Engine,
    upkeep: Option<&Sender<()>>,
    options: &Options,
    port: u16,
) {
    let start = Instant::now();
    let reply = respond(&mut request, engine, upkeep, options, port);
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
    upkeep: Option<&Sender<()>>,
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
        return match summary(engine) {
            Ok(found) => Reply {
                status: 200,
                media: "application/json",
                body: format!("{found}\n").into_bytes(),
            },
            Err(e) => error(500, e),
        };
    }
    // The endpoint is the base of a request that names none.
    let base = format!("http://{host}{path}");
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
    let asked = |(k, _): &&(String, String)| k == "query" || k == "update";
    if params.iter().filter(asked).count() > 1 {
        return error(400, "expected one query or one update");
    }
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
        return match exec::update(engine, text, Some(&base), chosen, options.union) {
            Ok(()) => {
                upkeep.map(|wake| wake.send(()));
                Reply {
                    status: 204,
                    media: "text/plain",
                    body: vec![],
                }
            }
            Err(e) => error(400, e),
        };
    }
    let Some(text) = value("query") else {
        return error(400, "expected a query");
    };
    let query: Query = match exec::parse(text, Some(&base)) {
        Ok(q) => q,
        Err(e) => return error(400, e),
    };
    let dataset = match dataset(&params, "default-graph-uri", "named-graph-uri") {
        Ok(d) => d,
        Err(e) => return error(400, e),
    };
    let version = engine.version();
    let scope = exec::Scope {
        union: options.union,
        stated: match value("inference").map(String::as_str) {
            None | Some("true") => false,
            Some("false") => true,
            Some(_) => return error(400, "inference is true or false"),
        },
    };
    match engine.run(move |session| exec::query(session, &version, &query, dataset, scope, wanted))
    {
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
