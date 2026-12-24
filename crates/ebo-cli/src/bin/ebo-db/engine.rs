//! Threads that run the Ebo program. Each prepares it once and shares the
//! immutable columns of the store with the others. One more thread merges the
//! layers that commits leave behind.
use crate::{
    R,
    data::{self, Data, Part, Tree},
    disk::{self, Disk},
    load::{Delta, Row},
    plan::Planner,
};
use ebo_modules::{Program, Source};
use ebo_runtime::program::{Caller, Value, offline_calls};
use spargebra::algebra::{GraphPattern, QueryDataset};
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{
        Arc, Mutex, RwLock,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
};

macro_rules! sources {
    ($($name:literal),*) => {
        [$(($name, include_str!(concat!("../../../../../integration/database/", $name)))),*]
    };
}
const SOURCES: [(&str, &str); 8] = sources!(
    "main.ebo",
    "store.ebo",
    "table.ebo",
    "match.ebo",
    "terms.ebo",
    "expression.ebo",
    "group.ebo",
    "sparql.ebo"
);

/// Where the database's Ebo source comes from: the copy built into this
/// program, or a directory, so that it can be edited without rebuilding.
#[derive(Clone)]
pub struct Code(pub Option<PathBuf>);
impl Code {
    fn file(&self, name: &str) -> Result<Source, String> {
        let text = match &self.0 {
            Some(dir) => std::fs::read_to_string(dir.join(name))
                .map_err(|e| format!("{}: {e}", dir.join(name).display()))?,
            None => SOURCES
                .iter()
                .find(|(n, _)| *n == name)
                .ok_or_else(|| format!("no source {name}"))?
                .1
                .to_owned(),
        };
        Ok(Source::new(name, &text))
    }
    pub fn link(&self) -> R<Program> {
        let main = self.file("main.ebo")?;
        Ok(Program::link(main, |_, path| {
            let name = path.trim_start_matches("./").trim_start_matches("src::");
            let name = name.strip_suffix(".ebo").unwrap_or(name);
            self.file(&format!("{name}.ebo"))
        })
        .map_err(|e| e.to_string())?)
    }
}

/// The store as it stands, with a number that no other store ever gets.
#[derive(Clone)]
pub struct Version {
    number: u64,
    pub data: Arc<Data>,
}
impl Version {
    pub fn new(data: Data) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        Self {
            number: NEXT.fetch_add(1, Ordering::Relaxed),
            data: Arc::new(data),
        }
    }
}

/// One thread's prepared program.
pub struct Session<'a, 'b> {
    call: &'a mut Caller<'b>,
    store: Option<(u64, Value)>,
}

/// The rows of a query as identifiers.
pub struct Rows {
    pub size: usize,
    pub columns: BTreeMap<String, Vec<i64>>,
    pub reader: data::Reader,
}
impl Rows {
    pub fn id(&self, name: &str, row: usize) -> i64 {
        self.columns.get(name).map_or(data::NONE, |c| c[row])
    }
    /// The quads that three variables and perhaps a graph variable name.
    pub fn quads(&self, names: [&str; 4]) -> impl Iterator<Item = Row> {
        (0..self.size).map(move |i| names.map(|n| self.id(n, i)))
    }
}

