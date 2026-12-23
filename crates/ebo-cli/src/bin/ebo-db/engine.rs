//! Threads that run the Ebo program. Each prepares it once and shares the
//! immutable columns of the store with the others.
use crate::{
    R,
    data::{self, Data, Loader},
    plan::Planner,
};
use ebo_modules::{Program, Source};
use ebo_runtime::program::{Caller, Value, offline_calls};
use spargebra::algebra::{GraphPattern, QueryDataset};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, RwLock, mpsc},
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

/// The store as it stands, with a number that changes with every update.
#[derive(Clone)]
pub struct Version {
    pub number: u64,
    pub data: Arc<Data>,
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
}

impl Session<'_, '_> {
    fn call(&mut self, name: &str, args: Vec<Value>) -> R<Value> {
        Ok((self.call)(name, args).map_err(|e| e.to_string())?)
    }
    pub fn build(&mut self, loader: Loader) -> R<Data> {
        let raw = loader.columns()?;
        Data::from_value(self.call("build", vec![raw])?)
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
        let store = match &self.store {
            Some((number, value)) if *number == version.number => value.clone(),
            _ => {
                let value = version.data.value()?;
                self.store = Some((version.number, value.clone()));
                value
            }
        };
        let Value::Record(mut answer) = self.call("answer", vec![store, request])? else {
            return Err("answer returned no record".into());
        };
        let bad = || "answer returned an unexpected shape";
        let size = match answer.get("size") {
            Some(Value::Integer(n)) => usize::try_from(*n)?,
            _ => return Err(bad().into()),
        };
        let mut reader = version.data.reader()?;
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

pub struct Engine {
    jobs: mpsc::Sender<Job>,
    version: RwLock<Version>,
    /// Held by the one update that may run.
    pub writer: Mutex<()>,
}
impl Engine {
    pub fn start(code: &Code, data: Data, workers: usize) -> R<Self> {
        code.link()?;
        let (jobs, queue) = mpsc::channel::<Job>();
        let queue = Arc::new(Mutex::new(queue));
        let (ready, started) = mpsc::channel();
        for _ in 0..workers {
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
        for _ in 0..workers {
            started.recv()??;
        }
        Ok(Self {
            jobs,
            version: RwLock::new(Version {
                number: 0,
                data: Arc::new(data),
            }),
            writer: Mutex::new(()),
        })
    }
    pub fn version(&self) -> Version {
        match self.version.read() {
            Ok(v) => v.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        }
    }
    pub fn replace(&self, data: Data, dir: &Path) -> R<()> {
        data.save(dir)?;
        let mut version = self
            .version
            .write()
            .map_err(|_| "the store lock is poisoned")?;
        *version = Version {
            number: version.number + 1,
            data: Arc::new(data),
        };
        Ok(())
    }
    /// Run on a worker and wait for the result.
    pub fn run<T: Send + 'static>(
        &self,
        work: impl FnOnce(&mut Session) -> Result<T, String> + Send + 'static,
    ) -> R<T> {
        let (reply, result) = mpsc::channel();
        self.jobs
            .send(Box::new(move |session| drop(reply.send(work(session)))))
            .map_err(|_| "no worker is running")?;
        Ok(result
            .recv()
            .map_err(|_| "the query failed unexpectedly")??)
    }
}
