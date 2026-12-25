//! The server's side of the SPARQL protocol: sockets, threads and the engine.
//! `handle` of `lang/database.ebo` says what each request gets.
use crate::sparql::{Query, algebra::QueryDataset};
use crate::{
    R,
    disk::Disk,
    engine::{Code, Engine},
    exec,
    values::{field, flag, list, record, text, word, words},
};
use ebo_runtime::{
    lang::{Host, Tool},
    memory::Allowance,
    program::Value,
};
use oxrdfio::RdfFormat;
use sparesults::QueryResultsFormat;
use std::{
    io::Read,
    path::Path,
    sync::{Arc, mpsc::Sender},
    time::Instant,
};
use tiny_http::{Header, Request, Response, Server};

pub struct Options {
    pub port: u16,
    pub workers: usize,
    pub writable: bool,
    /// Move commits from the log into files once it has this many bytes.
    pub log_limit: u64,
    pub union: bool,
    /// What each query may use.
    pub allowance: Allowance,
}

const LIMIT: u64 = 16 << 20;

pub fn serve(code: &Code, dir: &Path, options: Options) -> R<()> {
    if options.writable {
        Disk::create(dir)?;
    }
    let engine = Engine::open(code, dir, options.writable, options.workers)?;
    let engine = Arc::new(engine);
    // A server that only reads still merges what others commit, in memory.
    let upkeep = engine.upkeep(code, options.log_limit)?;
    let _ = upkeep.send(());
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
            // The program of a request may recurse deeper than a thread's
            // usual stack.
            std::thread::Builder::new()
                .stack_size(16 << 20)
                .spawn(move || {
                    let tool = Tool::named("database");
                    while let Ok(request) = server.recv() {
                        handle(request, &tool, &engine, &upkeep, &options, address.port());
                    }
                })
        })
        .collect::<Result<_, _>>()?;
    for t in threads {
        let _ = t.join();
    }
    Ok(())
}

pub fn summary(engine: &Engine) -> R<serde_json::Value> {
    let version = engine.version();
    engine.run(move |session| session.summary(&version))
}

/// One request while the program decides about it.
struct Exchange<'a> {
    request: &'a mut Request,
    engine: &'a Engine,
    upkeep: &'a Sender<()>,
    options: &'a Options,
    base: Option<String>,
    query: Option<Query>,
    dataset: Option<QueryDataset>,
    /// What answers a query.
    body: Vec<u8>,
}

impl Exchange<'_> {
    fn run(&mut self, primitive: &str, value: &Value) -> R<Value> {
        Ok(match primitive {
            // Other programs may have committed since the last request.
            "refresh" => {
                if self.engine.refresh()? {
                    let _ = self.upkeep.send(());
                }
                Value::Null
            }
            "served" => text(summary(self.engine)?.to_string()),
            "form" => list(
                url::form_urlencoded::parse(word(value)?.as_bytes())
                    .map(|(k, v)| list([text(k), text(v)].into_iter())),
            ),
            // Null for a body that is too long or not UTF-8.
            "body" => {
                let mut body = String::new();
                let read = self
                    .request
                    .as_reader()
                    .take(LIMIT + 1)
                    .read_to_string(&mut body);
                if read.is_err() || body.len() as u64 > LIMIT {
                    Value::Null
                } else {
                    text(body)
                }
            }
            "prepare" => {
                let base = word(field(value, "base")?)?;
                self.query = Some(exec::parse(word(field(value, "text")?)?, Some(base))?);
                self.base = Some(base.to_owned());
                Value::Null
            }
            "dataset" => {
                self.dataset = dataset(
                    &words(field(value, "default")?)?,
                    &words(field(value, "named")?)?,
                )?;
                Value::Null
            }
            "update" => {
                let chosen = dataset(
                    &words(field(value, "default")?)?,
                    &words(field(value, "named")?)?,
                )?;
                exec::update(
                    self.engine,
                    word(field(value, "text")?)?,
                    Some(word(field(value, "base")?)?),
                    chosen,
                    self.options.union,
                )?;
                let _ = self.upkeep.send(());
                Value::Null
            }
            "answer" => {
                let wanted = wanted(
                    &words(field(value, "rows")?)?,
                    &words(field(value, "graphs")?)?,
                );
                let query = self.query.take().ok_or("no query")?;
                let dataset = self.dataset.take();
                let scope = exec::Scope {
                    union: self.options.union,
                    stated: flag(value, "stated")?,
                };
                let version = self.engine.version();
                let allowance = self.options.allowance;
                let (media, body) = self.engine.run(move |session| {
                    exec::query_within(
                        allowance, session, &version, &query, dataset, scope, wanted,
                    )
                })?;
                self.body = body;
                record([("media", text(media)), ("body", Value::Null)])
            }
            _ => return Err(format!("unknown primitive {primitive}").into()),
        })
    }
}