impl Session<'_, '_> {
    fn call(&mut self, name: &str, args: Vec<Value>) -> R<Value> {
        Ok((self.call)(name, args).map_err(|e| e.to_string())?)
    }
    fn store(&mut self, version: &Version) -> Value {
        match &self.store {
            Some((number, value)) if *number == version.number => value.clone(),
            _ => {
                let value = version.data.value();
                self.store = Some((version.number, value.clone()));
                value
            }
        }
    }
    /// The store after a change, with one more layer.
    pub fn change(&mut self, version: &Version, delta: &Delta) -> R<Version> {
        let store = self.store(version);
        let made = Tree::of(&self.call(
            "change",
            vec![store, delta.columns(&version.data.texts)?.value()],
        )?)?;
        let mut data = (*version.data).clone();
        if let Tree::List(files) = made.get("terms")? {
            for file in files {
                data.terms.push(Part::terms(file.clone(), None)?);
            }
        }
        let layer = Part::layer(made.get("layer")?.clone(), None)?;
        if !layer.is_empty() {
            data.layers.push(layer);
        }
        Ok(Version::new(Data::new(data.terms, data.layers)?))
    }
    /// Neighbouring parts as one.
    pub fn join(&mut self, parts: &[Part], terms: bool) -> R<Part> {
        let list = Value::List(parts.iter().map(|p| p.tree.value()).collect());
        if terms {
            Part::terms(Tree::of(&self.call("joinTerms", vec![list])?)?, None)
        } else {
            Part::layer(Tree::of(&self.call("joinLayers", vec![list])?)?, None)
        }
    }
    /// The same store with one layer.
    pub fn joined(&mut self, version: &Version) -> R<Data> {
        let data = &version.data;
        let layers = match data.layers.as_slice() {
            [] | [_] => data.layers.clone(),
            many => vec![self.join(many, false)?],
        };
        Data::new(data.terms.clone(), layers)
    }
    pub fn summary(&mut self, version: &Version) -> R<serde_json::Value> {
        let store = self.store(version);
        let Value::Record(found) = self.call("summary", vec![store])? else {
            return Err("summary returned no record".into());
        };
        let number = |name: &str| match found.get(name) {
            Some(Value::Integer(n)) => Ok(*n),
            _ => Err("summary returned an unexpected shape"),
        };
        let data = &version.data;
        Ok(serde_json::json!({
            "quads": number("quads")?,
            "terms": data.texts.len(),
            "namedGraphs": number("graphs")?,
            "bytes": data.bytes(),
            "indexBytes": data.index_bytes(),
            "layers": data.layers.len(),
        }))
    }
    /// The triples of some subjects, as identifiers.
    pub fn outgoing(&mut self, version: &Version, ids: &[i64], union: bool) -> R<Vec<[i64; 3]>> {
        let store = self.store(version);
        let ids = Value::Dense(Box::new(data::ints(ids.iter().copied())?));
        let found = self.call("outgoing", vec![store, ids, Value::Bool(union)])?;
        let found = Tree::of(&found)?;
        let column = |name: &str| match found.get(name)? {
            Tree::Cells(t) => Ok(data::cells(t)),
            _ => Err("outgoing returned an unexpected shape".into()),
        };
        let (s, p, o): (_, _, R<_>) = (column("s")?, column("p")?, column("o"));
        let o = o?;
        Ok((0..s.len()).map(|i| [s[i], p[i], o[i]]).collect())
    }
    pub fn answer(
        &mut self,
        version: &Version,
        pattern: &GraphPattern,
        dataset: Option<&QueryDataset>,
        union: bool,
        base: Option<&str>,
    ) -> R<Rows> {
        let base = base.map(str::to_owned);
        let request = Planner::new(base).request(pattern, dataset, union)?;
        let store = self.store(version);
        let Value::Record(mut answer) = self.call("answer", vec![store, request])? else {
            return Err("answer returned no record".into());
        };
        let bad = || "answer returned an unexpected shape";
        let size = match answer.get("size") {
            Some(Value::Integer(n)) => usize::try_from(*n)?,
            _ => return Err(bad().into()),
        };
        let mut reader = version.data.reader();
        let Some(Value::List(extra)) = answer.remove("extra") else {
            return Err(bad().into());
        };
        for key in &extra {
            let Value::String(key) = key else {
                return Err(bad().into());
            };
            reader.extra.push(key.to_string());
        }
        let Some(Value::List(found)) = answer.remove("columns") else {
            return Err(bad().into());
        };
        let mut columns = BTreeMap::new();
        for column in &found {
            let Value::Record(column) = column else {
                return Err(bad().into());
            };
            let (Some(Value::String(name)), Some(Value::Dense(at))) =
                (column.get("name"), column.get("at"))
            else {
                return Err(bad().into());
            };
            columns.insert(name.to_string(), data::cells(at));
        }
        Ok(Rows {
            size,
            columns,
            reader,
        })
    }
}

type Job = Box<dyn FnOnce(&mut Session) + Send>;

