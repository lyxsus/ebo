//! The files of a database. Term files and layers are never changed once
//! written. `CURRENT` names the manifest that lists them, and replacing it is
//! the one step that switches from old files to new ones. Commits since then
//! are in the logs, from the number in the manifest on.
//!
//! Many programs may use a database at once. `LOCK` is held to add a commit to
//! the log, and `MERGE` to change the manifest, each only for as long as that
//! takes. A program that holds both takes `MERGE` first. Reading takes
//! neither: `Disk::news` says what others have added since it last looked.
use crate::{
    R,
    data::{Data, Part, Tree},
    load::{Delta, OLD_FILE, Row},
    reason::Config,
};
use ebo_binary::{Archive, Bytes, digest};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions, TryLockError},
    io::{BufWriter, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::Arc,
};

const FORMAT: &str = "ebo.database.4";
/// The earlier format, which is still read. Its log records have no derived
/// quads and no checksum of their length. Writing turns it into the current one.
const PLAIN: &str = "ebo.database.3";
const CURRENT: &str = "CURRENT";
/// The length and a checksum come before each record of the log.
const HEAD: usize = 16;

#[derive(Clone, Serialize, Deserialize)]
struct Entry {
    file: String,
    sha256: String,
}
#[derive(Clone, Serialize, Deserialize)]
struct Manifest {
    format: String,
    /// Higher than the number of any file, except logs.
    next: u64,
    terms: Vec<Entry>,
    layers: Vec<Entry>,
    /// The first log with commits that the files may lack.
    log: u64,
    /// The layers of derived quads, and what they are derived by.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    derived: Vec<Entry>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    helpers: Vec<Entry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    reasoning: Option<Config>,
}
impl Manifest {
    fn empty() -> Self {
        Self {
            format: FORMAT.into(),
            next: 1,
            terms: vec![],
            layers: vec![],
            log: 1,
            derived: vec![],
            helpers: vec![],
            reasoning: None,
        }
    }
    /// Whether the logs check the length of a record.
    fn checked(&self) -> bool {
        self.format == FORMAT
    }
    fn files(&self) -> impl Iterator<Item = &Entry> {
        self.terms
            .iter()
            .chain(&self.layers)
            .chain(&self.derived)
            .chain(&self.helpers)
    }
    fn read(dir: &Path) -> R<Option<Self>> {
        let name = match fs::read_to_string(dir.join(CURRENT)) {
            Ok(name) => name,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                if dir.join(OLD_FILE).exists() {
                    return Err(format!(
                        "{} has an older format; convert it with `ebo-db compact`",
                        dir.display()
                    )
                    .into());
                }
                return Ok(None);
            }
            Err(e) => return Err(e.into()),
        };
        let found: Self = serde_json::from_slice(&fs::read(dir.join(name.trim()))?)?;
        if found.format != FORMAT && found.format != PLAIN {
            return Err(format!("{} is not an {FORMAT} database", dir.display()).into());
        }
        Ok(Some(found))
    }
}

/// Make new and renamed entries of a directory survive a power cut.
fn settle(dir: &Path) -> R<()> {
    #[cfg(unix)]
    File::open(dir)?.sync_all()?;
    #[cfg(not(unix))]
    let _ = dir;
    Ok(())
}
/// Make a directory and whatever it lacks above it, each to stay.
fn create(dir: &Path) -> R<()> {
    if dir.is_dir() {
        return Ok(());
    }
    let parent = dir.parent().filter(|p| !p.as_os_str().is_empty());
    let parent = parent.unwrap_or(Path::new("."));
    create(parent)?;
    fs::create_dir_all(dir)?;
    settle(parent)
}
fn log_path(dir: &Path, number: u64) -> PathBuf {
    dir.join(format!("log-{number}"))
}