impl Host for Exchange<'_> {
    fn perform(&mut self, primitive: &str, value: Value) -> Result<Value, String> {
        self.run(primitive, &value).map_err(|e| e.to_string())
    }
}

/// The first type of each kind that can be written.
fn wanted(rows: &[String], graphs: &[String]) -> exec::Wanted {
    let mut wanted = exec::Wanted::default();
    if let Some(f) = rows
        .iter()
        .find_map(|t| QueryResultsFormat::from_media_type(t))
    {
        wanted.rows = f;
    }
    if let Some(f) = graphs.iter().find_map(|t| RdfFormat::from_media_type(t)) {
        wanted.graph = f;
    }
    wanted
}

fn header<'a>(request: &'a Request, name: &'static str) -> Option<&'a str> {
    request
        .headers()
        .iter()
        .find(|h| h.field.equiv(name))
        .map(|h| h.value.as_str())
}

struct Reply {
    status: u16,
    media: String,
    body: Vec<u8>,
}

fn respond(
    request: &mut Request,
    tool: &Tool,
    engine: &Engine,
    upkeep: &Sender<()>,
    options: &Options,
    port: u16,
) -> R<Reply> {
    let said = |name| header(request, name).map_or(Value::Null, text);
    let asked = record([
        ("method", text(request.method().to_string())),
        ("url", text(request.url())),
        ("host", said("Host")),
        ("content", said("Content-Type")),
        ("accept", said("Accept")),
        ("origin", Value::Bool(header(request, "Origin").is_some())),
    ]);
    let chosen = record([
        ("port", Value::Integer(port.into())),
        ("writable", Value::Bool(options.writable)),
    ]);
    let mut exchange = Exchange {
        request,
        engine,
        upkeep,
        options,
        base: None,
        query: None,
        dataset: None,
        body: vec![],
    };
    let reply = tool.run("handle", vec![asked, chosen], &mut exchange)?;
    Ok(Reply {
        status: u16::try_from(crate::values::number(field(&reply, "status")?)?)?,
        media: word(field(&reply, "media")?)?.to_owned(),
        body: match field(&reply, "body")? {
            Value::Null => exchange.body,
            body => word(body)?.as_bytes().to_vec(),
        },
    })
}

fn handle(
    mut request: Request,
    tool: &Tool,
    engine: &Engine,
    upkeep: &Sender<()>,
    options: &Options,
    port: u16,
) {
    let start = Instant::now();
    let reply = respond(&mut request, tool, engine, upkeep, options, port).unwrap_or_else(|e| {
        eprintln!("ebo-db: {e}");
        Reply {
            status: 500,
            media: "text/plain; charset=utf-8".into(),
            body: format!("{e}\n").into_bytes(),
        }
    });
    eprintln!(
        "{} {} {} bytes {:.1} ms",
        request.method(),
        reply.status,
        reply.body.len(),
        start.elapsed().as_secs_f64() * 1000.0
    );
    let response = Response::from_data(reply.body).with_status_code(reply.status);
    let response = match Header::from_bytes("Content-Type", reply.media.as_bytes()) {
        Ok(h) => response.with_header(h),
        Err(()) => response,
    };
    let _ = request.respond(response);
}

/// The dataset that protocol parameters choose, which replaces the query's own.
fn dataset(default: &[String], named: &[String]) -> R<Option<QueryDataset>> {
    let graphs = |names: &[String]| {
        names
            .iter()
            .map(|v| oxrdf::NamedNode::new(v.as_str()))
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
