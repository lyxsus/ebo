//! `ebo-db`: a SPARQL server whose database is written in Ebo. The Ebo source
//! is in `integration/database`; its README says what this host does.
mod data;
mod engine;
mod exec;
mod plan;
mod server;

use data::{Data, Loader};
use engine::{Code, Engine};
use sparesults::QueryResultsFormat;
use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
    time::Instant,
};

pub type R<T> = Result<T, Box<dyn std::error::Error>>;

#[global_allocator]
static MEMORY: ebo_runtime::memory::Counted = ebo_runtime::memory::Counted;

const USAGE: &str = "usage:
  ebo-db import DIR [--graph IRI] [--replace] FILE...
  ebo-db query  DIR [--format tsv|json|csv|xml] [--union-default-graph] FILE|-
  ebo-db serve  DIR [--port 7878] [--workers N] [--writable] [--union-default-graph]
  ebo-db info   DIR
Each command also takes --program DIR to run edited Ebo sources.";

struct Args {
    plain: Vec<String>,
    values: std::collections::HashMap<String, String>,
    flags: std::collections::HashSet<String>,
}
impl Args {
    fn parse(args: impl Iterator<Item = String>) -> R<Self> {
        let mut out = Self {
            plain: vec![],
            values: Default::default(),
            flags: Default::default(),
        };
        let mut args = args;
        while let Some(a) = args.next() {
            match a.as_str() {
                "--graph" | "--format" | "--port" | "--workers" | "--program" => {
                    let value = args.next().ok_or_else(|| format!("{a} needs a value"))?;
                    out.values.insert(a, value);
                }
                "--replace" | "--writable" | "--union-default-graph" => {
                    out.flags.insert(a);
                }
                a if a.starts_with("--") => return Err(format!("unknown option {a}").into()),
                _ => out.plain.push(a),
            }
        }
        Ok(out)
    }
}

fn opened(dir: &Path) -> R<Data> {
    Data::open(dir)?.ok_or_else(|| format!("no database in {}", dir.display()).into())
}

fn command() -> R<()> {
    let args = Args::parse(std::env::args().skip(1))?;
    let code = Code(args.values.get("--program").map(PathBuf::from));
    let union = args.flags.contains("--union-default-graph");
    let [op, dir, files @ ..] = args.plain.as_slice() else {
        return Err(USAGE.into());
    };
    let dir = Path::new(dir);
    match op.as_str() {
        "import" if !files.is_empty() => import(&args, &code, dir, files),
        "query" if files.len() == 1 => {
            let text = if files[0] == "-" {
                let mut text = String::new();
                std::io::stdin().read_to_string(&mut text)?;
                text
            } else {
                std::fs::read_to_string(&files[0])?
            };
            let format = args.values.get("--format").map_or("tsv", String::as_str);
            let wanted = exec::Wanted {
                rows: QueryResultsFormat::from_extension(match format {
                    "json" => "srj",
                    "xml" => "srx",
                    other => other,
                })
                .ok_or("unknown format")?,
                ..Default::default()
            };
            let query = exec::parse(&text)?;
            let engine = Engine::start(&code, opened(dir)?, 1)?;
            let version = engine.version();
            let start = Instant::now();
            let (_, bytes) = engine.run(move |session| {
                exec::query(session, &version, &query, None, union, wanted)
                    .map_err(|e| e.to_string())
            })?;
            let took = start.elapsed();
            let mut out = std::io::stdout().lock();
            out.write_all(&bytes)?;
            out.flush()?;
            eprintln!("{:.1} ms", took.as_secs_f64() * 1000.0);
            Ok(())
        }
        "serve" if files.is_empty() => {
            let port = args.values.get("--port").map_or(Ok(7878), |p| p.parse())?;
            let workers = match args.values.get("--workers") {
                Some(n) => n.parse()?,
                None => std::thread::available_parallelism()?.get().min(4),
            };
            server::serve(
                &code,
                dir,
                server::Options {
                    port,
                    workers: workers.max(1),
                    writable: args.flags.contains("--writable"),
                    union,
                },
            )
        }
        "info" if files.is_empty() => {
            println!("{}", opened(dir)?.summary());
            Ok(())
        }
        _ => Err(USAGE.into()),
    }
}

fn import(args: &Args, code: &Code, dir: &Path, files: &[String]) -> R<()> {
    let start = Instant::now();
    let graph = args
        .values
        .get("--graph")
        .map(|g| oxrdf::NamedNode::new(g.as_str()))
        .transpose()?;
    let old = if args.flags.contains("--replace") {
        None
    } else {
        Data::open(dir)?
    };
    let mut loader = old
        .as_ref()
        .map(Loader::from_data)
        .transpose()?
        .unwrap_or_default();
    for file in files {
        loader.read_file(Path::new(file), graph.as_ref())?;
    }
    let read = start.elapsed();
    eprintln!("read {} quads in {:.1} s", loader.len(), read.as_secs_f64());
    let engine = Engine::start(code, Data::default(), 1)?;
    let data = engine.run(move |session| session.build(loader).map_err(|e| e.to_string()))?;
    let built = start.elapsed();
    data.save(dir)?;
    eprintln!(
        "indexed in {:.1} s, saved in {:.1} s",
        (built - read).as_secs_f64(),
        (start.elapsed() - built).as_secs_f64()
    );
    println!("{}", data.summary());
    Ok(())
}

fn main() {
    if let Err(e) = ebo_runtime::memory::configure(None)
        .map_err(Into::into)
        .and_then(|()| command())
    {
        eprintln!("ebo-db: {e}");
        std::process::exit(1);
    }
}