/// The bytes of one record. A checked record, which format 4 writes, also has
/// a checksum of its length, so that damage there is not taken for a cut.
fn encode(delta: &Delta, checked: bool) -> R<Vec<u8>> {
    let mut out = vec![0; HEAD];
    let mut number = |n: usize| out.extend_from_slice(&(n as u64).to_le_bytes());
    let mut sizes = vec![
        delta.first,
        delta.terms.len(),
        delta.added.len(),
        delta.removed.len(),
    ];
    if checked {
        sizes.extend([delta.derived_added.len(), delta.derived_removed.len()]);
    }
    sizes.into_iter().for_each(&mut number);
    delta.terms.iter().for_each(|t| number(t.len()));
    let stated = delta.added.iter().chain(&delta.removed);
    let derived = delta.derived_added.iter().chain(&delta.derived_removed);
    for id in stated.chain(derived.filter(|_| checked)).flatten() {
        out.extend_from_slice(&id.to_le_bytes());
    }
    for t in &delta.terms {
        out.extend_from_slice(t.as_bytes());
    }
    let size = out.len() - HEAD;
    if checked {
        let size = u32::try_from(size).map_err(|_| "a commit is too large for the log")?;
        out[..4].copy_from_slice(&size.to_le_bytes());
        let sum = length_check(&out);
        out[4..8].copy_from_slice(&sum);
    } else {
        out[..8].copy_from_slice(&(size as u64).to_le_bytes());
    }
    let sum = check(&out);
    out[8..HEAD].copy_from_slice(&sum);
    Ok(out)
}
fn length_check(record: &[u8]) -> [u8; 4] {
    let mut sum = [0; 4];
    sum.copy_from_slice(&Sha256::digest(&record[..4])[..4]);
    sum
}
/// Covers the length too.
fn check(record: &[u8]) -> [u8; 8] {
    let mut sha = Sha256::new();
    sha.update(&record[..8]);
    sha.update(&record[HEAD..]);
    let mut sum = [0; 8];
    sum.copy_from_slice(&sha.finalize()[..8]);
    sum
}
fn decode(body: &[u8], checked: bool) -> Option<Delta> {
    let (cells, _) = body.as_chunks::<8>();
    let mut at = 0;
    let mut number = || {
        at += 1;
        cells.get(at - 1).map(|c| i64::from_le_bytes(*c))
    };
    let mut size = || usize::try_from(number()?).ok();
    let (first, terms, added, removed) = (size()?, size()?, size()?, size()?);
    let (gained, lost) = if checked { (size()?, size()?) } else { (0, 0) };
    let mut sizes = vec![];
    for _ in 0..terms {
        sizes.push(size()?);
    }
    let mut rows = |n: usize| -> Option<Vec<Row>> {
        let mut out = vec![];
        for _ in 0..n {
            out.push([number()?, number()?, number()?, number()?]);
        }
        Some(out)
    };
    let (added, removed) = (rows(added)?, rows(removed)?);
    let (derived_added, derived_removed) = (rows(gained)?, rows(lost)?);
    let mut rest = body.get(8 * at..)?;
    let mut terms = vec![];
    for n in sizes {
        let (text, more) = rest.split_at_checked(n)?;
        terms.push(std::str::from_utf8(text).ok()?.into());
        rest = more;
    }
    rest.is_empty().then_some(Delta {
        first,
        terms,
        added,
        removed,
        derived_added,
        derived_removed,
    })
}
/// The part of a log that was read.
struct Log {
    commits: Vec<Delta>,
    /// Where the whole records end.
    whole: u64,
    /// Where the last of them starts, and its header.
    last: Option<(u64, [u8; HEAD])>,
}
/// The commits in a log from the byte `from` on, where a record starts, and the
/// length of the part that is whole. A commit is
/// appended only once the one before it is on disk, so power loss can leave
/// only the last record incomplete, in any way, and it was never confirmed. A
/// bad record with a whole one after it is damage, and the later commits were
/// confirmed.
fn read_log(path: &Path, checked: bool, from: u64) -> R<Log> {
    let mut file = File::open(path)?;
    file.seek(SeekFrom::Start(from))?;
    let mut bytes = vec![];
    file.read_to_end(&mut bytes)?;
    let mut found = vec![];
    let mut at = 0;
    let mut last = None;
    while let Some(head) = bytes[at..].first_chunk::<HEAD>() {
        let damaged = || -> R<Log> {
            let (name, at) = (path.display(), from + at as u64);
            Err(format!("{name} is damaged at byte {at}, with commits after it").into())
        };
        let size = if checked {
            if length_check(head) != head[4..8] {
                // Where this record ends is unknown, so look everywhere.
                if (at + 1..bytes.len()).any(|i| whole(&bytes[i..])) {
                    return damaged();
                }
                break;
            }
            head.first_chunk().map(|n| u32::from_le_bytes(*n) as usize)
        } else {
            head.first_chunk()
                .and_then(|n| usize::try_from(u64::from_le_bytes(*n)).ok())
        };
        let end = size.and_then(|n| n.checked_add(at + HEAD));
        let Some((end, record)) = end.and_then(|end| Some((end, bytes.get(at..end)?))) else {
            break;
        };
        if check(record) != record[8..HEAD] {
            if bytes[end..].iter().all(|b| *b == 0) {
                break;
            }
            return damaged();
        }
        found.push(decode(&record[HEAD..], checked).ok_or("the log is damaged")?);
        last = Some((from + at as u64, *head));
        at = end;
    }
    Ok(Log {
        commits: found,
        whole: from + at as u64,
        last,
    })
}
/// Whether a whole checked record starts here.
fn whole(bytes: &[u8]) -> bool {
    let Some(head) = bytes.first_chunk::<HEAD>() else {
        return false;
    };
    length_check(head) == head[4..8]
        && head
            .first_chunk()
            .and_then(|n| bytes.get(..HEAD + u32::from_le_bytes(*n) as usize))
            .is_some_and(|record| check(record) == record[8..HEAD])
}