/// Threads that take jobs from one queue.
struct Workers(mpsc::Sender<Job>);
impl Workers {
    fn start(code: &Code, count: usize) -> R<Self> {
        let (jobs, queue) = mpsc::channel::<Job>();
        let queue = Arc::new(Mutex::new(queue));
        let (ready, started) = mpsc::channel();
        for _ in 0..count {
            let (code, queue, ready) = (code.clone(), queue.clone(), ready.clone());
            std::thread::Builder::new()
                .stack_size(32 << 20)
                .spawn(move || {
                    let program = match code.link() {
                        Ok(program) => program,
                        Err(e) => return drop(ready.send(Err(e.to_string()))),
                    };
                    let mut ready = Some(ready);
                    // A job that panics leaves the session unusable, so
                    // prepare a new one and carry on.
                    loop {
                        let run = || {
                            offline_calls(&program, |call| {
                                if let Some(ready) = ready.take() {
                                    let _ = ready.send(Ok(()));
                                }
                                let mut session = Session { call, store: None };
                                loop {
                                    let job = queue.lock().map(|q| q.recv());
                                    match job {
                                        Ok(Ok(job)) => job(&mut session),
                                        _ => return,
                                    }
                                }
                            })
                        };
                        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(run)) {
                            Ok(Ok(())) => return,
                            Ok(Err(e)) => {
                                if let Some(ready) = ready.take() {
                                    let _ = ready.send(Err(e.to_string()));
                                }
                                return;
                            }
                            Err(_) => {}
                        }
                    }
                })?;
        }
        drop(ready);
        for _ in 0..count {
            started.recv()??;
        }
        Ok(Self(jobs))
    }
    /// Run on a worker and wait for the result.
    fn run<T: Send + 'static>(
        &self,
        work: impl FnOnce(&mut Session) -> R<T> + Send + 'static,
    ) -> R<T> {
        let (reply, result) = mpsc::channel();
        self.0
            .send(Box::new(move |session| {
                drop(reply.send(work(session).map_err(|e| e.to_string())));
            }))
            .map_err(|_| "no worker is running")?;
        Ok(result
            .recv()
            .map_err(|_| "the query failed unexpectedly")??)
    }
}

/// Layers up to this many quads are always merged with newer ones.
const SMALL: usize = 2000;
/// The usual size at which a log is turned into files.
pub const LOG_LIMIT: u64 = 16 << 20;

/// Where the parts to merge start: at the oldest one that the newer ones
/// together reach a quarter of. Each quad is then merged a few times at most,
/// and there are only a few parts.
fn merge_from(sizes: &[usize], small: usize) -> usize {
    let mut newer = 0;
    let mut from = sizes.len();
    for (i, size) in sizes.iter().enumerate().rev() {
        if newer > 0 && (*size <= small || newer >= size / 4) {
            from = i;
        }
        newer += size;
    }
    from
}
fn sizes(parts: &[Part]) -> Vec<usize> {
    parts.iter().map(|p| p.size).collect()
}
/// The first part that only the log has.
fn unsaved(parts: &[Part]) -> usize {
    let first = parts.iter().position(|p| p.file.is_none());
    first.unwrap_or(parts.len())
}

