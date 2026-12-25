//! The commands of the `ebo-db` program. `lang/database.ebo` reads the
//! arguments and says what to do; this is its host.
use crate::{
    R, disk,
    engine::{self, Code, Engine},
    exec,
    load::{self, Delta, Loader},
    reason, server,
    values::{field, flag, list, number, optional, text, word, words},
    why,
};
use ebo_runtime::{
    lang::{Host, Tool},
    memory::{self, Allowance},
    program::Value,
};
use sparesults::QueryResultsFormat;
use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

/// A database that this program only reads.
fn reading(code: &Code, dir: &Path) -> R<Engine> {
    Engine::open(code, dir, false, 1)
}

/// What `--timeout` and `--query-memory` allow each query.
fn allowance(value: &Value) -> R<Allowance> {
    let seconds = optional(value, "timeout")?.map(number).transpose()?;
    let bytes = optional(value, "memory")?.map(word).transpose()?;
    Ok(Allowance {
        time: seconds
            .map(|s| u64::try_from(s).map(Duration::from_secs))
            .transpose()?,
        bytes: bytes.map(memory::size).transpose()?,
    })
}

/// Where a command finds the database and the database's program.
fn place(value: &Value) -> R<(Code, &Path)> {
    let program = optional(value, "program")?.map(word).transpose()?;
    let code = Code(program.map(PathBuf::from));
    Ok((code, Path::new(word(field(value, "dir")?)?)))
}

fn summary(engine: &Engine) -> R<Value> {
    Ok(text(server::summary(engine)?.to_string()))
}

struct Command;

impl Command {
    fn run(&mut self, primitive: &str, value: &Value) -> R<Value> {
        Ok(match primitive {
            "write" => {
                let mut out = std::io::stdout().lock();
                out.write_all(word(value)?.as_bytes())?;
                out.flush()?;
                Value::Null
            }
            "input" => {
                let mut read = String::new();
                std::io::stdin().read_to_string(&mut read)?;
                text(read)
            }
            "read" => text(std::fs::read_to_string(word(value)?)?),
            "import" => import(value)?,
            "query" => query(value)?,
            "serve" => {
                let (code, dir) = place(value)?;
                let workers = match optional(value, "workers")? {
                    Some(n) => usize::try_from(number(n)?)?,
                    None => std::thread::available_parallelism()?.get().min(4),
                };
                let log_limit = optional(value, "logLimit")?.map(number).transpose()?;
                server::serve(
                    &code,
                    dir,
                    server::Options {
                        port: u16::try_from(number(field(value, "port")?)?)?,
                        workers: workers.max(1),
                        writable: flag(value, "writable")?,
                        log_limit: log_limit.unwrap_or(engine::LOG_LIMIT),
                        union: flag(value, "union")?,
                        allowance: allowance(value)?,
                    },
                )?;
                Value::Null
            }
            "summary" => {
                let (code, dir) = place(value)?;
                summary(&reading(&code, dir)?)?
            }
            "verify" => Value::Integer(disk::verify(Path::new(word(value)?))? as i64),
            "audit" => {
                let (code, dir) = place(value)?;
                audit(&code, dir)?
            }
            "compact" => {
                let (code, dir) = place(value)?;
                compact(&code, dir)?
            }
            "why" => {
                let (code, dir) = place(value)?;
                let engine = reading(&code, dir)?;
                let graph = optional(value, "into")?.map(word).transpose()?;
                text(why::explain(&engine, graph, word(field(value, "fact")?)?)?)
            }
            "setReasoning" => set_reasoning(value)?,
            _ => return Err(format!("unknown primitive {primitive}").into()),
        })
    }
}

impl Host for Command {
    fn perform(&mut self, primitive: &str, value: Value) -> Result<Value, String> {
        self.run(primitive, &value).map_err(|e| e.to_string())
    }
}

