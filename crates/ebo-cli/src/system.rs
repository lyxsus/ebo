//! What the operating system does for the commands written in Ebo. Each
//! primitive does one thing and decides nothing.
use crate::app::{Result, decode, encode, link};
use ebo_modules::Program;
use ebo_runtime::{
    lang::{Host, Tool},
    program::{Value, offline_call},
};
use redb::{Database, ReadableDatabase, ReadableTable, TableDefinition, TableError};
use std::{
    collections::HashMap,
    fs::{self, File},
    io::{BufRead, BufReader, Read, Write},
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
    /// The programs that `call` runs functions of.
    programs: HashMap<String, Program>,
    log: Option<Database>,
    /// Files that are read line by line, and one that is written so.
    lines: HashMap<String, BufReader<File>>,
    record: Option<File>,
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

const LOG: TableDefinition<u64, &str> = TableDefinition::new("ebo.process.1");

/// Add rows to the log, all or none.
fn append(log: &Database, rows: &[Value]) -> Result<()> {
    let change = log.begin_write().map_err(err)?;
    {
        let mut table = change.open_table(LOG).map_err(err)?;
        for row in rows {
            let key = size(field(row, "key")?)? as u64;
            table.insert(key, word(field(row, "text")?)?).map_err(err)?;
        }
    }
    change.commit().map_err(err)
}

fn rows(log: &Database) -> Result<Value> {
    let read = log.begin_read().map_err(err)?;
    let table = match read.open_table(LOG) {
        Err(TableError::TableDoesNotExist(_)) => return Ok(list([].into_iter())),
        table => table.map_err(err)?,
    };
    let mut rows = vec![];
    for row in table.iter().map_err(err)? {
        let (key, line) = row.map_err(err)?;
        let key = i64::try_from(key.value()).map_err(err)?;
        rows.push(record([
            ("key", Value::Integer(key)),
            ("text", text(line.value())),
        ]));
    }
    Ok(list(rows.into_iter()))
}

/// Create a log with these rows, or fail if the file exists.
fn copy_log(path: &Path, rows: &[Value]) -> Result<()> {
    let folder = path.parent().filter(|p| !p.as_os_str().is_empty());
    let folder = folder.unwrap_or(Path::new("."));
    let file = tempfile::NamedTempFile::new_in(folder).map_err(err)?;
    append(&Database::create(file.path()).map_err(err)?, rows)?;
    file.persist_noclobber(path).map_err(err)?;
    Ok(())
}

/// The next line of an input with its end, or null after the last one. A line
/// with more bytes than the limit is not whole.
fn line(input: &mut impl BufRead, limit: Option<usize>) -> Result<Value> {
    let mut line = String::new();
    let most = limit.map_or(u64::MAX, |n| n as u64 + 1);
    let read = input
        .by_ref()
        .take(most)
        .read_line(&mut line)
        .map_err(err)?;
    if read == 0 {
        return Ok(Value::Null);
    }
    let whole = Value::Bool(limit.is_none_or(|n| read <= n));
    Ok(record([("text", text(line)), ("whole", whole)]))
}

/// All of an input, unless it has more bytes than the limit.
fn bounded(input: impl Read, limit: usize, raw: bool) -> Result<Value> {
    let mut bytes = vec![];
    let most = limit as u64 + 1;
    input.take(most).read_to_end(&mut bytes).map_err(err)?;
    let whole = bytes.len() <= limit;
    if !whole {
        bytes.clear();
    }
    let (name, found) = if raw {
        let bytes = bytes.into_iter().map(|b| Value::Integer(b.into()));
        ("bytes", list(bytes))
    } else {
        let found = String::from_utf8(bytes);
        let found = found.map_err(|_| "stream did not contain valid UTF-8")?;
        ("text", text(found))
    };
    Ok(record([(name, found), ("whole", Value::Bool(whole))]))
}

fn http(value: &Value) -> Result<Value> {
    let url = word(field(value, "url")?)?;
    let time = Duration::from_millis(size(field(value, "milliseconds")?)? as u64);
    let agent = ureq::AgentBuilder::new().redirects(0).timeout(time).build();
    let response = match field(value, "post")? {
        Value::Null => agent.get(url).call(),
        body => agent
            .post(url)
            .set("Content-Type", "text/plain; charset=utf-8")
            .send_string(word(body)?),
    };
    let response = response.map_err(err)?;
    let status = Value::Integer(response.status().into());
    let body = bounded(response.into_reader(), size(field(value, "limit")?)?, false)?;
    Ok(record([
        ("status", status),
        ("text", field(&body, "text")?.clone()),
        ("whole", field(&body, "whole")?.clone()),
    ]))
}

/// The texts of the elements that a CSS selector finds in a page.
fn select(value: &Value) -> Result<Value> {
    let css = scraper::Selector::parse(word(field(value, "selector")?)?);
    let css = css.map_err(|_| "invalid CSS selector")?;
    let most = size(field(value, "most")?)?;
    let limit = size(field(value, "limit")?)?;
    let page = scraper::Html::parse_document(word(field(value, "html")?)?);
    let (mut texts, mut total, mut whole) = (vec![], 0, true);
    for element in page.select(&css) {
        let found = element.text().collect::<String>();
        total += found.len();
        whole = total <= limit && texts.len() < most;
        if !whole {
            break;
        }
        texts.push(text(found));
    }
    Ok(record([
        ("texts", list(texts.into_iter())),
        ("whole", Value::Bool(whole)),
    ]))
}

/// Do each job in a copy of the tool on one of several threads. The answers
/// have the order of the jobs.
fn spread(file: &str, workers: usize, jobs: Vec<String>) -> Result<Value> {
    let next = AtomicUsize::new(0);
    let work = || -> Result<Vec<(usize, String)>> {
        let mut system = System {
            programs: HashMap::from([(String::new(), link(file)?)]),
            ..System::default()
        };
        let tool = Tool::named("actors");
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
                let program = link(word(field(&value, "file")?)?)?;
                let digests = list(program.modules().iter().map(|m| text(m.digest.clone())));
                self.programs
                    .insert(word(field(&value, "slot")?)?.into(), program);
                return Ok(digests);
            }
            "call" => {
                let slot = word(field(&value, "slot")?)?;
                let program = self.programs.get(slot).ok_or("no program is linked")?;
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
            "line" => {
                let limit = (!matches!(value, Value::Null)).then(|| size(&value));
                return line(&mut std::io::stdin().lock(), limit.transpose()?);
            }
            "size" => return Ok(Value::Integer(word(&value)?.len() as i64)),
            "checkIri" => {
                oxrdf::NamedNode::new(word(&value)?).map_err(err)?;
            }
            // The log that was open before is closed first.
            "openLog" => {
                self.log = None;
                let path = word(field(&value, "path")?)?;
                let log = match field(&value, "create")? {
                    Value::Bool(true) => Database::create(path),
                    _ => Database::open(path),
                };
                self.log = Some(log.map_err(err)?);
            }
            "readLog" => return rows(self.log.as_ref().ok_or("no log is open")?),
            "appendLog" => append(self.log.as_ref().ok_or("no log is open")?, &[value])?,
            "newLog" => copy_log(
                Path::new(word(field(&value, "path")?)?),
                items(field(&value, "rows")?)?,
            )?,
            "kindOf" => {
                let found = fs::symlink_metadata(word(&value)?).map_err(err)?;
                let kinds = [(found.is_file(), "file"), (found.is_dir(), "directory")];
                let kind = kinds.iter().find(|(is, _)| *is);
                return Ok(text(kind.map_or("other", |(_, kind)| kind)));
            }
            "readText" | "readBytes" => {
                let file = File::open(word(field(&value, "path")?)?).map_err(err)?;
                let limit = size(field(&value, "limit")?)?;
                return bounded(file, limit, primitive == "readBytes");
            }
            "parseUrl" => {
                let url = url::Url::parse(word(&value)?).map_err(err)?;
                return Ok(record([
                    ("scheme", text(url.scheme())),
                    ("user", text(url.username())),
                    ("password", Value::Bool(url.password().is_some())),
                ]));
            }
            "http" => return http(&value),
            "select" => return select(&value),
            "countRdf" => {
                let data = crate::db::parse(word(&value)?).map_err(err)?;
                return Ok(record([
                    ("graphs", Value::Integer(data.graphs().len() as i64)),
                    ("quads", Value::Integer(data.triple_count() as i64)),
                ]));
            }
            "openLines" => {
                let file = File::open(word(field(&value, "path")?)?).map_err(err)?;
                let slot = word(field(&value, "slot")?)?.to_owned();
                self.lines.insert(slot, BufReader::new(file));
            }
            "lineFrom" => {
                let lines = self.lines.get_mut(word(field(&value, "slot")?)?);
                let limit = size(field(&value, "limit")?)?;
                return line(lines.ok_or("no file is open")?, Some(limit));
            }
            "createRecord" => {
                self.record = Some(File::create_new(word(&value)?).map_err(err)?);
            }
            "appendRecord" => {
                let mut file = self.record.as_ref().ok_or("no record is open")?;
                writeln!(file, "{}", word(&value)?).map_err(err)?;
                file.sync_data().map_err(err)?;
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

/// Run a command that gets all its arguments as one list.
fn command(name: &str, start: &'static str, args: &[String], more: &[bool]) -> Result<bool> {
    let mut arguments = vec![texts(args)];
    arguments.extend(more.iter().map(|b| Value::Bool(*b)));
    Tool::named(name).run(start, arguments, &mut System::default())?;
    Ok(true)
}

pub fn state(args: &[String], serve: bool, multi: bool) -> Result<bool> {
    command("state", "start", args, &[serve, multi])
}

pub fn subscribe(args: &[String]) -> Result<bool> {
    command("state", "subscribe", args, &[])
}

pub fn process(args: &[String]) -> Result<bool> {
    command("process", "start", args, &[])
}

pub fn io(args: &[String]) -> Result<bool> {
    command("io", "start", args, &[])
}

pub fn maintain(args: &[String]) -> Result<bool> {
    command("maintain", "start", args, &[])
}

pub fn actors(args: &[String]) -> Result<bool> {
    command("actors", "start", args, &[])
}
