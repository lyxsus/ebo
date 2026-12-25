//! An RDF database whose store and query engine are written in Ebo, for use
//! inside a program. Many programs may use one database at once, next to an
//! `ebo-db serve` that runs on it.
//!
//! ```no_run
//! let db = ebo_db::Database::open("data.db")?;
//! db.update("INSERT DATA { <http://ex/a> <http://ex/p> 1 }")?;
//! let found = db.query("SELECT * { ?s ?p ?o }")?;
//! # Ok::<(), ebo_db::Error>(())
//! ```
//!
//! Other languages use the C interface in `include/ebo_db.h`.
mod cli;
mod data;
mod database;
mod disk;
mod engine;
mod exec;
pub mod ffi;
mod load;
mod plan;
mod reason;
mod server;
mod sparql;
mod values;
mod why;

#[doc(hidden)]
pub use cli::main as command;
pub use database::{Database, Error, Options};
pub use exec::{Answer, Wanted};
pub use oxrdf;
pub use oxrdfio::RdfFormat;
pub use sparesults::QueryResultsFormat;

pub(crate) type R<T> = Result<T, Box<dyn std::error::Error>>;
