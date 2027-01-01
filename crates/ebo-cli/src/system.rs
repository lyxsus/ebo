//! What the operating system does for the commands written in Ebo. Each
//! primitive does one thing and decides nothing.
#[cfg(unix)]
mod browser;
mod cluster;
pub mod graphs;
mod journal;
mod model;
mod neural;
mod columnar;
pub mod packages;
mod peers;
mod postgres;
mod session;
mod table_stream;
mod tables;
mod team;
pub mod values;
mod web;

use crate::app::{Result, decode, encode, link};
use cluster::Cluster;
pub use model::run as model;
pub use self::neural::run as neural;
use ebo_modules::{Program, Source};
use ebo_runtime::{
    lang::{Host, Tool},
    program::{
        Value, offline_call,
        session::{Checkpoint, Reply},
        vm::Prepared,
    },
};
use peers::Peers;
use redb::{Database, ReadableDatabase, ReadableTable, TableDefinition, TableError};
use session::{Inputs, Lane, Lanes, Order};
use std::{
    collections::HashMap,
    fs::{self, File},
    io::{BufRead, BufReader, Read, Seek, SeekFrom, Write},
    path::Path,
    process::{Child, Command, Stdio},
    rc::Rc,
    sync::{
        Arc, LazyLock,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tables::Tables;
use team::{Team, spread};
use tiny_http::{Header, Request, Response, Server};
use values::{err, field, items, list, record, size, text, word};
use web::Web;

#[derive(Default)]
pub(crate) struct System {
    /// The programs that `call` runs functions of.
    programs: HashMap<String, Rc<Program>>,
    log: Option<Database>,
    /// Files that are read line by line, and one that is written so.
    lines: HashMap<String, BufReader<File>>,
    table_stream: Option<Box<table_stream::Stream>>,
    record: Option<File>,
    locks: Vec<File>,
    server: Option<Server>,
    /// The request that waits for its response.
    request: Option<Request>,
    team: Option<Team>,
    /// Set when another worker of the same team failed.
    cancelled: Arc<AtomicBool>,
    /// A program with its imports, and the checkpoint that commands work on.
    project: Option<(Arc<Inputs>, Option<Program>)>,
    checkpoint: Option<Checkpoint>,
    lanes: Lanes,
    tables: Option<Tables>,
    web: Option<Web>,
    peers: Peers,
    cluster: Cluster,
    /// A program that runs as machine code where it can.
    machine: Option<Prepared<'static>>,
}

impl System {
    fn project(&self) -> Result<(&Arc<Inputs>, &Program)> {
        let project = self.project.as_ref();
        let (inputs, program) = project.ok_or("no project is linked")?;
        Ok((inputs, program.as_ref().ok_or("the program was not kept")?))
    }

    fn call(&self, value: &Value) -> Result<Value> {
        let program = self.programs.get(word(field(value, "slot")?)?);
        let program = program.ok_or("no program is linked")?;
        let name = word(field(value, "function")?)?;
        offline_call(program, name, arguments(value)?).map_err(err)
    }

    fn checkpoint(&self) -> Result<&Checkpoint> {
        let state = self.checkpoint.as_ref();
        state.ok_or_else(|| "no checkpoint is open".into())
    }
}

/// The arguments of a call. Datasets go as they are, and the rest as JSON.
fn arguments(value: &Value) -> Result<Vec<Value>> {
    let arguments = items(field(value, "arguments")?)?.iter();
    arguments
        .map(|v| match v {
            Value::Graph(_) => Ok(v.clone()),
            v => decode(encode(v.clone())?),
        })
        .collect()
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

/// The next line of an input, whose text is null if it is not UTF-8. A longer
/// line than the limit is skipped and is not whole.
fn frame(input: &mut impl BufRead, limit: usize) -> Result<Value> {
    let mut line = vec![];
    let most = limit as u64 + 1;
    let read = input.by_ref().take(most).read_until(b'\n', &mut line);
    let read = read.map_err(err)?;
    if read == 0 {
        return Ok(Value::Null);
    }
    let whole = read <= limit;
    if !whole {
        if !line.ends_with(b"\n") {
            input.skip_until(b'\n').map_err(err)?;
        }
        line.clear();
    }
    let found = String::from_utf8(line).map_or(Value::Null, text);
    Ok(record([("text", found), ("whole", Value::Bool(whole))]))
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

fn kind(found: &fs::Metadata) -> &'static str {
    let kinds = [(found.is_file(), "file"), (found.is_dir(), "directory")];
    let kind = kinds.iter().find(|(is, _)| *is);
    kind.map_or("other", |(_, kind)| kind)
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
    let effective_url = text(response.get_url());
    let body = bounded(response.into_reader(), size(field(value, "limit")?)?, false)?;
    Ok(record([
        ("status", status),
        ("effectiveUrl", effective_url),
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

/// Milliseconds since the first call.
fn elapsed() -> i64 {
    static START: LazyLock<Instant> = LazyLock::new(Instant::now);
    START.elapsed().as_millis() as i64
}

/// Whether the work has to end: another worker failed, a file with this name
/// exists, or it is this time.
fn stopped(cancelled: &AtomicBool, stop: &Value) -> Result<bool> {
    let marked = match field(stop, "file")? {
        Value::String(file) => Path::new(file.as_str()).exists(),
        _ => false,
    };
    let late = match field(stop, "at")? {
        Value::Integer(at) => elapsed() >= *at,
        _ => false,
    };
    Ok(cancelled.load(Ordering::Acquire) || marked || late)
}

/// Wait for a process, but end it when `over` says so.
fn wait(
    child: &mut Child,
    pause: Duration,
    mut over: impl FnMut() -> Result<bool>,
) -> Result<Option<bool>> {
    loop {
        let ended = child.try_wait().map_err(err);
        if let Ok(Some(status)) = ended {
            return Ok(Some(status.success()));
        }
        if ended.is_err() || over().unwrap_or(true) {
            let _ = child.kill();
            child.wait().map_err(err)?;
            return Ok(None);
        }
        std::thread::sleep(pause);
    }
}

/// Run a program without input, output or environment. The answer says whether
/// it succeeded, or is null if it had to end early.
fn run_process(value: &Value, cancelled: &AtomicBool) -> Result<Value> {
    let words = items(field(value, "command")?)?;
    let words = words.iter().map(word).collect::<Result<Vec<_>>>()?;
    let (program, arguments) = words.split_first().ok_or("expected a command")?;
    let most = Duration::from_millis(size(field(value, "milliseconds")?)? as u64);
    let stop = field(value, "stop")?;
    let start = Instant::now();
    let mut child = Command::new(program)
        .args(arguments)
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(err)?;
    let ended = wait(&mut child, Duration::from_millis(5), || {
        Ok(start.elapsed() >= most || stopped(cancelled, stop)?)
    })?;
    Ok(ended.map_or(Value::Null, Value::Bool))
}

/// Run another command of this program and keep its output. The answer is null
/// if the time was over first.
fn run_self(value: &Value) -> Result<Value> {
    let arguments = items(field(value, "arguments")?)?;
    let arguments = arguments.iter().map(word).collect::<Result<Vec<_>>>()?;
    let most = Duration::from_millis(size(field(value, "milliseconds")?)? as u64);
    let start = Instant::now();
    let mut out = tempfile::tempfile().map_err(err)?;
    let mut child = Command::new(std::env::current_exe().map_err(err)?)
        .args(arguments)
        .env(
            ebo_runtime::memory::VARIABLE,
            ebo_runtime::memory::inherited(),
        )
        .stdin(Stdio::null())
        .stdout(out.try_clone().map_err(err)?)
        .spawn()
        .map_err(err)?;
    let over = || Ok(start.elapsed() >= most);
    let Some(succeeded) = wait(&mut child, Duration::from_millis(1), over)? else {
        return Ok(Value::Null);
    };
    let mut output = String::new();
    out.seek(SeekFrom::Start(0)).map_err(err)?;
    out.read_to_string(&mut output).map_err(err)?;
    Ok(record([
        ("succeeded", Value::Bool(succeeded)),
        ("output", text(output)),
    ]))
}

impl Host for System {
    fn perform(&mut self, primitive: &str, value: Value) -> Result<Value> {
        match primitive {
            #[cfg(unix)]
            "browser" => return browser::run(&value),
            #[cfg(not(unix))]
            "browser" => return Err("browser pipes require Unix".into()),
            "tableBatch" => {
                if matches!(field(&value, "first")?, Value::Bool(true)) {
                    self.table_stream = Some(Box::new(table_stream::Stream::open(&value)?));
                }
                let stream = self.table_stream.as_mut().ok_or("no table stream")?;
                let batch = stream.batch()?;
                if matches!(field(&batch, "done")?, Value::Bool(true)) {
                    self.table_stream = None;
                }
                return Ok(batch);
            }
            "postgresQuery" => return postgres::query(&value),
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
            "write" => {
                let mut out = std::io::stdout().lock();
                out.write_all(word(&value)?.as_bytes()).map_err(err)?;
                out.flush().map_err(err)?;
            }
            "warn" => eprintln!("{}", word(&value)?),
            "sleep" => std::thread::sleep(Duration::from_millis(size(&value)? as u64)),
            "link" => {
                let program = link(word(field(&value, "file")?)?)?;
                let digests = list(program.modules().iter().map(|m| text(m.digest.clone())));
                self.programs
                    .insert(word(field(&value, "slot")?)?.into(), program.into());
                return Ok(digests);
            }
            // Link a program that may not import another one.
            "linkAlone" => {
                let source = word(field(&value, "source")?)?;
                let source = Source::new(word(field(&value, "file")?)?, source);
                let refusal = word(field(&value, "refusal")?)?;
                let program = Program::link(source, |_, _| Err(refusal.to_owned())).map_err(err)?;
                let digests = list(program.modules().iter().map(|m| text(m.digest.clone())));
                self.programs
                    .insert(word(field(&value, "slot")?)?.into(), program.into());
                return Ok(digests);
            }
            "call" => {
                let answer = self.call(&value)?;
                // Only what JSON can hold leaves the program.
                encode(answer.clone())?;
                return Ok(answer);
            }
            // The answer may have datasets, which only pass through.
            "callRaw" => return self.call(&value),
            "encode" => return Ok(text(encode(value)?.to_string())),
            "portable" => return decode(encode(value)?),
            // The fields of a record, with the word for each Boolean.
            "fieldsOf" => {
                let Value::Record(fields) = value else {
                    return Ok(Value::Null);
                };
                return Ok(list(fields.into_iter().map(|(name, value)| {
                    let said = match value {
                        Value::Bool(b) => b.to_string(),
                        _ => String::new(),
                    };
                    record([("name", text(name)), ("text", text(said)), ("value", value)])
                })));
            }
            "openMachine" => {
                let program = self.programs.get(word(&value)?).cloned();
                // It stays until the process ends, like the machine code.
                let program = Box::leak(Box::new(program.ok_or("no program is linked")?));
                let mut machine = Prepared::new(program);
                machine.enable_jit();
                self.machine = Some(machine);
            }
            "callMachine" => {
                let machine = self.machine.as_mut().ok_or("no machine code is open")?;
                let name = word(field(&value, "function")?)?;
                let (value, blocks) = machine.call(name, arguments(&value)?).map_err(err)?;
                let blocks = Value::Integer(blocks as i64);
                return Ok(record([("value", value), ("newBlocks", blocks)]));
            }
            "openTables" => {
                // The file that was open before is closed first.
                self.tables = None;
                let create = matches!(field(&value, "create")?, Value::Bool(true));
                let write = matches!(field(&value, "write")?, Value::Bool(true));
                let path = word(field(&value, "path")?)?;
                self.tables = Some(Tables::open(path, create, write)?);
            }
            "commitTables" => self.tables.take().ok_or("no tables are open")?.commit()?,
            "closeTables" => self.tables = None,
            "lastRow" | "rowAt" | "addRow" | "textAt" | "setText" | "markOf" | "setMarks"
            | "keysWith" | "addKeys" | "dropKeys" | "replaceKeys" => {
                let tables = self.tables.as_ref().ok_or("no tables are open")?;
                return tables.perform(primitive, &value);
            }
            "dataset" | "datasetOf" | "datasetText" | "countRdf" | "quads" | "editText"
            | "durableData" => return graphs::perform(primitive, &value),
            "journalHead" | "journalStart" | "journalEdit" | "journalData" | "journalWatch" => {
                return journal::perform(primitive, &value);
            }
            "selected" => return cluster::selected(&value),
            "clusterAudit" | "clusterSite" | "clusterGrant" | "clusterStamp"
            | "clusterFragment" | "openCluster" | "clusterDispatch" | "clusterShard"
            | "clusterRecord" | "clusterCost" | "clusterReference" | "shard" | "shardAnswer" => {
                return self.cluster.perform(primitive, &value);
            }
            "startPeer" => {
                let arguments = field(&value, "arguments")?;
                return self.peers.start(arguments, field(&value, "limit")?, self.cluster.trace.as_ref());
            }
            "tellPeer" => {
                let peer = field(&value, "peer")?;
                return self.peers.tell(peer, field(&value, "text")?, self.cluster.trace.as_ref());
            }
            "hearPeer" => {
                let peer = field(&value, "peer")?;
                return self.peers.hear(peer, field(&value, "milliseconds")?);
            }
            "endPeer" => self.peers.end(&value)?,
            "openWeb" => {
                let port = u16::try_from(size(field(&value, "port")?)?).map_err(err)?;
                let web = Web::open(port, size(field(&value, "most")?)?)?;
                let address = text(web.address.as_str());
                self.web = Some(web);
                return Ok(address);
            }
            "nextEvent" => return self.web.as_mut().ok_or("nothing listens")?.next(),
            "readBody" => self.web.as_ref().ok_or("nothing listens")?.read(&value)?,
            "reply" => self.web.as_mut().ok_or("nothing listens")?.reply(&value)?,
            "realPath" => {
                let path = fs::canonicalize(word(&value)?).map_err(err)?;
                return Ok(text(path.to_str().ok_or("a path is not UTF-8")?));
            }
            "line" => {
                let limit = (!matches!(value, Value::Null)).then(|| size(&value));
                return line(&mut std::io::stdin().lock(), limit.transpose()?);
            }
            "frame" => return frame(&mut std::io::stdin().lock(), size(&value)?),
            "jsonParts" => {
                let most = size(field(&value, "most")?)?;
                return session::parts(word(field(&value, "text")?)?, most);
            }
            "linkProject" => {
                let source = word(field(&value, "source")?)?;
                let locked = matches!(field(&value, "locked")?, Value::Bool(true));
                let (inputs, program) =
                    Inputs::open(word(field(&value, "file")?)?, source, locked)?;
                let keep = matches!(field(&value, "keep")?, Value::Bool(true));
                self.project = Some((Arc::new(inputs), keep.then_some(program)));
            }
            "readCheckpoint" => {
                self.checkpoint = Some(serde_json::from_str(word(&value)?).map_err(err)?);
            }
            "inspectCheckpoint" => self.checkpoint()?.inspect()?,
            "checkpointText" => return Ok(text(session::write(self.checkpoint()?)?)),
            "startCheckpoint" => {
                let (inputs, program) = self.project()?;
                let mut read = |from: &str, key: &str| inputs.files.graph(from, key);
                let target = word(field(&value, "target")?)?;
                let name = word(field(&value, "session")?)?;
                self.checkpoint = Some(Checkpoint::start(program, &mut read, target, name)?);
            }
            "replayCheckpoint" => {
                let (inputs, program) = self.project()?;
                let mut read = |from: &str, key: &str| inputs.files.graph(from, key);
                self.checkpoint()?.replay(program, &mut read)?;
            }
            "resumeCheckpoint" => {
                let (inputs, program) = self.project()?;
                let mut read = |from: &str, key: &str| inputs.files.graph(from, key);
                let reply: Reply =
                    serde_json::from_str(word(field(&value, "reply")?)?).map_err(err)?;
                let channel = word(field(&value, "channel")?)?;
                let state = self.checkpoint()?;
                self.checkpoint = Some(state.resume(program, &mut read, reply, channel)?);
            }
            "newLane" => {
                let (inputs, _) = self.project.as_ref().ok_or("no project is linked")?;
                let cache = match field(&value, "cache")? {
                    Value::Null => None,
                    bytes => Some(size(bytes)?),
                };
                self.lanes.0.push(Lane::spawn(
                    inputs.clone(),
                    word(field(&value, "target")?)?.into(),
                    crate::modules::device(word(field(&value, "device")?)?)?,
                    cache,
                )?);
                return Ok(Value::Integer(self.lanes.0.len() as i64 - 1));
            }
            "askLane" => {
                let order = field(&value, "value")?;
                let order = match word(field(&value, "does")?)? {
                    "open" => {
                        let restore = matches!(field(order, "restore")?, Value::Bool(true));
                        let state = self.checkpoint.take().filter(|_| restore);
                        Order::Open(word(field(order, "session")?)?.into(), state.map(Box::new))
                    }
                    "reply" => {
                        let value = word(field(order, "value")?)?;
                        let reply = Reply {
                            id: word(field(order, "id")?)?.into(),
                            value: serde_json::from_str(value).map_err(err)?,
                        };
                        Order::Reply(word(field(order, "channel")?)?.into(), reply)
                    }
                    "inspect" => Order::Show,
                    "checkpoint" => Order::Save,
                    _ => Order::Close,
                };
                let lane = self.lanes.0.get(size(field(&value, "lane")?)?);
                return lane.ok_or("no such lane")?.ask(order);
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
                return Ok(text(kind(&found)));
            }
            // The same for what a link points to.
            "targetKind" => {
                let found = fs::metadata(word(&value)?).map_err(err)?;
                return Ok(text(kind(&found)));
            }
            "readText" | "readBytes" => {
                let file = File::open(word(field(&value, "path")?)?).map_err(err)?;
                let limit = size(field(&value, "limit")?)?;
                return bounded(file, limit, primitive == "readBytes");
            }
            "parseUrl" => {
                let input = word(&value)?;
                let url = url::Url::parse(input).map_err(err)?;
                // Fragments and empty query delimiters do not reach the HTTP server.
                let exact =
                    input == url.as_str() && url.fragment().is_none() && url.query() != Some("");
                return Ok(record([
                    ("exact", Value::Bool(exact)),
                    ("scheme", text(url.scheme())),
                    ("user", text(url.username())),
                    ("password", Value::Bool(url.password().is_some())),
                ]));
            }
            "http" => return http(&value),
            "select" => return select(&value),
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
            // Milliseconds of this process, and seconds since 1970.
            "clock" => {
                let now = SystemTime::now().duration_since(UNIX_EPOCH);
                return Ok(record([
                    ("elapsed", Value::Integer(elapsed())),
                    (
                        "seconds",
                        Value::Integer(now.map_err(err)?.as_secs() as i64),
                    ),
                ]));
            }
            "stopped" => return Ok(Value::Bool(stopped(&self.cancelled, &value)?)),
            "runProcess" => return run_process(&value, &self.cancelled),
            "runSelf" => return run_self(&value),
            "team" => {
                self.team = Some(Team::new(
                    word(field(&value, "tool")?)?,
                    size(field(&value, "workers")?)?,
                    word(field(&value, "shared")?)?,
                )?);
            }
            "hand" => {
                let team = self.team.as_ref().ok_or("there is no team")?;
                let job = word(field(&value, "job")?)?;
                team.hand(size(field(&value, "worker")?)?, job)?;
            }
            "take" => {
                let team = self.team.as_ref().ok_or("there is no team")?;
                return team.take(size(&value)?);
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

/// Run a command that gets all its arguments as one list. False as the answer
/// means that it failed and said why.
fn command(name: &str, start: &'static str, args: &[String], more: &[bool]) -> Result<bool> {
    let mut arguments = vec![texts(args)];
    arguments.extend(more.iter().map(|b| Value::Bool(*b)));
    let answer = Tool::named(name).run(start, arguments, &mut System::default())?;
    Ok(!matches!(answer, Value::Bool(false)))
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

pub fn stream(args: &[String]) -> Result<bool> {
    command("stream", "start", args, &[])
}

pub fn limit(args: &[String]) -> Result<bool> {
    command("limit", "start", args, &[])
}

pub fn session(op: &str, args: &[String]) -> Result<bool> {
    let arguments = vec![text(op), texts(args), Value::Bool(false)];
    Tool::named("session").run("start", arguments, &mut System::default())?;
    Ok(true)
}

pub fn cluster(args: &[String]) -> Result<bool> {
    // This host option must be last, like a shell output redirection. It
    // does not enter the query program, its grant file or the checkpoint.
    let mut system = System::default();
    let (args, writer) = match args {
        [rest @ .., flag, path] if flag == "--observe" && rest.len() >= 6
            && matches!(rest[0].as_str(), "run" | "resume") =>
        {
            let path = Path::new(path);
            if path.file_name().is_some_and(|name| {
                name == "writer.lock" || name.to_string_lossy().starts_with("prefix-")
            }) {
                return Err("reserved checkpoint filename".into());
            }
            let writer = crate::observe::Writer::open(path)?;
            system.cluster.output = Some(writer.output.clone());
            (rest, Some(writer))
        }
        [op] if op == "worker" => {
            if std::env::var_os(cluster::observation::WORKER_FLAG).as_deref()
                == Some(std::ffi::OsStr::new("1"))
            {
                system.cluster.worker = Some(cluster::observation::WorkerClock::start());
            }
            (args, None)
        }
        _ => return command("cluster", "start", args, &[]),
    };
    let answer = Tool::named("cluster").run("start", vec![texts(args)], &mut system);
    drop(system);
    if let Some(writer) = writer { writer.finish(); }
    Ok(!matches!(answer?, Value::Bool(false)))
}

pub fn db(args: &[String]) -> Result<bool> {
    command("db", "start", args, &[])
}
