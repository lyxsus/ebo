//! Single-directory append-only assertion journal. A committed record is a
//! self-contained text delta, never an index, process pointer or executable.
//! The host supplies the bytes. Replay cannot consult the original paths.
use crate::{reason::Fault, view::Data};
use oxrdf::{GraphName, NamedNode};
use rdfx_modules::content_id;
use serde::{Deserialize, Serialize};
use std::{
    cell::RefCell,
    collections::HashMap,
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    rc::Rc,
};

pub const FORMAT: &str = "rdfx-journal/1";
const MAX_BYTES: u64 = 64 * 1024 * 1024;
type Result<T> = std::result::Result<T, Fault>;
fn err(e: impl std::fmt::Display) -> Fault {
    Fault::new("J002", e.to_string())
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Document {
    pub label: String,
    pub text: String,
}
impl Document {
    pub fn new(label: impl Into<String>, text: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            text: text.into(),
        }
    }
    fn load(&self, id: &str) -> Result<Data> {
        if !self.label.ends_with(".rdfx") && !self.label.ends_with(".ttl") {
            return Err(err("expected .rdfx or .ttl data"));
        }
        let mut data = Data::load(&self.label, self.text.as_bytes()).map_err(err)?;
        data.source = format!("{} revision {id}", data.source);
        Ok(data)
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Edit {
    pub graph: Option<String>,
    pub remove: Option<Document>,
    pub add: Option<Document>,
}
impl Edit {
    fn apply(self, prev: &Data, id: &str, store: &Store) -> Result<Data> {
        if self.remove.is_none() && self.add.is_none() {
            return Err(err("empty edit"));
        }
        let name = match self.graph {
            None => GraphName::DefaultGraph,
            Some(iri) => GraphName::NamedNode(NamedNode::new(iri).map_err(err)?),
        };
        let mut data = if let Some(doc) = self.remove {
            let delta = doc.load(id)?;
            if delta.dataset.blank_count() != 0 {
                return Err(err("blank labels cannot address a prior document scope"));
            }
            prev.remove(&name, &delta).map_err(err)?
        } else {
            prev.clone()
        };
        if let Some(doc) = self.add {
            data = data.add(&name, &store.input(&doc, id)?).map_err(err)?;
        }
        // Avoid a growing nest of concatenated display labels. Individual
        // assertion origins are kept separately from this snapshot ID.
        data.source = format!("journal@{id}");
        Ok(data)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    format: String,
    sequence: u64,
    base: Option<String>,
    name: String,
    change: Change,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Change {
    Initial(Document),
    Edit(Edit),
    Intent {
        id: String,
        digest: String,
        edit: Edit,
    },
}

#[derive(Clone)]
pub struct Revision {
    pub id: String,
    pub sequence: u64,
    pub name: String,
    pub data: Rc<Data>,
    pub(crate) completion: Option<(String, String)>,
}
impl Change {
    fn format(&self) -> &'static str {
        if matches!(self, Self::Intent { .. }) {
            "rdfx-journal/2"
        } else {
            FORMAT
        }
    }
}
impl Record {
    fn apply(self, id: String, previous: Option<&Revision>, store: &Store) -> Result<Revision> {
        let completion = match &self.change {
            Change::Intent { id, digest, .. } => Some((id.clone(), digest.clone())),
            _ => None,
        };
        if self.format != self.change.format() {
            return Err(err("unsupported journal format"));
        }
        if self.sequence != previous.map_or(0, |r| r.sequence + 1)
            || self.base.as_ref() != previous.map(|r| &r.id)
        {
            return Err(err("broken journal ancestry"));
        }
        if self.name.trim().is_empty() || self.name.len() > 256 {
            return Err(err("expected an edit name up to 256 bytes"));
        }
        let data = match (previous, self.change) {
            (None, Change::Initial(doc)) => store.input(&doc, &id)?,
            (Some(prev), Change::Edit(edit) | Change::Intent { edit, .. }) => {
                edit.apply(&prev.data, &id, store)?
            }
            _ => return Err(err("expected a single initial snapshot followed by edits")),
        };
        Ok(Revision {
            id,
            sequence: self.sequence,
            name: self.name,
            data: Rc::new(data),
            completion,
        })
    }
}

/// An explicitly opened directory. A writer holds the OS file lock from
/// the base check through publication. No lock ticket survives a process.
pub struct Store {
    dir: PathBuf,
    // Keep scopes stable across reads through this handle. A separate
    // handle decodes an independent dataset, including its list cells.
    scoped: RefCell<HashMap<String, Data>>,
}

impl Store {
    pub fn at(path: impl AsRef<Path>) -> Self {
        Self {
            dir: path.as_ref().to_owned(),
            scoped: RefCell::default(),
        }
    }
    fn input(&self, doc: &Document, id: &str) -> Result<Data> {
        if let Some(data) = self.scoped.borrow().get(id) {
            return Ok(data.clone());
        }
        let data = doc.load(id)?;
        if data.dataset.blank_count() > 0 {
            self.scoped.borrow_mut().insert(id.into(), data.clone());
        }
        Ok(data)
    }

    pub fn initialize(&self, doc: Document) -> Result<Revision> {
        fs::create_dir_all(&self.dir).map_err(err)?;
        self.commit(None, "initial", Change::Initial(doc))
    }
    pub fn apply(&self, base: &str, name: &str, edit: Edit) -> Result<Revision> {
        self.commit(Some(base), name, Change::Edit(edit))
    }
    pub(crate) fn apply_intent(
        &self,
        base: &str,
        id: String,
        digest: String,
        edit: Edit,
    ) -> Result<Revision> {
        self.commit(
            Some(base),
            "approved intent",
            Change::Intent { id, digest, edit },
        )
    }
    fn files(&self) -> Result<Vec<PathBuf>> {
        let mut files = Vec::new();
        for file in fs::read_dir(&self.dir).map_err(err)? {
            let file = file.map_err(err)?;
            if file.path().extension().is_some_and(|ext| ext == "json") {
                if !file.file_type().map_err(err)?.is_file() {
                    return Err(err("journal expects regular files"));
                }
                files.push(file.path());
            }
        }
        files.sort();
        Ok(files)
    }
    /// Validate the whole committed prefix and rebuild from original
    /// assertions. Callers may keep selected immutable revisions.
    pub fn replay(&self, mut visit: impl FnMut(&Revision) -> Result<()>) -> Result<Revision> {
        self.read(&mut visit)?
            .ok_or_else(|| err("uninitialized journal"))
    }
    pub fn head(&self) -> Result<Revision> {
        self.replay(|_| Ok(()))
    }
    fn read(&self, visit: &mut impl FnMut(&Revision) -> Result<()>) -> Result<Option<Revision>> {
        let mut prev = None;
        for (n, path) in self.files()?.into_iter().enumerate() {
            if path.metadata().map_err(err)?.len() > MAX_BYTES {
                return Err(err("journal record exceeds 64 MiB"));
            }
            let bytes = fs::read(&path).map_err(err)?;
            let id = content_id(&bytes);
            if path != self.dir.join(filename(n as u64, &id)) {
                return Err(err("journal checksum or sequence mismatch"));
            }
            let record: Record = serde_json::from_slice(&bytes).map_err(err)?;
            let rev = record.apply(id, prev.as_ref(), self)?;
            visit(&rev)?;
            prev = Some(rev);
        }
        Ok(prev)
    }

    fn commit(&self, base: Option<&str>, name: &str, change: Change) -> Result<Revision> {
        self.publish(base, name, change, || {})
    }

    fn publish(
        &self,
        base: Option<&str>,
        name: &str,
        change: Change,
        before_publish: impl FnOnce(),
    ) -> Result<Revision> {
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(self.dir.join("writer.lock"))
            .map_err(err)?;
        lock.lock().map_err(err)?;
        let prior = self.read(&mut |_| Ok(()))?;
        if prior.as_ref().map(|r| r.id.as_str()) != base {
            return Err(Fault::new(
                "J003",
                "stale base revision. Read the current head before retrying",
            ));
        }
        let sequence = prior.as_ref().map_or(0, |prev| prev.sequence + 1);
        let record = Record {
            format: change.format().into(),
            sequence,
            base: base.map(str::to_owned),
            name: name.into(),
            change,
        };
        let bytes = serde_json::to_vec(&record).map_err(err)?;
        if bytes.len() as u64 > MAX_BYTES {
            return Err(err("journal record exceeds 64 MiB"));
        }
        let id = content_id(&bytes);
        let path = self.dir.join(filename(sequence, &id));
        let next = record.apply(id, prior.as_ref(), self)?;
        let mut staging = tempfile::Builder::new()
            .prefix(".pending-")
            .tempfile_in(&self.dir)
            .map_err(err)?;
        staging.write_all(&bytes).map_err(err)?;
        staging.as_file().sync_all().map_err(err)?;
        before_publish();
        // Publishing the immutable name is the commit point. Readers ignore
        // interrupted temporary files. A published malformed record is fatal.
        staging.persist_noclobber(path).map_err(err)?;
        sync_directory(&self.dir)?;
        Ok(next)
    }
}

fn filename(sequence: u64, id: &str) -> String {
    format!("{sequence:020}-{id}.json")
}

#[cfg(unix)]
fn sync_directory(dir: &Path) -> Result<()> {
    fs::File::open(dir).and_then(|f| f.sync_all()).map_err(|e| {
        err(format!(
            "commit visible, directory sync failed ({e}). Check the head"
        ))
    })
}

#[cfg(not(unix))]
fn sync_directory(_: &Path) -> Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    #[test]
    fn interrupted_writer_releases_lock_and_leaves_previous_head() {
        const DIR: &str = "RDFX_TEST_INTERRUPTED_WRITER_DIRECTORY";
        let insert = || Edit {
            add: Some(Document::new("edit.rdfx", "<urn:a> <urn:p> <urn:b>.")),
            ..Edit::default()
        };
        if let Some(path) = std::env::var_os(DIR) {
            let store = Store::at(path);
            let base = store.head().unwrap();
            store
                .publish(Some(&base.id), "crash", Change::Edit(insert()), || {
                    std::process::exit(73)
                })
                .unwrap();
            panic!("writer returned from simulated crash");
        }
        let tmp = tempfile::tempdir().unwrap();
        let store = Store::at(tmp.path());
        let base = store.initialize(Document::new("data.rdfx", "")).unwrap();
        let child = Command::new(std::env::current_exe().unwrap())
            .env(DIR, tmp.path())
            .args([
                "--exact",
                "store::tests::interrupted_writer_releases_lock_and_leaves_previous_head",
            ])
            .output()
            .unwrap();
        assert_eq!(child.status.code(), Some(73));
        assert!(
            fs::read_dir(tmp.path())
                .unwrap()
                .flatten()
                .any(|f| f.file_name().to_string_lossy().starts_with(".pending-"))
        );
        let recovered = Store::at(tmp.path());
        assert_eq!(recovered.head().unwrap().id, base.id);
        let next = recovered.apply(&base.id, "retry", insert()).unwrap();
        assert_eq!(next.sequence, 1);
        assert_eq!(next.data.dataset.triple_count(), 1);
    }
}