/// What the files of a database hold.
pub struct Opened {
    pub data: Data,
    /// The commits that are only in the logs, as one change.
    pub pending: Delta,
    pub reasoning: Option<Config>,
}
/// How much of a database a program has read.
struct Position {
    /// What `CURRENT` said.
    current: String,
    /// The log that commits are added to, and where its whole records end.
    log: u64,
    whole: u64,
    /// Where the last record read from that log starts, and its header.
    last: Option<(u64, [u8; HEAD])>,
}
/// Read the logs on from a position, which moves to their end.
fn follow(dir: &Path, at: &mut Position, checked: bool) -> R<Vec<Delta>> {
    let mut commits = vec![];
    loop {
        // Asked first: once the next log is there, this one is complete.
        let after = log_path(dir, at.log + 1).exists();
        let path = log_path(dir, at.log);
        if !path.exists() {
            break;
        }
        let found = read_log(&path, checked, at.whole)?;
        commits.extend(found.commits);
        at.whole = found.whole;
        at.last = found.last.or(at.last);
        if !after {
            break;
        }
        if at.whole != fs::metadata(&path)?.len() {
            return Err(format!("log-{} is damaged", at.log).into());
        }
        (at.log, at.whole, at.last) = (at.log + 1, 0, None);
    }
    Ok(commits)
}
fn current(dir: &Path) -> R<String> {
    Ok(fs::read_to_string(dir.join(CURRENT))?)
}
fn read_part(dir: &Path, entry: &Entry, make: fn(Tree, Option<Arc<str>>) -> R<Part>) -> R<Part> {
    let path = dir.join(&entry.file);
    let read = || -> R<Part> {
        // SAFETY: this program never writes to such a file again. It only
        // deletes it once the manifest names others.
        let archive = Archive::decode(unsafe { Bytes::map(&path) }?)?;
        let shape = archive.metadata().get("shape").ok_or("it has no shape")?;
        let tree = Tree::join(&serde_json::from_str(shape)?, archive.tensors())?;
        make(tree, Some(entry.file.as_str().into()))
    };
    read().map_err(|e| format!("{}: {e}", path.display()).into())
}
fn load(dir: &Path, current: String, manifest: &Manifest) -> R<(Opened, Position)> {
    let read = |entries: &[Entry], make| {
        entries
            .iter()
            .map(|e| read_part(dir, e, make))
            .collect::<R<Vec<_>>>()
    };
    let data = Data::new(
        read(&manifest.terms, Part::terms)?,
        read(&manifest.layers, Part::layer)?,
        read(&manifest.derived, Part::layer)?,
        read(&manifest.helpers, Part::layer)?,
    )?;
    let mut at = Position {
        current,
        log: manifest.log,
        whole: 0,
        last: None,
    };
    let pending = follow(dir, &mut at, manifest.checked())?;
    let pending = Delta::joined(pending)?.after(data.texts.len())?;
    let reasoning = manifest.reasoning.clone();
    let opened = Opened {
        data,
        pending,
        reasoning,
    };
    Ok((opened, at))
}

