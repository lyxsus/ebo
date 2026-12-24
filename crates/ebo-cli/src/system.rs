//! What the operating system does for the commands written in Ebo. Each
//! primitive does one thing and decides nothing.
use crate::app::{Result, decode, encode, link};
use ebo_modules::Program;
use ebo_runtime::{
    lang::{Host, Tool},
    program::{Value, offline_call},
};
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::Path,
    sync::atomic::{AtomicUsize, Ordering},
    time::Duration,
};
use tiny_http::{Header, Request, Response, Server};

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

#[derive(Default)]
struct System {
    /// The program that `call` runs functions of.
    program: Option<Program>,
    locks: Vec<File>,
    server: Option<Server>,
    /// The request that waits for its response.
    request: Option<Request>,
}

fn text(value: impl Into<String>) -> Value {
    Value::String(value.into().into())
}

fn list(items: impl Iterator<Item = Value>) -> Value {
    Value::List(items.collect::<Vec<_>>().into())
}

fn record<const N: usize>(fields: [(&str, Value); N]) -> Value {
    Value::Record(fields.into_iter().map(|(k, v)| (k.to_owned(), v)).collect())
}

fn field<'a>(value: &'a Value, name: &str) -> Result<&'a Value> {
    match value {
        Value::Record(fields) => fields.get(name),
        _ => None,
    }
    .ok_or_else(|| format!("missing {name}"))
}

fn word(value: &Value) -> Result<&str> {
    match value {
        Value::String(text) => Ok(text.as_str()),
        _ => Err("expected a text".into()),
    }
}

fn size(value: &Value) -> Result<usize> {
    match value {
        Value::Integer(n) => usize::try_from(*n).map_err(err),
        _ => Err("expected a size".into()),
    }
}

fn items(value: &Value) -> Result<&[Value]> {
    match value {
        Value::List(items) => Ok(items),
        _ => Err("expected a list".into()),
    }
}

/// Create a file that is complete from the start, or fail if it exists.
fn publish(path: &Path, text: &str) -> Result<()> {
    let folder = path.parent().filter(|p| !p.as_os_str().is_empty());
    let folder = folder.unwrap_or(Path::new("."));
    let mut file = tempfile::NamedTempFile::new_in(folder).map_err(err)?;
    file.write_all(text.as_bytes()).map_err(err)?;
    file.as_file().sync_all().map_err(err)?;
    file.persist_noclobber(path).map_err(err)?;
    #[cfg(unix)]
    File::open(folder).and_then(|f| f.sync_all()).map_err(err)?;
    Ok(())
}

/// Do each job in a copy of the tool on one of several threads. The answers
/// have the order of the jobs.
fn spread(file: &str, workers: usize, jobs: Vec<String>) -> Result<Value> {
    let next = AtomicUsize::new(0);
    let work = || -> Result<Vec<(usize, String)>> {
        let mut system = System {
            program: Some(link(file)?),
            ..System::default()
        };
        let tool = Tool::actors();
        let mut done = vec![];
        loop {
            let at = next.fetch_add(1, Ordering::Relaxed);
            let Some(job) = jobs.get(at) else {
                return Ok(done);
            };
            let answer = tool.run("work", vec![text(job.as_str())], &mut system)?;
            done.push((at, word(&answer)?.to_owned()));
        }
    };
    let mut done = std::thread::scope(|scope| -> Result<Vec<_>> {
        let workers: Vec<_> = (0..workers)
            .map(|_| {
                let thread = std::thread::Builder::new().stack_size(32 << 20);
                thread.spawn_scoped(scope, work).map_err(err)
            })
            .collect::<Result<_>>()?;
        let mut done = vec![];
        for worker in workers {
            done.extend(worker.join().map_err(|_| "worker failed")??);
        }
        Ok(done)
    })?;
    done.sort();
    Ok(list(done.into_iter().map(|(_, answer)| text(answer))))
}