pub struct Engine {
    workers: Workers,
    version: RwLock<Version>,
    /// Held by the one update that may run. There is none for a store that is
    /// only read.
    pub writer: Mutex<Option<Disk>>,
    dir: PathBuf,
}
impl Engine {
    /// Serve what is in the files and logs.
    pub fn start(
        code: &Code,
        dir: PathBuf,
        opened: disk::Opened,
        disk: Option<Disk>,
        workers: usize,
    ) -> R<Self> {
        code.link()?;
        let workers = Workers::start(code, workers)?;
        let version = Version::new(opened.data);
        let version = if opened.pending.is_empty() {
            version
        } else {
            workers.run(move |session| session.change(&version, &opened.pending))?
        };
        Ok(Self {
            workers,
            version: RwLock::new(version),
            writer: Mutex::new(disk),
            dir,
        })
    }
    pub fn version(&self) -> Version {
        match self.version.read() {
            Ok(v) => v.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        }
    }
    fn publish(&self, new: Version) {
        match self.version.write() {
            Ok(mut v) => *v = new,
            Err(poisoned) => *poisoned.into_inner() = new,
        }
    }
    /// Make a change last, then show it to new queries.
    pub fn commit(&self, disk: &mut Disk, version: Version, delta: &Delta) -> R<()> {
        disk.append(delta)?;
        self.publish(version);
        Ok(())
    }
    /// Run on a worker and wait for the result.
    pub fn run<T: Send + 'static>(
        &self,
        work: impl FnOnce(&mut Session) -> R<T> + Send + 'static,
    ) -> R<T> {
        self.workers.run(work)
    }

    /// Replace the parts of the current store that `merged` was made from.
    /// Commits only add parts at the end, so the others are still there.
    fn swapped(&self, from: usize, to: usize, merged: Vec<Part>, terms: bool) -> R<Data> {
        let mut data = (*self.version().data).clone();
        let parts = if terms {
            &mut data.terms
        } else {
            &mut data.layers
        };
        parts.splice(from..to, merged.into_iter().filter(|p| !p.is_empty()));
        Data::new(data.terms, data.layers)
    }
    /// Merge small parts in memory. True when there was something to do.
    fn tidy(&self, worker: &Workers) -> R<bool> {
        let mut done = false;
        for terms in [true, false] {
            let data = self.version().data;
            let parts = if terms { &data.terms } else { &data.layers };
            let base = unsaved(parts);
            let to = parts.len();
            let from = base + merge_from(&sizes(&parts[base..]), SMALL);
            if to - from < 2 {
                continue;
            }
            let old = parts[from..].to_vec();
            let merged = worker.run(move |session| session.join(&old, terms))?;
            let _writer = self.writer.lock().map_err(|_| "an update failed")?;
            self.publish(Version::new(self.swapped(from, to, vec![merged], terms)?));
            done = true;
        }
        Ok(done)
    }
    /// Put everything so far into files, merged with older files where that
    /// pays off, and start a new log.
    fn save(&self, worker: &Workers) -> R<()> {
        let (version, log, names) = {
            let mut writer = self.writer.lock().map_err(|_| "an update failed")?;
            let disk = writer.as_mut().ok_or("the store is open for reading")?;
            let log = disk.rotate()?;
            (self.version(), log, disk.names(&["terms", "facts"]))
        };
        let data = version.data;
        let mut made = vec![];
        let mut sums = BTreeMap::new();
        for (terms, name) in [(true, &names[0]), (false, &names[1])] {
            let parts = if terms { &data.terms } else { &data.layers };
            let to = parts.len();
            let base = unsaved(parts);
            if base == to {
                continue;
            }
            let from = base.min(merge_from(&sizes(parts), 0));
            let old = parts[from..].to_vec();
            let part = if old.len() == 1 {
                old[0].clone()
            } else {
                worker.run(move |session| session.join(&old, terms))?
            };
            let part = if part.is_empty() {
                vec![]
            } else {
                sums.insert(name.clone(), disk::write_part(&self.dir, name, &part.tree)?);
                vec![disk::reopen(&self.dir, name, terms)?]
            };
            made.push((from, to, part, terms));
        }
        let mut writer = self.writer.lock().map_err(|_| "an update failed")?;
        let disk = writer.as_mut().ok_or("the store is open for reading")?;
        for (from, to, part, terms) in made {
            self.publish(Version::new(self.swapped(from, to, part, terms)?));
        }
        disk.adopt(&self.version().data, &sums, log)
    }
    /// Start the thread that merges. Send to it after each commit.
    pub fn upkeep(self: &Arc<Self>, code: &Code, limit: u64) -> R<mpsc::Sender<()>> {
        let worker = Workers::start(code, 1)?;
        let (wake, woken) = mpsc::channel::<()>();
        let engine = self.clone();
        std::thread::spawn(move || {
            while woken.recv().is_ok() {
                while woken.try_recv().is_ok() {}
                let full = engine
                    .writer
                    .lock()
                    .is_ok_and(|w| w.as_ref().is_some_and(|d| d.log_size() >= limit));
                let done = if full {
                    engine.save(&worker)
                } else {
                    engine.tidy(&worker).map(drop)
                };
                // The log still has everything, so a failed merge loses nothing.
                if let Err(e) = done {
                    eprintln!("ebo-db: merging failed: {e}");
                }
            }
        });
        Ok(wake)
    }
    /// Add quads in bulk. They go straight into files.
    pub fn import(&self, delta: Delta) -> R<()> {
        let version = self.version();
        let new = self.run(move |session| session.change(&version, &delta))?;
        self.publish(new);
        self.save(&self.workers)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merging_starts_where_the_newer_parts_weigh_enough() {
        assert_eq!(merge_from(&[], 0), 0);
        assert_eq!(merge_from(&[100, 24], 0), 2);
        assert_eq!(merge_from(&[100, 25], 0), 0);
        assert_eq!(merge_from(&[1000, 90, 20, 5], 0), 1);
        assert_eq!(merge_from(&[1000, 1, 1], 2000), 0);
        // However many small commits there are, few parts remain.
        let mut parts: Vec<usize> = vec![];
        for _ in 0..100_000 {
            parts.push(1);
            let from = merge_from(&parts, SMALL);
            let merged = parts.drain(from..).sum();
            if merged > 0 {
                parts.push(merged);
            }
            assert!(parts.len() < 6);
        }
    }
}
