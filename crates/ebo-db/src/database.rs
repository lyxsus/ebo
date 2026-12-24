//! A database opened by a program.
use crate::{
    R,
    disk::Disk,
    engine::{self, Code, Engine},
    exec::{self, Answer},
};
use std::{
    fmt,
    path::{Path, PathBuf},
};

/// What went wrong, in words.
#[derive(Debug)]
pub struct Error(String);
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Error {}
fn said<T>(found: R<T>) -> Result<T, Error> {
    found.map_err(|e| Error(e.to_string()))
}

/// How to open a database.
#[derive(Clone, Debug)]
pub struct Options {
    /// Never write. Without this, a database that is not there is made.
    pub read_only: bool,
    /// The default graph is the union of all graphs.
    pub union_default_graph: bool,
    /// Queries see derived facts.
    pub inference: bool,
    /// How many queries can run at once.
    pub workers: usize,
    /// Move commits from the log into files once it has this many bytes.
    pub log_limit: u64,
    /// Run the Ebo files of this directory, not the ones built in.
    pub program: Option<PathBuf>,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            read_only: false,
            union_default_graph: false,
            inference: true,
            workers: 1,
            log_limit: engine::LOG_LIMIT,
            program: None,
        }
    }
}

/// An open database. Threads may share it.
///
/// Every query sees what any program has committed before it started. An
/// update waits while another program commits, and counts once it returns.
pub struct Database {
    engine: Engine,
    options: Options,
}
impl Database {
    /// Open the database in a directory, or make an empty one there.
    pub fn open(dir: impl AsRef<Path>) -> Result<Self, Error> {
        Self::open_with(dir, Options::default())
    }
    pub fn open_with(dir: impl AsRef<Path>, options: Options) -> Result<Self, Error> {
        let dir = dir.as_ref();
        let open = || -> R<Engine> {
            if !options.read_only {
                Disk::create(dir)?;
            }
            let code = Code(options.program.clone());
            Engine::open(&code, dir, !options.read_only, options.workers.max(1))
        };
        Ok(Self {
            engine: said(open())?,
            options,
        })
    }
    /// Run a SPARQL query.
    pub fn query(&self, sparql: &str) -> Result<Answer, Error> {
        said(self.try_query(sparql))
    }
    fn try_query(&self, sparql: &str) -> R<Answer> {
        let query = exec::parse(sparql, None)?;
        if self.engine.refresh()? {
            self.engine.maintain_now(u64::MAX);
        }
        let version = self.engine.version();
        let scope = exec::Scope {
            union: self.options.union_default_graph,
            stated: !self.options.inference,
        };
        self.engine
            .run(move |session| exec::answer(session, &version, &query, None, scope))
    }
    /// Run a SPARQL update. Either all of its operations happen or none.
    pub fn update(&self, sparql: &str) -> Result<(), Error> {
        said(exec::update(
            &self.engine,
            sparql,
            None,
            None,
            self.options.union_default_graph,
        ))?;
        self.engine.maintain_now(self.options.log_limit);
        Ok(())
    }
}