impl Host for System {
    fn perform(&mut self, primitive: &str, value: Value) -> Result<Value> {
        match primitive {
            "usage" => return Err(crate::USAGE.into()),
            "read" => return Ok(text(fs::read_to_string(word(&value)?).map_err(err)?)),
            "list" => {
                let mut names = vec![];
                for item in fs::read_dir(word(&value)?).map_err(err)? {
                    names.push(
                        item.map_err(err)?
                            .file_name()
                            .to_string_lossy()
                            .into_owned(),
                    );
                }
                names.sort();
                return Ok(list(names.into_iter().map(text)));
            }
            "exists" => {
                return Ok(Value::Bool(
                    Path::new(word(&value)?).try_exists().map_err(err)?,
                ));
            }
            "makeFolder" => fs::create_dir_all(word(&value)?).map_err(err)?,
            "mark" => File::create_new(word(&value)?)
                .and_then(|f| f.sync_all())
                .map_err(err)?,
            "publish" => publish(
                Path::new(word(field(&value, "path")?)?),
                word(field(&value, "text")?)?,
            )?,
            // The lock lasts as long as the process.
            "lock" => {
                let mut options = File::options();
                let options = options.create(true).truncate(false).write(true);
                let file = options.open(word(&value)?).map_err(err)?;
                let free = file.try_lock().is_ok();
                self.locks.push(file);
                return Ok(Value::Bool(free));
            }
            "print" => {
                let mut out = std::io::stdout().lock();
                writeln!(out, "{}", word(&value)?).map_err(err)?;
                out.flush().map_err(err)?;
            }
            "warn" => eprintln!("{}", word(&value)?),
            "sleep" => std::thread::sleep(Duration::from_millis(size(&value)? as u64)),
            "link" => {
                let program = link(word(&value)?)?;
                let digests = list(program.modules().iter().map(|m| text(m.digest.clone())));
                self.program = Some(program);
                return Ok(digests);
            }
            "call" => {
                let program = self.program.as_ref().ok_or("no program is linked")?;
                let arguments = items(field(&value, "arguments")?)?
                    .iter()
                    .map(|v| decode(encode(v.clone())?))
                    .collect::<Result<_>>()?;
                let answer = offline_call(program, word(field(&value, "function")?)?, arguments)
                    .map_err(err)?;
                // Only what JSON can hold leaves the program.
                encode(answer.clone())?;
                return Ok(answer);
            }
            "spread" => {
                let jobs = items(field(&value, "jobs")?)?;
                let jobs = jobs.iter().map(|j| Ok(word(j)?.to_owned()));
                return spread(
                    word(field(&value, "program")?)?,
                    size(field(&value, "workers")?)?,
                    jobs.collect::<Result<_>>()?,
                );
            }
            "listen" => {
                let port = word(&value)?.parse::<u16>().map_err(err)?;
                let server = Server::http(("127.0.0.1", port)).map_err(err)?;
                let address = server.server_addr().to_string();
                self.server = Some(server);
                return Ok(text(address));
            }
            "accept" => {
                let server = self.server.as_ref().ok_or("nothing listens")?;
                let request = server.recv().map_err(err)?;
                let headers = list(request.headers().iter().map(|h| {
                    record([
                        ("name", text(h.field.as_str().as_str().to_ascii_lowercase())),
                        ("value", text(h.value.as_str())),
                    ])
                }));
                let answer = record([
                    ("method", text(request.method().as_str())),
                    ("url", text(request.url())),
                    ("headers", headers),
                ]);
                self.request = Some(request);
                return Ok(answer);
            }
            // The text of the request, if it has at most this many bytes.
            "body" => {
                let limit = size(&value)?;
                let request = self.request.as_mut().ok_or("no request is open")?;
                let mut body = String::new();
                let read = request
                    .as_reader()
                    .take(limit as u64 + 1)
                    .read_to_string(&mut body);
                if read.map_or(true, |n| n > limit) {
                    return Err("invalid or oversized body".into());
                }
                return Ok(text(body));
            }
            "respond" => {
                let request = self.request.take().ok_or("no request is open")?;
                let status = size(field(&value, "status")?)? as u16;
                let json = Header::from_bytes("Content-Type", "application/json").unwrap();
                let response = Response::from_string(word(field(&value, "body")?)?);
                request
                    .respond(response.with_status_code(status).with_header(json))
                    .map_err(err)?;
            }
            _ => return Err(format!("unknown primitive {primitive}")),
        }
        Ok(Value::Null)
    }
}

fn texts(args: &[String]) -> Value {
    list(args.iter().map(|a| text(a.as_str())))
}

pub fn state(args: &[String], serve: bool, multi: bool) -> Result<bool> {
    let arguments = vec![texts(args), Value::Bool(serve), Value::Bool(multi)];
    Tool::state().run("start", arguments, &mut System::default())?;
    Ok(true)
}

pub fn subscribe(args: &[String]) -> Result<bool> {
    Tool::state().run("subscribe", vec![texts(args)], &mut System::default())?;
    Ok(true)
}

pub fn actors(args: &[String]) -> Result<bool> {
    if args.len() != 4 {
        return Err(crate::USAGE.into());
    }
    let arguments = args.iter().map(|a| text(a.as_str())).collect();
    Tool::actors().run("start", arguments, &mut System::default())?;
    Ok(true)
}