/// Compare every file with its checksum. Gives the number of files.
pub fn verify(dir: &Path) -> R<usize> {
    // No merge may remove files while they are read. Where the lock cannot be
    // made, nothing can write either.
    let _merge = lock(dir, Held::Manifest).ok();
    let manifest = Manifest::read(dir)?.ok_or("no database here")?;
    for entry in manifest.files() {
        // SAFETY: as in `read_part`.
        let bytes = unsafe { Bytes::map(&dir.join(&entry.file)) }?;
        if digest(bytes.as_slice()) != entry.sha256 {
            return Err(format!("{} does not match its checksum", entry.file).into());
        }
    }
    load(dir, current(dir)?, &manifest)?;
    Ok(manifest.files().count())
}

/// What a lock gives the right to change.
#[derive(Clone, Copy)]
pub enum Held {
    /// The log: the lock of a commit.
    Log,
    /// The manifest and the files it names.
    Manifest,
}
impl Held {
    fn file(self) -> &'static str {
        match self {
            Self::Log => "LOCK",
            Self::Manifest => "MERGE",
        }
    }
}
/// A lock on a database, against other programs and other threads. It ends
/// when this is dropped, or with the program.
pub struct Lock(#[allow(dead_code)] File);
fn lock_file(dir: &Path, held: Held) -> R<File> {
    Ok(OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join(held.file()))?)
}
/// Wait for a lock.
pub fn lock(dir: &Path, held: Held) -> R<Lock> {
    let file = lock_file(dir, held)?;
    file.lock()?;
    Ok(Lock(file))
}
/// The lock, unless another holds it.
pub fn try_lock(dir: &Path, held: Held) -> R<Option<Lock>> {
    let file = lock_file(dir, held)?;
    match file.try_lock() {
        Ok(()) => Ok(Some(Lock(file))),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(e)) => Err(e.into()),
    }
}

/// What other programs did since a database was last looked at.
pub enum News {
    Nothing,
    /// Commits, to apply in turn.
    Commits(Vec<Delta>),
    /// The files changed, so it was read afresh.
    Reload(Box<Opened>),
}

