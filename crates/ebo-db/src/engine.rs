//! Threads that run the Ebo program. Each prepares it once and shares the
//! immutable columns of the store with the others. One more thread merges the
//! layers that commits leave behind.
use crate::sparql::{Parsed, QueryDataset};
use crate::{
    R,
    data::{self, Data, Part, Tree},
    disk::{self, Disk, Held, Lock, News},
    exec::Scope,
    load::{Delta, Loader, Row},
    plan,
    reason::Config,
};
use ebo_modules::{Program, Source};
use ebo_runtime::program::{Caller, Value, offline_calls};
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{
        Arc, Mutex, MutexGuard, RwLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
};

macro_rules! sources {
    ($($name:literal),*) => {
        [$(($name, include_str!(concat!("../../../integration/database/", $name)))),*]
    };
}
const SOURCES: [(&str, &str); 11] = sources!(
    "main.ebo",
    "store.ebo",
    "table.ebo",
    "match.ebo",
    "terms.ebo",
    "expression.ebo",
    "group.ebo",
    "sparql.ebo",
    "reason.ebo",
    "same.ebo",
    "plan.ebo"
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
    /// Give the new terms of what was read their final numbers, which follow
    /// the store's in the order of their texts.
    pub fn number(&mut self, delta: &mut Delta) -> R<()> {
        let first = Value::Integer(i64::try_from(delta.first)?);
        let keys = Value::List(
            delta
                .terms
                .iter()
                .map(|t| Value::String((&**t).into()))
                .collect(),
        );
        let raw = plan::record([
            ("keys", keys),
            ("first", first),
            ("added", quads(&delta.added)?.value()),
            ("removed", quads(&delta.removed)?.value()),
        ]);
        let found = self.call("number", vec![raw])?;
        let found = Tree::of(&found)?;
        let Tree::Cells(order) = found.get("order")? else {
            return Err("number returned an unexpected shape".into());
        };
        let mut terms = std::mem::take(&mut delta.terms);
        delta.terms = data::cells(order)
            .into_iter()
            .map(|i| Ok(std::mem::take(&mut terms[usize::try_from(i)?])))
            .collect::<R<_>>()?;
        delta.added = rows(&columns(found.get("added")?)?);
        delta.removed = rows(&columns(found.get("removed")?)?);
        Ok(())
    }
    /// The store with a number for every term of the rules. `delta` gains the
    /// ones it lacked.
    fn numbered(&mut self, version: Version, config: &Config, delta: &mut Delta) -> R<Version> {
        let mut loader = Loader::new(&version.data);
        for name in config.names()? {
            loader.name(&name)?;
        }
        let mut added = loader.finish()?;
        self.number(&mut added)?;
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
    /// What these quads owe to groups of equal things.
    pub fn originals(&mut self, version: &Version, config: &Config, asked: &[Row]) -> R<Originals> {
        let store = self.store(version);
        let inference = config.request(false, number(&version.data.texts))?;
        let goals = quads(asked)?;
        let found = self.call("originals", vec![store, inference, goals.value()])?;
        let made = Tree::of(&found)?;
        let cells = |name: &str| match made.get(name)? {
            Tree::Cells(t) => R::Ok(data::cells(t)),
            _ => Err("originals returned an unexpected shape".into()),
        };
        let found = rows(&columns(made.get("quads")?)?);
        let goals = cells("goal")?.into_iter().map(usize::try_from);
        Ok(Originals {
            same: cells("same")?.into_iter().map(|s| s > 0).collect(),
            copies: goals
                .zip(found)
                .zip(cells("stated")?)
                .map(|((goal, row), stated)| Ok((goal?, row, stated > 0)))
                .collect::<R<_>>()?,
        })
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
    /// Where the parts to merge start, among parts of these sizes.
    fn merge_from(&mut self, sizes: &[usize], small: usize) -> R<usize> {
        let number = |n: usize| R::Ok(Value::Integer(i64::try_from(n)?));
        let sizes = sizes.iter().map(|s| number(*s)).collect::<R<Vec<_>>>()?;
        let found = self.call("mergeFrom", vec![Value::List(sizes.into()), number(small)?])?;
        match found {
            Value::Integer(from) => Ok(usize::try_from(from)?),
            _ => Err("mergeFrom returned no number".into()),
        }
    }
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
        let [rep, same] = equality(&version.data.texts)?;
        let found = self.call(
            "outgoing",
            vec![
                store,
                ids,
                Value::Bool(scope.union),
                Value::Bool(scope.stated),
                Value::Integer(rep),
                Value::Integer(same),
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
        tree: &Parsed,
        dataset: Option<&QueryDataset>,
        scope: Scope,
        base: Option<&str>,
    ) -> R<Rows> {
        let equality = equality(&version.data.texts)?;
        let mut planned = match self.call(
            "plan",
            vec![
                tree.value(),
                Value::String(base.unwrap_or("").into()),
            ],
        )? {
            Value::Record(planned) => planned,
            _ => return Err("plan returned no record".into()),
        };
        let node = match planned.remove("node") {
            Some(node) => node,
            None => {
                return Err(match planned.get("error") {
                    Some(Value::String(why)) => why.to_string().into(),
                    _ => "plan returned no plan".into(),
                });
            }
        };
        let request = plan::request(node, dataset, scope.union, scope.stated, equality)?;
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

/// See `originals` of reason.ebo.
pub struct Originals {
    /// For each quad, whether it follows from a group alone.
    pub same: Vec<bool>,
    /// Facts that a quad is another name for: which quad, the fact, and
    /// whether it is stated.
    pub copies: Vec<(usize, Row, bool)>,
}

/// A conclusion of a rule and the premises that give it.
pub struct Way {
    pub rule: usize,
    pub graph: i64,
    pub head: [i64; 3],
    pub premises: Vec<[i64; 3]>,
}

/// The numbers that the store has for the predicate of its map facts and for
/// `owl:sameAs`, or -2. See same.ebo.
fn equality(texts: &ebo_runtime::program::Stores) -> R<[i64; 2]> {
    let number = |name: &str| -> R<i64> {
        let key = data::key(&oxrdf::NamedNode::new(name)?.into())?;
        Ok(texts.find(&key)?.map_or(-2, |id| id as i64))
    };
    Ok([number(crate::reason::REP)?, number(crate::reason::SAME)?])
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
    /// A thread of its own for updates and for reading what others wrote,
    /// which leaves the others to queries.
    updates: Option<Workers>,
    /// What the database derives by.
    reasoning: RwLock<Option<Config>>,
    version: RwLock<Version>,
    /// What this program has read of the files. A thread that needs a file lock
    /// too takes that one first.
    disk: Mutex<Disk>,
    writable: bool,
    /// Set while an update of this program holds `disk`.
    updating: AtomicBool,
    /// How often the store was read afresh, which moves all of its parts.
    reloads: AtomicU64,
    dir: PathBuf,
}

/// The right to add commits, with everything that others committed read.
pub struct Writing<'a> {
    disk: MutexGuard<'a, Disk>,
    updating: &'a AtomicBool,
    _lock: Lock,
}
impl Drop for Writing<'_> {
    fn drop(&mut self) {
        self.updating.store(false, Ordering::Release);
    }
}

impl Engine {
    /// Serve what is in the files and logs.
    pub fn start(
        code: &Code,
        dir: PathBuf,
        (disk, opened): (Disk, disk::Opened),
        writable: bool,
        workers: usize,
    ) -> R<Self> {
        code.link()?;
        let updates = (writable || workers > 1)
            .then(|| Workers::start(code, 1))
            .transpose()?;
        let workers = Workers::start(code, workers)?;
        let version = Version::new(opened.data);
        let (pending, reasoning) = (opened.pending, opened.reasoning);
        let version = if pending.is_empty() {
            version
        } else {
            workers.run(move |session| Ok(session.change(&version, &pending)?.0))?
        };
        Ok(Self {
            workers,
            updates,
            reasoning: RwLock::new(reasoning),
            version: RwLock::new(version),
            disk: Mutex::new(disk),
            writable,
            updating: AtomicBool::new(false),
            reloads: AtomicU64::new(0),
            dir,
        })
    }
    /// Read a database that there is.
    pub fn open(code: &Code, dir: &std::path::Path, writable: bool, workers: usize) -> R<Self> {
        let found = Disk::open(dir)?.ok_or_else(|| format!("no database in {}", dir.display()))?;
        let engine = Self::start(code, dir.to_owned(), found, writable, workers)?;
        if writable {
            engine.bring_up_to_date()?;
        }
        Ok(engine)
    }
    /// What a writer does first to files that an older build left.
    fn bring_up_to_date(&self) -> R<()> {
        // Other rules derive other quads.
        let outdated = |engine: &Self| -> R<bool> {
            let other = match engine.reasoning() {
                Some(config) => config.rules != config.digest()?,
                None => false,
            };
            Ok(other || !engine.disk()?.current())
        };
        if !outdated(self)? {
            return Ok(());
        }
        let merge = disk::lock(&self.dir, Held::Manifest)?;
        let mut writing = self.lock_log()?;
        if !outdated(self)? {
            return Ok(());
        }
        let config = self
            .reasoning()
            .map(|c| Config::new(&c.profile, c.shared, c.limit))
            .transpose()?;
        self.rederive_holding(&merge, &mut writing, config)
    }
    /// Derive everything again by these rules, and keep the result.
    pub fn set_reasoning(&self, reasoning: Option<Config>) -> R<()> {
        let merge = disk::lock(&self.dir, Held::Manifest)?;
        let mut writing = self.lock_log()?;
        self.rederive_holding(&merge, &mut writing, reasoning)
    }
    fn rederive_holding(
        &self,
        merge: &Lock,
        writing: &mut Writing,
        reasoning: Option<Config>,
    ) -> R<()> {
        let version = self.version();
        let config = reasoning.clone();
        let new = self.write(move |session| session.rederive(&version, config.as_ref()))?;
        self.publish(new);
        self.set_rules(reasoning.clone());
        writing.disk.set_reasoning(reasoning);
        // Saving also turns a log of the earlier format into a current one.
        self.save_holding(merge, &mut writing.disk, &self.workers)
    }
    pub fn reasoning(&self) -> Option<Config> {
        match self.reasoning.read() {
            Ok(r) => r.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        }
    }
    fn set_rules(&self, new: Option<Config>) {
        match self.reasoning.write() {
            Ok(mut r) => *r = new,
            Err(poisoned) => *poisoned.into_inner() = new,
        }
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
    fn disk(&self) -> R<MutexGuard<'_, Disk>> {
        Ok(self.disk.lock().map_err(|_| "an earlier update failed")?)
    }
    /// Show what other programs have committed. True when there was anything.
    pub fn refresh(&self) -> R<bool> {
        // While this program writes, no other can.
        if self.updating.load(Ordering::Acquire) {
            return Ok(false);
        }
        let mut disk = self.disk()?;
        self.catch_up(&mut disk)
    }
    fn catch_up(&self, disk: &mut Disk) -> R<bool> {
        let (version, pending) = match disk.news()? {
            News::Nothing => return Ok(false),
            News::Commits(commits) => {
                let version = self.version();
                let pending = Delta::joined(commits)?.after(version.data.texts.len())?;
                (version, pending)
            }
            News::Reload(opened) => {
                self.reloads.fetch_add(1, Ordering::Relaxed);
                self.set_rules(opened.reasoning);
                (Version::new(opened.data), opened.pending)
            }
        };
        let applied = self.write(move |session| Ok(session.change(&version, &pending)?.0));
        match applied {
            Ok(version) => {
                self.publish(version);
                Ok(true)
            }
            // What was read is not shown, so read it all again next time.
            Err(e) => {
                disk.forget();
                Err(e)
            }
        }
    }
    /// Wait for the right to commit.
    pub fn writing(&self) -> R<Writing<'_>> {
        if !self.writable {
            return Err("the store is open for reading".into());
        }
        let writing = self.lock_log()?;
        if let Some(config) = self.reasoning()
            && config.rules != config.digest()?
        {
            return Err(
                "another build of ebo-db changed the rules; open the database again".into(),
            );
        }
        if !writing.disk.current() {
            return Err("the log has an older format; open the database again".into());
        }
        Ok(writing)
    }
    fn lock_log(&self) -> R<Writing<'_>> {
        let lock = disk::lock(&self.dir, Held::Log)?;
        let mut disk = self.disk()?;
        self.catch_up(&mut disk)?;
        // Only now may queries go ahead without looking.
        self.updating.store(true, Ordering::Release);
        Ok(Writing {
            disk,
            updating: &self.updating,
            _lock: lock,
        })
    }
    /// Make a change last, then show it to new queries.
    pub fn commit(&self, writing: &mut Writing, version: Version, delta: &Delta) -> R<()> {
        writing.disk.append(delta)?;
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
            let reloads = self.reloads.load(Ordering::Relaxed);
            let data = self.version().data;
            let parts = stack.of(&data);
            let base = unsaved(parts);
            let to = parts.len();
            let newer = sizes(&parts[base..]);
            let from = base + worker.run(move |session| session.merge_from(&newer, SMALL))?;
            if to - from < 2 {
                continue;
            }
            let old = parts[from..].to_vec();
            let merged = worker.run(move |session| session.join(&old, stack))?;
            let _disk = self.disk()?;
            // Another thread may have merged these or read the files afresh.
            let same = reloads == self.reloads.load(Ordering::Relaxed)
                && stack
                    .of(&self.version().data)
                    .get(from..to)
                    .is_some_and(|now| {
                        now.iter()
                            .zip(&stack.of(&data)[from..to])
                            .all(|(a, b)| Arc::ptr_eq(&a.tree, &b.tree))
                    });
            if same {
                self.publish(Version::new(self.swapped(from, to, vec![merged], stack)?));
                done = true;
            }
        }
        Ok(done)
    }
    /// Put everything so far into files, merged with older files where that
    /// pays off, and start a new log. Others may commit while the files are
    /// written.
    fn save(&self, merge: &Lock, worker: &Workers) -> R<()> {
        let work = {
            let mut writing = self.lock_log()?;
            self.begin_save(&mut writing.disk)?
        };
        let made = self.write_files(work, worker)?;
        let mut disk = self.disk()?;
        self.finish_save(merge, &mut disk, made)
    }
    /// The same while holding the lock of the log throughout.
    fn save_holding(&self, merge: &Lock, disk: &mut Disk, worker: &Workers) -> R<()> {
        let work = self.begin_save(disk)?;
        let made = self.write_files(work, worker)?;
        self.finish_save(merge, disk, made)
    }
    fn begin_save(&self, disk: &mut Disk) -> R<Saving> {
        let log = disk.rotate()?;
        let kinds = Stack::ALL.map(Stack::kind);
        Ok(Saving {
            reloads: self.reloads.load(Ordering::Relaxed),
            version: self.version(),
            log,
            names: disk.names(&kinds),
        })
    }
    fn write_files(&self, work: Saving, worker: &Workers) -> R<Saved> {
        let data = work.version.data;
        let mut made = vec![];
        let mut sums = BTreeMap::new();
        for (stack, name) in Stack::ALL.into_iter().zip(&work.names) {
            let parts = stack.of(&data);
            let to = parts.len();
            let base = unsaved(parts);
            if base == to {
                continue;
            }
            let all = sizes(parts);
            let from = base.min(worker.run(move |session| session.merge_from(&all, 0))?);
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
        Ok(Saved {
            reloads: work.reloads,
            made,
            sums,
            log: work.log,
        })
    }
    /// Only the holder of the lock of the manifest changes the files, so the
    /// parts are where `begin_save` saw them, unless a commit was taken back.
    fn finish_save(&self, _merge: &Lock, disk: &mut Disk, saved: Saved) -> R<()> {
        if saved.reloads != self.reloads.load(Ordering::Relaxed) {
            return Err("the database was read afresh while it was being saved".into());
        }
        for (from, to, part, stack) in saved.made {
            self.publish(Version::new(self.swapped(from, to, part, stack)?));
        }
        disk.adopt(&self.version().data, &saved.sums, saved.log)
    }
    /// Merge what commits left behind: into files once the log has `limit`
    /// bytes, unless another is doing that, and in memory before.
    fn maintain(&self, worker: &Workers, limit: u64) -> R<()> {
        if self.writable
            && self.disk()?.log_size() >= limit
            && let Some(merge) = disk::try_lock(&self.dir, Held::Manifest)?
        {
            return self.save(&merge, worker);
        }
        self.tidy(worker).map(drop)
    }
    /// The same on this thread's time, for a program with no thread of its own
    /// for it. The log still has everything, so a failed merge loses nothing.
    pub fn maintain_now(&self, limit: u64) {
        if let Err(e) = self.maintain(&self.workers, limit) {
            eprintln!("ebo-db: merging failed: {e}");
        }
    }
    /// Start the thread that merges. Send to it after each commit.
    pub fn upkeep(self: &Arc<Self>, code: &Code, limit: u64) -> R<mpsc::Sender<()>> {
        let worker = Workers::start(code, 1)?;
        let (wake, woken) = mpsc::channel::<()>();
        let engine = self.clone();
        std::thread::spawn(move || {
            while woken.recv().is_ok() {
                while woken.try_recv().is_ok() {}
                if let Err(e) = engine.maintain(&worker, limit) {
                    eprintln!("ebo-db: merging failed: {e}");
                }
            }
        });
        Ok(wake)
    }
}

struct Saving {
    reloads: u64,
    version: Version,
    log: u64,
    names: Vec<Arc<str>>,
}
struct Saved {
    reloads: u64,
    made: Vec<(usize, usize, Vec<Part>, Stack)>,
    sums: BTreeMap<Arc<str>, String>,
    log: u64,
}

/// The right to replace what is in a database: both of its locks.
pub struct Exclusive {
    merge: Lock,
    _log: Lock,
}
pub fn exclusive(dir: &std::path::Path) -> R<Exclusive> {
    Ok(Exclusive {
        merge: disk::lock(dir, Held::Manifest)?,
        _log: disk::lock(dir, Held::Log)?,
    })
}

/// Add quads in bulk. They go straight into files. Without `keep` they replace
/// what is there. `make` reads them, given the store that they join.
pub fn import(
    code: &Code,
    dir: &std::path::Path,
    keep: bool,
    make: impl FnOnce(&Data) -> R<Delta>,
) -> R<Engine> {
    Disk::create(dir)?;
    import_holding(code, dir, exclusive(dir)?, keep, make)
}
pub fn import_holding(
    code: &Code,
    dir: &std::path::Path,
    held: Exclusive,
    keep: bool,
    make: impl FnOnce(&Data) -> R<Delta>,
) -> R<Engine> {
    let found = if keep {
        Disk::open(dir)?.ok_or("the database is gone")?
    } else {
        Disk::empty(dir)?
    };
    let engine = Engine::start(code, dir.to_owned(), found, true, 1)?;
    let version = engine.version();
    let mut delta = make(&version.data)?;
    let reasoning = engine.reasoning();
    // Rules that changed since derive everything again, below.
    let outdated = match &reasoning {
        Some(config) => config.rules != config.digest()?,
        None => false,
    };
    let new = engine.write(move |session| {
        session.number(&mut delta)?;
        session.apply(&version, &mut delta, reasoning.as_ref())
    })?;
    engine.publish(new);
    {
        let mut disk = engine.disk()?;
        engine.save_holding(&held.merge, &mut disk, &engine.workers)?;
    }
    drop(held);
    if outdated {
        engine.bring_up_to_date()?;
    }
    Ok(engine)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merging_starts_where_the_newer_parts_weigh_enough() {
        let worker = Workers::start(&Code(None), 1).unwrap();
        let from = |sizes: &[usize], small| {
            let sizes = sizes.to_vec();
            worker
                .run(move |session| session.merge_from(&sizes, small))
                .unwrap()
        };
        assert_eq!(from(&[], 0), 0);
        assert_eq!(from(&[100, 24], 0), 2);
        assert_eq!(from(&[100, 25], 0), 0);
        assert_eq!(from(&[1000, 90, 20, 5], 0), 1);
        assert_eq!(from(&[1000, 1, 1], 2000), 0);
        // However many small commits there are, few parts remain.
        let mut parts: Vec<usize> = vec![];
        for _ in 0..5000 {
            parts.push(1);
            let start = from(&parts, SMALL);
            let merged = parts.drain(start..).sum();
            if merged > 0 {
                parts.push(merged);
            }
            assert!(parts.len() < 6);
        }
    }
}
