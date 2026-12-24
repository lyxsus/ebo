//! `ebo-db`: a SPARQL server whose database is written in Ebo. The Ebo source
//! is in `integration/database`; its README says what this host does.
mod data;
mod disk;
mod engine;
mod exec;
mod load;
mod plan;
mod reason;
mod server;
mod sparql;
mod why;

use disk::Disk;
use engine::{Code, Engine};
use load::{Delta, Loader};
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
  ebo-db query  DIR [--format tsv|json|csv|xml] [--union-default-graph] [--no-inference] FILE|-
  ebo-db serve  DIR [--port 7878] [--workers N] [--writable] [--log-limit BYTES] [--union-default-graph]
  ebo-db info   DIR
  ebo-db check  DIR [--inference]
  ebo-db compact DIR
  ebo-db why    DIR [--graph IRI] 'SUBJECT PREDICATE OBJECT'
  ebo-db reason DIR --profile rdfs|owl-rl|none [--shared IRI|default]... [--limit N]
Each command also takes --program DIR to run edited Ebo sources.";

struct Args {
    plain: Vec<String>,
    values: std::collections::HashMap<String, String>,
    flags: std::collections::HashSet<String>,
    /// The values of `--shared`, which may be given many times.
    shared: Vec<String>,
}
impl Args {
    fn parse(args: impl Iterator<Item = String>) -> R<Self> {
        let mut out = Self {
            plain: vec![],
            values: Default::default(),
            flags: Default::default(),
            shared: vec![],
        };
        let mut args = args;
        while let Some(a) = args.next() {
            match a.as_str() {
                "--graph" | "--format" | "--port" | "--workers" | "--program" | "--log-limit"
                | "--profile" | "--limit" => {
                    let value = args.next().ok_or_else(|| format!("{a} needs a value"))?;
                    out.values.insert(a, value);
                }
                "--shared" => {
                    let value = args.next().ok_or_else(|| format!("{a} needs a value"))?;
                    out.shared.push(value);
                }
                "--replace"
                | "--writable"
                | "--union-default-graph"
                | "--no-inference"
                | "--inference" => {
                    out.flags.insert(a);
                }
                a if a.starts_with("--") => return Err(format!("unknown option {a}").into()),
                _ => out.plain.push(a),
            }
        }
        Ok(out)
    }
}

/// A database that this program only reads.
fn reading(code: &Code, dir: &Path) -> R<Engine> {
    let opened = disk::open(dir)?.ok_or_else(|| format!("no database in {}", dir.display()))?;
    Engine::start(code, dir.to_owned(), opened, None, 1)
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
            let query = exec::parse(&text, None)?;
            let engine = reading(&code, dir)?;
            let version = engine.version();
            let scope = exec::Scope {
                union,
                stated: args.flags.contains("--no-inference"),
            };
            let start = Instant::now();
            let (_, bytes) = engine
                .run(move |session| exec::query(session, &version, &query, None, scope, wanted))?;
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
            let log_limit = args
                .values
                .get("--log-limit")
                .map(|n| n.parse())
                .transpose()?;
            server::serve(
                &code,
                dir,
                server::Options {
                    port,
                    workers: workers.max(1),
                    writable: args.flags.contains("--writable"),
                    log_limit: log_limit.unwrap_or(engine::LOG_LIMIT),
                    union,
                },
            )
        }
        "info" if files.is_empty() => {
            println!("{}", server::summary(&reading(&code, dir)?)?);
            Ok(())
        }
        "check" if files.is_empty() => {
            println!("{} files are intact", disk::verify(dir)?);
            if args.flags.contains("--inference") {
                audit(&code, dir)?;
            }
            Ok(())
        }
        "compact" if files.is_empty() => compact(&code, dir),
        "why" if files.len() == 1 => {
            let engine = reading(&code, dir)?;
            let graph = args.values.get("--graph").map(String::as_str);
            print!("{}", why::explain(&engine, graph, &files[0])?);
            Ok(())
        }
        "reason" if files.is_empty() => set_reasoning(&args, &code, dir),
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
    let (disk, opened) = Disk::claim(dir, !args.flags.contains("--replace"))?;
    let engine = Engine::start(code, dir.to_owned(), opened, Some(disk), 1)?;
    let mut loader = Loader::new(&engine.version().data);
    for file in files {
        loader.read_file(Path::new(file), graph.as_ref())?;
    }
    let read = start.elapsed();
    eprintln!("read {} quads in {:.1} s", loader.len(), read.as_secs_f64());
    engine.import(loader.finish()?)?;
    eprintln!(
        "indexed and saved in {:.1} s",
        (start.elapsed() - read).as_secs_f64()
    );
    println!("{}", server::summary(&engine)?);
    Ok(())
}

/// Compare the derived quads with what deriving them all again gives.
fn audit(code: &Code, dir: &Path) -> R<()> {
    let engine = reading(code, dir)?;
    let Some(config) = engine.reasoning.clone() else {
        println!("the database derives nothing");
        return Ok(());
    };
    let version = engine.version();
    let [kept, missing, extra] = engine.run(move |session| session.audit(&version, &config))?;
    if missing > 0 || extra > 0 {
        return Err(format!(
            "of {kept} derived quads {extra} do not follow, and {missing} are missing"
        )
        .into());
    }
    println!("{kept} derived quads are what the stated ones call for");
    Ok(())
}

/// Choose what a database derives, and derive it.
fn set_reasoning(args: &Args, code: &Code, dir: &Path) -> R<()> {
    let profile = args.values.get("--profile").ok_or(USAGE)?;
    let limit = args.values.get("--limit").map(|n| n.parse()).transpose()?;
    let config = match profile.as_str() {
        "none" => None,
        profile => Some(reason::Config::new(
            profile,
            args.shared.clone(),
            limit.unwrap_or(reason::LIMIT),
        )?),
    };
    if !dir.join("CURRENT").exists() {
        return Err(format!("no database in {}", dir.display()).into());
    }
    let start = Instant::now();
    let (disk, opened) = Disk::claim(dir, true)?;
    let mut engine = Engine::start(code, dir.to_owned(), opened, Some(disk), 1)?;
    engine.set_reasoning(config)?;
    eprintln!(
        "derived and saved in {:.1} s",
        start.elapsed().as_secs_f64()
    );
    println!("{}", server::summary(&engine)?);
    Ok(())
}

/// Write a database again without the terms that no quad uses any more. This
/// is the only step that gives terms new numbers. It also converts the one
/// older format.
fn compact(code: &Code, dir: &Path) -> R<()> {
    let old = dir.join(load::OLD_FILE).exists() && !dir.join("CURRENT").exists();
    let delta: Delta = if old {
        load::converted(dir)?
    } else {
        // Holds the lock until everything is read.
        let (_disk, opened) = Disk::claim(dir, true)?;
        let engine = Engine::start(code, dir.to_owned(), opened, None, 1)?;
        let version = engine.version();
        load::compacted(&engine.run(move |session| session.joined(&version))?)?
    };
    let (disk, opened) = Disk::claim(dir, false)?;
    let engine = Engine::start(code, dir.to_owned(), opened, Some(disk), 1)?;
    engine.import(delta)?;
    println!("{}", server::summary(&engine)?);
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
