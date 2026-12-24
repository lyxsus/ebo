//! Threads that run the Ebo program. Each prepares it once and shares the
//! immutable columns of the store with the others. One more thread merges the
//! layers that commits leave behind.
use crate::{
    R,
    data::{self, Data, Part, Tree},
    disk::{self, Disk},
    exec::Scope,
    load::{Delta, Loader, Row},
    plan::Planner,
    reason::Config,
};
use ebo_modules::{Program, Source};
use ebo_runtime::program::{Caller, Value, offline_calls};
use crate::sparql::algebra::{GraphPattern, QueryDataset};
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
const SOURCES: [(&str, &str); 9] = sources!(
    "main.ebo",
    "store.ebo",
    "table.ebo",
    "match.ebo",
    "terms.ebo",
    "expression.ebo",
    "group.ebo",
    "sparql.ebo",
    "reason.ebo"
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
    /// The store after a change and what follows from it. `delta` gains what
    /// that adds to and takes from the derived quads.
    pub fn apply(
        &mut self,
        version: &Version,
        delta: &mut Delta,
        reasoning: Option<&Config>,
    ) -> R<Version> {
        let (version, stated) = self.change(version, delta)?;
        match reasoning {
            Some(config) if !stated.is_empty() => {
                let version = self.numbered(version, config, delta)?;
                self.reason(&version, &stated, config, false, delta)
            }
            _ => Ok(version),
        }
    }
    /// The store with a number for every term of the rules. `delta` gains the
    /// ones it lacked.
    fn numbered(&mut self, version: Version, config: &Config, delta: &mut Delta) -> R<Version> {
        let mut loader = Loader::new(&version.data);
        for name in config.names()? {
            loader.name(&name)?;
        }
        let added = loader.finish()?;
        if added.terms.is_empty() {
            return Ok(version);
        }
        let (version, _) = self.change(&version, &added)?;
        if delta.terms.is_empty() {
            delta.first = added.first;
        }
        delta.terms.extend(added.terms);
        Ok(version)
    }
    /// The store with the derived quads that follow from a change of the
    /// stated ones, which it has. `full` derives everything again.
    fn reason(
        &mut self,
        version: &Version,
        stated: &Part,
        config: &Config,
        full: bool,
        delta: &mut Delta,
    ) -> R<Version> {
        let store = self.store(version);
        let inference = config.request(full, number(&version.data.texts))?;
        let made = Tree::of(&self.call("reason", vec![store, inference, stated.tree.value()])?)?;
        let mut data = (*version.data).clone();
        for (name, stack) in [("derived", Stack::Derived), ("helpers", Stack::Helpers)] {
            let layer = Part::layer(made.get(name)?.clone(), None)?;
            if !layer.is_empty() {
                delta.derived_added.extend(rows(&layer.added()?));
                delta.derived_removed.extend(rows(&layer.removed()?));
                stack.of_mut(&mut data).push(layer);
            }
        }
        Ok(Version::new(data))
    }
    /// Derive everything again by these rules, or nothing without rules.
    pub fn rederive(&mut self, version: &Version, reasoning: Option<&Config>) -> R<Version> {
        let mut data = (*version.data).clone();
        data.derived.clear();
        data.helpers.clear();
        let version = Version::new(data);
        let Some(config) = reasoning else {
            return Ok(version);
        };
        let mut delta = Delta::default();
        let version = self.numbered(version, config, &mut delta)?;
        let (version, nothing) = self.change(&version, &Delta::default())?;
        self.reason(&version, &nothing, config, true, &mut delta)
    }
    /// The ways in which the rules conclude these quads.
    pub fn ways(&mut self, version: &Version, config: &Config, goals: &[Row]) -> R<Vec<Way>> {
        let store = self.store(version);
        let inference = config.request(false, number(&version.data.texts))?;
        let goals = quads(goals)?;
        let made = Tree::of(&self.call("why", vec![store, inference, goals.value()])?)?;
        let Tree::List(found) = made else {
            return Err("why returned no list".into());
        };
        let mut ways = vec![];
        for part in &found {
            let Tree::Number(rule) = part.get("rule")? else {
                return Err("a way names no rule".into());
            };
            let rule = usize::try_from(*rule)?;
            let columns = columns(part.get("columns")?)?;
            for row in 0..columns.first().map_or(0, Vec::len) {
                let words: Vec<i64> = columns[1..].iter().map(|c| c[row]).collect();
                let mut atoms = words.chunks(3).map(|a| [a[0], a[1], a[2]]);
                ways.push(Way {
                    rule,
                    graph: columns[0][row],
                    head: atoms.next().ok_or("a way has no conclusion")?,
                    premises: atoms.collect(),
                });
            }
        }
        Ok(ways)
    }
    /// Whether each quad is stated, and whether it is derived.
    pub fn kinds(&mut self, version: &Version, asked: &[Row]) -> R<Vec<(bool, bool)>> {
        let store = self.store(version);
        let asked = quads(asked)?;
        let made = Tree::of(&self.call("kinds", vec![store, asked.value()])?)?;
        let columns = columns(&made)?;
        let [stated, derived] = columns.as_slice() else {
            return Err("kinds returned an unexpected shape".into());
        };
        Ok(stated
            .iter()
            .zip(derived)
            .map(|(s, d)| (*s > 0, *d > 0))
            .collect())
    }
    /// The derived quads of both stacks, sorted.
    fn derived(&mut self, version: &Version) -> R<Vec<Row>> {
        let mut found = vec![];
        for stack in [Stack::Derived, Stack::Helpers] {
            let joined;
            let layer = match stack.of(&version.data).as_slice() {
                [] => continue,
                [layer] => layer,
                many => {
                    joined = self.join(many, stack)?;
                    &joined
                }
            };
            found.extend(rows(&layer.added()?));
        }
        found.sort_unstable();
        Ok(found)
    }
    /// Derive everything afresh and compare: how many derived quads there
    /// are, how many are missing and how many are too many.
    pub fn audit(&mut self, version: &Version, reasoning: &Config) -> R<[usize; 3]> {
        let kept = self.derived(version)?;
        let fresh = self.rederive(version, Some(reasoning))?;
        let fresh = self.derived(&fresh)?;
        let lacks = |all: &[Row], some: &[Row]| {
            some.iter()
                .filter(|row| all.binary_search(row).is_err())
                .count()
        };
        Ok([kept.len(), lacks(&kept, &fresh), lacks(&fresh, &kept)])
    }
    /// The store after a change, and the layer of stated quads it made.
    fn change(&mut self, version: &Version, delta: &Delta) -> R<(Version, Part)> {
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
        let stated = Part::layer(made.get("layer")?.clone(), None)?;
        if !stated.is_empty() {
            data.layers.push(stated.clone());
        }
        for (name, stack) in [("derived", Stack::Derived), ("helpers", Stack::Helpers)] {
            let layer = Part::layer(made.get(name)?.clone(), None)?;
            if !layer.is_empty() {
                stack.of_mut(&mut data).push(layer);
            }
        }
        let data = Data::new(data.terms, data.layers, data.derived, data.helpers)?;
        Ok((Version::new(data), stated))
    }
    /// Neighbouring parts as one.
    fn join(&mut self, parts: &[Part], stack: Stack) -> R<Part> {
        let list = Value::List(parts.iter().map(|p| p.tree.value()).collect());
        if stack == Stack::Terms {
            Part::terms(Tree::of(&self.call("joinTerms", vec![list])?)?, None)
        } else {
            Part::layer(Tree::of(&self.call("joinLayers", vec![list])?)?, None)
        }
    }
    /// The stated quads as one layer, without the derived ones.
    pub fn joined(&mut self, version: &Version) -> R<Data> {
        let data = &version.data;
        let layers = match data.layers.as_slice() {
            [] | [_] => data.layers.clone(),
            many => vec![self.join(many, Stack::Layers)?],
        };
        Data::new(data.terms.clone(), layers, vec![], vec![])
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
            "derived": number("derived")?,
            "terms": data.texts.len(),
            "namedGraphs": number("graphs")?,
            "bytes": data.bytes(),
            "indexBytes": data.index_bytes(),
            "layers": data.layers.len() + data.derived.len() + data.helpers.len(),
        }))
    }
    /// The triples of some subjects, as identifiers.
    pub fn outgoing(&mut self, version: &Version, ids: &[i64], scope: Scope) -> R<Vec<[i64; 3]>> {
        let store = self.store(version);
        let ids = Value::Dense(Box::new(data::ints(ids.iter().copied())?));
        let found = self.call(
            "outgoing",
            vec![
                store,
                ids,
                Value::Bool(scope.union),
                Value::Bool(scope.stated),
            ],
        )?;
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
        scope: Scope,
        base: Option<&str>,
    ) -> R<Rows> {
        let base = base.map(str::to_owned);
        let request = Planner::new(base).request(pattern, dataset, scope.union, scope.stated)?;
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

/// A conclusion of a rule and the premises that give it.
pub struct Way {
    pub rule: usize,
    pub graph: i64,
    pub head: [i64; 3],
    pub premises: Vec<[i64; 3]>,
}

/// The number that the store has for a term of the rules, by its key.
fn number(texts: &ebo_runtime::program::Stores) -> impl Fn(&str) -> R<i64> {
    |key| Ok(texts.find(key)?.ok_or("a term of the rules is missing")? as i64)
}

/// The cells of a list of columns.
fn columns(tree: &Tree) -> R<Vec<Vec<i64>>> {
    let Tree::List(columns) = tree else {
        return Err("expected columns".into());
    };
    let cells = columns.iter().map(|column| match column {
        Tree::Cells(t) => Ok(data::cells(t)),
        _ => Err("expected a column".into()),
    });
    cells.collect()
}

/// The four columns of some quads.
fn quads(rows: &[Row]) -> R<Tree> {
    let column = |k: usize| Ok(Tree::Cells(data::ints(rows.iter().map(|r| r[k]))?));
    Ok(Tree::List((0..4).map(column).collect::<R<_>>()?))
}

/// Quads from their four columns.
fn rows(columns: &[Vec<i64>]) -> Vec<Row> {
    (0..columns[0].len())
        .map(|i| [0, 1, 2, 3].map(|k| columns[k][i]))
        .collect()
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
/// The parts of a store that are saved and merged alike.
#[derive(Clone, Copy, PartialEq)]
enum Stack {
    Terms,
    Layers,
    Derived,
    Helpers,
}
impl Stack {
    const ALL: [Self; 4] = [Self::Terms, Self::Layers, Self::Derived, Self::Helpers];
    /// What its files are called.
    fn kind(self) -> &'static str {
        match self {
            Self::Terms => "terms",
            Self::Layers => "facts",
            Self::Derived => "derived",
            Self::Helpers => "helpers",
        }
    }
    fn of(self, data: &Data) -> &Vec<Part> {
        match self {
            Self::Terms => &data.terms,
            Self::Layers => &data.layers,
            Self::Derived => &data.derived,
            Self::Helpers => &data.helpers,
        }
    }
    fn of_mut(self, data: &mut Data) -> &mut Vec<Part> {
        match self {
            Self::Terms => &mut data.terms,
            Self::Layers => &mut data.layers,
            Self::Derived => &mut data.derived,
            Self::Helpers => &mut data.helpers,
        }
    }
}
/// The first part that only the log has.
fn unsaved(parts: &[Part]) -> usize {
    let first = parts.iter().position(|p| p.file.is_none());
    first.unwrap_or(parts.len())
}

pub struct Engine {
    workers: Workers,
    /// A thread of its own for updates, which leaves the others to queries.
    /// A store that is only read has none.
    updates: Option<Workers>,
    /// What the database derives by.
    pub reasoning: Option<Config>,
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
        let updates = disk.as_ref().map(|_| Workers::start(code, 1)).transpose()?;
        let workers = Workers::start(code, workers)?;
        let version = Version::new(opened.data);
        let (pending, reasoning) = (opened.pending, opened.reasoning);
        let version = if pending.is_empty() {
            version
        } else {
            workers.run(move |session| Ok(session.change(&version, &pending)?.0))?
        };
        let mut engine = Self {
            workers,
            updates,
            reasoning,
            version: RwLock::new(version),
            writer: Mutex::new(disk),
            dir,
        };
        // A database of the earlier format gets a log of the current one
        // before anything is added to it.
        let earlier = engine
            .writer
            .lock()
            .is_ok_and(|w| w.as_ref().is_some_and(|d| !d.current()));
        if earlier {
            engine.save(&engine.workers)?;
        }
        // Other rules derive other quads.
        if let Some(config) = &engine.reasoning
            && config.rules != config.digest()?
        {
            let config = Config::new(&config.profile, config.shared.clone(), config.limit)?;
            engine.set_reasoning(Some(config))?;
        }
        Ok(engine)
    }
    /// Derive everything again, and keep the result if the store is written to.
    pub fn set_reasoning(&mut self, reasoning: Option<Config>) -> R<()> {
        let version = self.version();
        let config = reasoning.clone();
        let new = self.write(move |session| session.rederive(&version, config.as_ref()))?;
        self.publish(new);
        self.reasoning = reasoning;
        let mut writer = self.writer.lock().map_err(|_| "an update failed")?;
        let Some(disk) = writer.as_mut() else {
            return Ok(());
        };
        disk.set_reasoning(self.reasoning.clone());
        drop(writer);
        self.save(&self.workers)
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
    /// Run on the thread for updates.
    pub fn write<T: Send + 'static>(
        &self,
        work: impl FnOnce(&mut Session) -> R<T> + Send + 'static,
    ) -> R<T> {
        self.updates.as_ref().unwrap_or(&self.workers).run(work)
    }

    /// Replace the parts of the current store that `merged` was made from.
    /// Commits only add parts at the end, so the others are still there.
    fn swapped(&self, from: usize, to: usize, merged: Vec<Part>, stack: Stack) -> R<Data> {
        let mut data = (*self.version().data).clone();
        let merged = merged.into_iter().filter(|p| !p.is_empty());
        stack.of_mut(&mut data).splice(from..to, merged);
        Data::new(data.terms, data.layers, data.derived, data.helpers)
    }
    /// Merge small parts in memory. True when there was something to do.
    fn tidy(&self, worker: &Workers) -> R<bool> {
        let mut done = false;
        for stack in Stack::ALL {
            let data = self.version().data;
            let parts = stack.of(&data);
            let base = unsaved(parts);
            let to = parts.len();
            let from = base + merge_from(&sizes(&parts[base..]), SMALL);
            if to - from < 2 {
                continue;
            }
            let old = parts[from..].to_vec();
            let merged = worker.run(move |session| session.join(&old, stack))?;
            let _writer = self.writer.lock().map_err(|_| "an update failed")?;
            self.publish(Version::new(self.swapped(from, to, vec![merged], stack)?));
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
            let kinds = Stack::ALL.map(Stack::kind);
            (self.version(), log, disk.names(&kinds))
        };
        let data = version.data;
        let mut made = vec![];
        let mut sums = BTreeMap::new();
        for (stack, name) in Stack::ALL.into_iter().zip(&names) {
            let parts = stack.of(&data);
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
                worker.run(move |session| session.join(&old, stack))?
            };
            let part = if part.is_empty() {
                vec![]
            } else {
                sums.insert(name.clone(), disk::write_part(&self.dir, name, &part.tree)?);
                vec![disk::reopen(&self.dir, name, stack == Stack::Terms)?]
            };
            made.push((from, to, part, stack));
        }
        let mut writer = self.writer.lock().map_err(|_| "an update failed")?;
        let disk = writer.as_mut().ok_or("the store is open for reading")?;
        for (from, to, part, stack) in made {
            self.publish(Version::new(self.swapped(from, to, part, stack)?));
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
    pub fn import(&self, mut delta: Delta) -> R<()> {
        let version = self.version();
        let reasoning = self.reasoning.clone();
        let new =
            self.write(move |session| session.apply(&version, &mut delta, reasoning.as_ref()))?;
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