/// One program's view of the files of a database, and how it changes them.
pub struct Disk {
    dir: PathBuf,
    manifest: Manifest,
    at: Position,
    /// Set when the log is in an unknown state. Nothing is added after that.
    broken: bool,
}
impl Disk {
    /// Read a database, if there is one. Others may be writing to it.
    pub fn open(dir: &Path) -> R<Option<(Self, Opened)>> {
        let mut tries = 0;
        loop {
            // Read before the manifest, so that a later change is noticed.
            let named = current(dir).unwrap_or_default();
            let Some(manifest) = Manifest::read(dir)? else {
                return Ok(None);
            };
            match load(dir, named.clone(), &manifest) {
                Ok((opened, at)) => {
                    let disk = Self {
                        dir: dir.to_owned(),
                        manifest,
                        at,
                        broken: false,
                    };
                    return Ok(Some((disk, opened)));
                }
                // A merge may have replaced the files in the meantime.
                Err(_) if tries < 100 && current(dir).unwrap_or_default() != named => {
                    tries += 1;
                }
                Err(e) => return Err(e),
            }
        }
    }
    /// Make an empty database here, unless there is one.
    pub fn create(dir: &Path) -> R<()> {
        create(dir)?;
        if dir.join(CURRENT).exists() {
            return Ok(());
        }
        let _merge = lock(dir, Held::Manifest)?;
        let _log = lock(dir, Held::Log)?;
        if Manifest::read(dir)?.is_none() {
            let (disk, _) = Self::empty(dir)?;
            disk.publish()?;
        }
        Ok(())
    }
    /// Start over in a database, holding both locks. Others see what was there
    /// until the first files are saved, and the old ones go then.
    pub fn empty(dir: &Path) -> R<(Self, Opened)> {
        // Keep clear of whatever an earlier database left here. What it
        // derives by stays.
        let mut manifest = Manifest::empty();
        if let Ok(Some(old)) = Manifest::read(dir) {
            manifest.reasoning = old.reasoning;
        }
        for entry in fs::read_dir(dir)? {
            let name = entry?.file_name().to_string_lossy().into_owned();
            if let Some(n) = numbered(&name) {
                manifest.next = manifest.next.max(n + 1);
                manifest.log = manifest.log.max(n + 1);
            }
        }
        let opened = Opened {
            data: Data::empty()?,
            pending: Delta::default(),
            reasoning: manifest.reasoning.clone(),
        };
        File::create(log_path(dir, manifest.log))?.sync_all()?;
        settle(dir)?;
        let at = Position {
            current: current(dir).unwrap_or_default(),
            log: manifest.log,
            whole: 0,
            last: None,
        };
        let disk = Self {
            dir: dir.to_owned(),
            manifest,
            at,
            broken: false,
        };
        Ok((disk, opened))
    }
    /// What has changed since this program last looked.
    pub fn news(&mut self) -> R<News> {
        if current(&self.dir)? == self.at.current && self.kept()? {
            let before = self.at.log;
            match follow(&self.dir, &mut self.at, self.manifest.checked()) {
                Ok(commits) if commits.is_empty() => return Ok(News::Nothing),
                Ok(commits) => return Ok(News::Commits(commits)),
                // A merge may have removed a log that was about to be read.
                Err(_) if current(&self.dir)? != self.at.current || self.at.log != before => {}
                Err(e) => return Err(e),
            }
        }
        let (disk, opened) = Self::open(&self.dir)?.ok_or("the database is gone")?;
        let broken = self.broken;
        *self = Self { broken, ..disk };
        Ok(News::Reload(Box::new(opened)))
    }
    /// Whether what was read of the log is still there. A writer that fails to
    /// flush a commit takes it back.
    fn kept(&self) -> R<bool> {
        let Some((from, head)) = self.at.last else {
            return Ok(true);
        };
        let Ok(mut file) = File::open(log_path(&self.dir, self.at.log)) else {
            return Ok(false);
        };
        let mut found = [0; HEAD];
        file.seek(SeekFrom::Start(from))?;
        Ok(file.metadata()?.len() >= self.at.whole
            && file.read_exact(&mut found).is_ok()
            && found == head)
    }
    /// Forget what was read, so that the next look reads everything.
    pub fn forget(&mut self) {
        self.at.current.clear();
    }
    /// Whether the log is in the current format. If not, the files must be
    /// saved before anything is added.
    pub fn current(&self) -> bool {
        self.manifest.checked()
    }
    /// How much the current log holds.
    pub fn log_size(&self) -> u64 {
        self.at.whole
    }
    /// The log to add to, without what a program that stopped half way left.
    fn log(&mut self) -> R<File> {
        let mut log = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(log_path(&self.dir, self.at.log))?;
        log.set_len(self.at.whole)?;
        log.seek(SeekFrom::End(0))?;
        Ok(log)
    }
    /// Put a commit on disk. It counts once this returns. The caller holds the
    /// lock of the log and has read all of it.
    pub fn append(&mut self, delta: &Delta) -> R<()> {
        if self.broken {
            return Err("an earlier write failed; open the database again".into());
        }
        let record = encode(delta, self.manifest.checked())?;
        let mut log = self.log()?;
        let done = log.write_all(&record).and_then(|()| log.sync_data());
        if let Err(e) = done {
            // Take the half-written record back, or stop if even that fails.
            let undone = log.set_len(self.at.whole).and_then(|()| log.sync_all());
            self.broken = undone.is_err();
            return Err(format!("cannot write to the log: {e}").into());
        }
        if self.at.whole == 0 {
            settle(&self.dir)?;
        }
        let head = record.first_chunk().ok_or("a record has no header")?;
        self.at.last = Some((self.at.whole, *head));
        self.at.whole += record.len() as u64;
        Ok(())
    }
    /// Continue in a new log. Everything before it can go into files. Gives
    /// its number, for `adopt`. The caller holds both locks.
    pub fn rotate(&mut self) -> R<u64> {
        // A log with another after it must be whole.
        self.log()?.sync_all()?;
        let number = self.at.log + 1;
        File::create(log_path(&self.dir, number))?.sync_all()?;
        settle(&self.dir)?;
        (self.at.log, self.at.whole, self.at.last) = (number, 0, None);
        Ok(number)
    }
    /// Names for new files. They are free even after a crash, because files
    /// that no manifest names are written over.
    pub fn names(&mut self, kinds: &[&str]) -> Vec<Arc<str>> {
        let name = |(i, kind): (usize, &&str)| {
            format!("{kind}-{}.safetensors", self.manifest.next + i as u64).into()
        };
        let names = kinds.iter().enumerate().map(name).collect();
        self.manifest.next += kinds.len() as u64;
        names
    }
    /// Change what the database derives by. It lasts once `adopt` has run,
    /// and nothing may be appended before that.
    pub fn set_reasoning(&mut self, reasoning: Option<Config>) {
        self.manifest.reasoning = reasoning;
    }
    /// Switch to the files of this store. The logs before `log` are no longer
    /// needed.
    pub fn adopt(&mut self, data: &Data, new: &BTreeMap<Arc<str>, String>, log: u64) -> R<()> {
        let known: BTreeMap<&str, &str> = self
            .manifest
            .files()
            .map(|e| (e.file.as_str(), e.sha256.as_str()))
            .chain(new.iter().map(|(k, v)| (&**k, v.as_str())))
            .collect();
        let entries = |parts: &[Part]| -> R<Vec<Entry>> {
            let files = parts.iter().filter_map(|p| p.file.as_ref());
            files
                .map(|f| {
                    Ok(Entry {
                        file: f.to_string(),
                        sha256: (*known.get(&**f).ok_or("a file has no checksum")?).to_owned(),
                    })
                })
                .collect()
        };
        let (terms, layers) = (entries(&data.terms)?, entries(&data.layers)?);
        let derived = entries(&data.derived)?;
        let helpers = entries(&data.helpers)?;
        self.manifest = Manifest {
            terms,
            layers,
            derived,
            helpers,
            log,
            // Logs from here on check the length of a record.
            format: FORMAT.into(),
            ..self.manifest.clone()
        };
        self.manifest.next += 1;
        self.publish()?;
        self.at.current = current(&self.dir)?;
        Ok(())
    }
    fn publish(&self) -> R<()> {
        let name = format!("manifest-{}.json", self.manifest.next - 1);
        let mut file = File::create(self.dir.join(&name))?;
        file.write_all(&serde_json::to_vec_pretty(&self.manifest)?)?;
        file.sync_all()?;
        let mut current = tempfile::NamedTempFile::new_in(&self.dir)?;
        writeln!(current, "{name}")?;
        current.as_file().sync_all()?;
        // The manifest is there before anything names it.
        settle(&self.dir)?;
        current.persist(self.dir.join(CURRENT))?;
        settle(&self.dir)?;
        self.sweep();
        Ok(())
    }
    /// Delete the files that the manifest no longer needs. A query that still
    /// reads one keeps it alive. Where the system refuses, a later sweep will do.
    fn sweep(&self) {
        let Ok(files) = fs::read_dir(&self.dir) else {
            return;
        };
        let current = fs::read_to_string(self.dir.join(CURRENT)).unwrap_or_default();
        let m = &self.manifest;
        let used = |name: &str| {
            name == current.trim()
                || m.files().any(|e| e.file == name)
                || name
                    .strip_prefix("log-")
                    .and_then(|n| n.parse::<u64>().ok())
                    .is_some_and(|n| n >= m.log)
        };
        for file in files.flatten() {
            let name = file.file_name().to_string_lossy().into_owned();
            if (numbered(&name).is_some() || name == OLD_FILE) && !used(&name) {
                let _ = fs::remove_file(file.path());
            }
        }
    }
}
/// The number in the name of a file that this program writes.
fn numbered(name: &str) -> Option<u64> {
    let (kind, rest) = name.split_once('-')?;
    let end = match kind {
        "log" => "",
        "manifest" => ".json",
        "terms" | "facts" | "derived" | "helpers" => ".safetensors",
        _ => return None,
    };
    rest.strip_suffix(end)?.parse().ok()
}