fn query(value: &Value) -> R<Value> {
    let (code, dir) = place(value)?;
    let wanted = exec::Wanted {
        rows: QueryResultsFormat::from_extension(word(field(value, "format")?)?)
            .ok_or("unknown format")?,
        ..Default::default()
    };
    let query = exec::parse(word(field(value, "text")?)?, None)?;
    let engine = reading(&code, dir)?;
    let version = engine.version();
    let scope = exec::Scope {
        union: flag(value, "union")?,
        stated: flag(value, "stated")?,
    };
    let allowance = allowance(value)?;
    let start = Instant::now();
    let (_, bytes) = engine.run(move |session| {
        exec::query_within(allowance, session, &version, &query, None, scope, wanted)
    })?;
    let took = start.elapsed();
    let mut out = std::io::stdout().lock();
    out.write_all(&bytes)?;
    out.flush()?;
    eprintln!("{:.1} ms", took.as_secs_f64() * 1000.0);
    Ok(Value::Null)
}

fn import(value: &Value) -> R<Value> {
    let (code, dir) = place(value)?;
    let files = words(field(value, "files")?)?;
    let start = Instant::now();
    let graph = optional(value, "into")?
        .map(|g| R::Ok(oxrdf::NamedNode::new(word(g)?)?))
        .transpose()?;
    let keep = flag(value, "keep")?;
    let mut read = start.elapsed();
    let engine = engine::import(&code, dir, keep, |data| {
        let mut loader = Loader::new(data);
        for file in &files {
            loader.read_file(Path::new(file), graph.as_ref())?;
        }
        read = start.elapsed();
        eprintln!("read {} quads in {:.1} s", loader.len(), read.as_secs_f64());
        loader.finish()
    })?;
    eprintln!(
        "indexed and saved in {:.1} s",
        (start.elapsed() - read).as_secs_f64()
    );
    summary(&engine)
}

/// Compare the derived quads with what deriving them all again gives. The
/// answer counts those kept, missing and extra, or is null if nothing derives.
fn audit(code: &Code, dir: &Path) -> R<Value> {
    let engine = reading(code, dir)?;
    let Some(config) = engine.reasoning() else {
        return Ok(Value::Null);
    };
    let version = engine.version();
    let counts = engine.run(move |session| session.audit(&version, &config))?;
    Ok(list(counts.into_iter().map(|n| Value::Integer(n as i64))))
}

/// Choose what a database derives, and derive it.
fn set_reasoning(value: &Value) -> R<Value> {
    let (code, dir) = place(value)?;
    let limit = optional(value, "limit")?.map(number).transpose()?;
    let config = match optional(value, "profile")? {
        None => None,
        Some(profile) => Some(reason::Config::new(
            word(profile)?,
            words(field(value, "shared")?)?,
            limit.map_or(Ok(reason::LIMIT), TryInto::try_into)?,
        )?),
    };
    if !dir.join("CURRENT").exists() {
        return Err(format!("no database in {}", dir.display()).into());
    }
    let start = Instant::now();
    let engine = Engine::open(&code, dir, true, 1)?;
    engine.set_reasoning(config)?;
    eprintln!(
        "derived and saved in {:.1} s",
        start.elapsed().as_secs_f64()
    );
    summary(&engine)
}

/// Write a database again without the terms that no quad uses any more. This
/// is the only step that gives terms new numbers. It also converts the one
/// older format.
fn compact(code: &Code, dir: &Path) -> R<Value> {
    let old = dir.join(load::OLD_FILE).exists() && !dir.join("CURRENT").exists();
    if !old && !dir.join("CURRENT").exists() {
        return Err(format!("no database in {}", dir.display()).into());
    }
    // Held until it is written again, so that no commit is lost in between.
    let held = engine::exclusive(dir)?;
    let delta: Delta = if old {
        load::converted(dir)?
    } else {
        let engine = reading(code, dir)?;
        let version = engine.version();
        load::compacted(&engine.run(move |session| session.joined(&version))?)?
    };
    let engine = engine::import_holding(code, dir, held, false, |_| Ok(delta))?;
    summary(&engine)
}

/// What the `ebo-db` program does with its arguments.
pub fn main() -> Result<(), String> {
    let args = list(std::env::args().skip(1).map(text));
    Tool::named("database").run("start", vec![args], &mut Command)?;
    Ok(())
}