/// Write a part to its file. Gives the checksum.
pub fn write_part(dir: &Path, name: &str, tree: &Tree) -> R<String> {
    /// Hashes what passes through.
    struct Hashed<W>(W, Sha256);
    impl<W: Write> Write for Hashed<W> {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            let n = self.0.write(bytes)?;
            self.1.update(&bytes[..n]);
            Ok(n)
        }
        fn flush(&mut self) -> std::io::Result<()> {
            self.0.flush()
        }
    }
    let mut tensors = BTreeMap::new();
    let shape = tree.split("", &mut tensors).to_string();
    let metadata = [
        ("format".to_owned(), FORMAT.to_owned()),
        ("shape".to_owned(), shape),
    ];
    let file = File::create(dir.join(name))?;
    let mut out = Hashed(BufWriter::with_capacity(1 << 20, file), Sha256::new());
    Archive::write(&tensors, metadata.into(), &mut out)?;
    out.flush()?;
    out.0.get_ref().sync_all()?;
    settle(dir)?;
    Ok(format!("{:x}", out.1.finalize()))
}
/// The part as it now is on disk, so that its memory can go.
pub fn reopen(dir: &Path, name: &Arc<str>, terms: bool) -> R<Part> {
    let entry = Entry {
        file: name.to_string(),
        sha256: String::new(),
    };
    read_part(dir, &entry, if terms { Part::terms } else { Part::layer })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn delta(first: usize, terms: &[&str], added: &[Row], removed: &[Row]) -> Delta {
        Delta {
            first,
            terms: terms.iter().map(|t| (*t).into()).collect(),
            added: added.to_vec(),
            removed: removed.to_vec(),
            ..Delta::default()
        }
    }

    #[test]
    fn a_log_cut_anywhere_keeps_every_whole_record() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("log-1");
        let mut deltas = [
            delta(0, &["I\u{1}a", "S\u{1}é"], &[[0, 1, 2, -1]], &[]),
            delta(2, &[], &[], &[[0, 1, 2, -1], [5, 6, 7, 8]]),
            delta(2, &["B\u{1}"], &[[2, 2, 2, 2]], &[]),
        ];
        deltas[0].derived_added = vec![[1, 1, 1, -1]];
        deltas[1].derived_removed = vec![[1, 1, 1, -1]];
        for checked in [false, true] {
            let records: Vec<Vec<u8>> =
                deltas.iter().map(|d| encode(d, checked).unwrap()).collect();
            let bytes = records.concat();
            for cut in 0..=bytes.len() {
                fs::write(&path, &bytes[..cut]).unwrap();
                let Log {
                    commits: found,
                    whole: size,
                    ..
                } = read_log(&path, checked, 0).unwrap();
                let mut end = 0;
                let whole = records
                    .iter()
                    .take_while(|r| {
                        end += r.len();
                        end <= cut
                    })
                    .count();
                assert_eq!(found.len(), whole);
                assert_eq!(size as usize, records[..whole].concat().len());
            }
            // Zeros that a crash left behind are no commit.
            let zeros = [&bytes[..], &[0; 40]].concat();
            fs::write(&path, &zeros).unwrap();
            assert_eq!(read_log(&path, checked, 0).unwrap().commits.len(), 3);
            // Damage with commits after it is an error.
            let mut bad = bytes.clone();
            bad[records[0].len() + HEAD + 3] ^= 1;
            fs::write(&path, &bad).unwrap();
            assert!(read_log(&path, checked, 0).is_err());
            // The last record can be half written in any way.
            let mut bad = bytes.clone();
            *bad.last_mut().unwrap() ^= 1;
            fs::write(&path, &bad).unwrap();
            assert_eq!(read_log(&path, checked, 0).unwrap().commits.len(), 2);
        }
        // A checked log also notices damage to a length.
        let records: Vec<Vec<u8>> = deltas.iter().map(|d| encode(d, true).unwrap()).collect();
        let mut bad = records.concat();
        bad[records[0].len() + 2] ^= 1;
        fs::write(&path, &bad).unwrap();
        assert!(read_log(&path, true, 0).is_err());
        // Power loss can write any pieces of the last record and not others,
        // its header included.
        let bytes = records.concat();
        let last = bytes.len() - records[2].len();
        for piece in [1, 7, 16, 40] {
            let starts: Vec<usize> = (last..bytes.len()).step_by(piece).collect();
            for (i, start) in starts.iter().enumerate() {
                for fill in [0, 0xa5] {
                    let lost = *start..bytes.len().min(start + piece);
                    let mut torn = bytes.clone();
                    torn[lost.clone()].fill(fill);
                    // All but one piece lost, too.
                    let mut only = bytes.clone();
                    only[last..].fill(fill);
                    only[lost.clone()].copy_from_slice(&bytes[lost]);
                    for bytes in [torn, only] {
                        let whole = bytes == records.concat();
                        fs::write(&path, &bytes).unwrap();
                        let found = read_log(&path, true, 0)
                            .unwrap_or_else(|e| panic!("piece {i} of {piece}: {e}"));
                        assert_eq!(found.commits.len(), if whole { 3 } else { 2 });
                    }
                }
            }
        }

        let all = Delta::joined(deltas.into()).unwrap();
        assert_eq!(all.terms.len(), 3);
        assert_eq!(all.added, [[2, 2, 2, 2]]);
        assert_eq!(all.removed.len(), 2);
        assert_eq!(all.derived_removed, [[1, 1, 1, -1]]);
        assert!(all.derived_added.is_empty());
        assert_eq!(all.after(2).unwrap().terms.len(), 1);
    }
}
