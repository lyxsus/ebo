//! Syntax trees of sources that were parsed before, kept on disk.
//!
//! A file is named after the hash of its source. Its folder is named after
//! everything that decides how a source is parsed, so another version of Ebo
//! never reads it. Whatever goes wrong here only costs time: the source is
//! parsed again.
//!
//! A source that nobody parsed before may be another version of one that is
//! here. Then only its new statements are parsed.
use ebo_syntax::{
    Entry, Parse,
    image::{self, Slice},
};
use rustc_hash::{FxHashMap, FxHasher};
use std::{
    collections::VecDeque,
    fs,
    hash::Hasher,
    io::Write as _,
    ops::Range,
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock, atomic},
    time::{Duration, SystemTime},
};

/// Names another folder, or `off`.
pub const VARIABLE: &str = "EBO_CACHE";
/// Raise this when the same parser gives another tree or other bytes for it.
const FORM: u8 = 2;
/// Bytes that the trees may take. A cleanup leaves three quarters of them.
const LIMIT: u64 = 256 << 20;
/// One of this many new files looks for others to remove.
const SELDOM: u64 = 32;
/// A source of fewer bytes goes to one parser.
const SMALL: usize = 8000;
/// Versions that an editor's process remembers.
const RECENT: usize = 8;
const DAY: Duration = Duration::from_secs(24 * 60 * 60);

static FOLDER: OnceLock<Option<PathBuf>> = OnceLock::new();
static FULL: atomic::AtomicBool = atomic::AtomicBool::new(false);
static RECENTLY: Mutex<VecDeque<(String, Parse)>> = Mutex::new(VecDeque::new());

/// Keep trees from now on. Programs that check proofs for others don't, so
/// that they trust no file besides their own.
pub fn keep() {
    FOLDER.get_or_init(|| Some(place()?.join("trees")));
}

/// Save no more trees, but remember the last few. An editor sends a new source
/// for every key.
pub fn save_no_more() {
    FULL.store(true, atomic::Ordering::Relaxed);
}

fn place() -> Option<PathBuf> {
    let set = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty());
    if let Some(chosen) = std::env::var_os(VARIABLE) {
        return (chosen != "off" && !chosen.is_empty()).then(|| chosen.into());
    }
    let shared = if cfg!(target_os = "macos") {
        PathBuf::from(set("HOME")?).join("Library/Caches")
    } else if cfg!(windows) {
        set("LOCALAPPDATA")?.into()
    } else if let Some(folder) = set("XDG_CACHE_HOME") {
        folder.into()
    } else {
        PathBuf::from(set("HOME")?).join(".cache")
    };
    Some(shared.join("ebo"))
}

fn hash(bytes: &[u8]) -> u64 {
    let mut hash = FxHasher::default();
    hash.write(bytes);
    hash.finish()
}

/// The file with a name of 64 bits for the trees of this parser.
fn file(kind: &str, name: u64) -> Option<PathBuf> {
    static OURS: OnceLock<Option<PathBuf>> = OnceLock::new();
    let ours = OURS.get_or_init(|| {
        let ours = format!("{FORM}-{:016x}", super::boot::PARSED_BY);
        Some(FOLDER.get()?.as_ref()?.join(ours))
    });
    Some(ours.as_ref()?.join(format!("{name:016x}.{kind}")))
}

/// Read a source and its tree, unless the file is damaged.
fn read(path: &Path) -> Option<(String, Parse)> {
    let mut bytes = fs::read(path).ok()?;
    let sum = u64::from_le_bytes(*bytes.last_chunk()?);
    bytes.truncate(bytes.len() - 8);
    if hash(&bytes) != sum {
        return None;
    }
    let size = usize::try_from(u64::from_le_bytes(*bytes.first_chunk()?)).ok()?;
    let (source, tree) = bytes[8..].split_at_checked(size)?;
    let parsed = image::decode(Entry::Program, tree).ok()?;
    let source = std::str::from_utf8(source).ok()?.to_owned();
    // Cleanups remove what nobody has read for the longest time.
    let old = |at: SystemTime| at.elapsed().is_ok_and(|age| age > DAY);
    if fs::metadata(path).and_then(|m| m.modified()).is_ok_and(old)
        && let Ok(file) = fs::File::options().write(true).open(path)
    {
        let _ = file.set_modified(SystemTime::now());
    }
    Some((source, parsed))
}

/// Keep the tree of a source without mistakes.
fn save(source: &str, pieces: &[&str], parsed: &Parse) {
    if !parsed.diagnostics.is_empty() || source.is_empty() {
        return;
    }
    if FULL.load(atomic::Ordering::Relaxed) {
        if let Ok(mut recent) = RECENTLY.lock() {
            recent.truncate(RECENT - 1);
            recent.push_front((source.into(), parsed.clone()));
        }
        return;
    }
    let name = hash(source.as_bytes());
    let Some(path) = file("tree", name) else {
        return;
    };
    let mut bytes = (source.len() as u64).to_le_bytes().to_vec();
    bytes.extend(source.as_bytes());
    bytes.extend(image::encode(parsed));
    let sum = hash(&bytes);
    bytes.extend(sum.to_le_bytes());
    if bytes.len() as u64 > LIMIT / 4 || write(&path, &bytes).is_err() {
        return;
    }
    for mark in marks(pieces) {
        if let Some(path) = file("mark", mark) {
            let _ = write(&path, &name.to_le_bytes());
        }
    }
    if sum.is_multiple_of(SELDOM)
        && let Some(trees) = path.parent().and_then(Path::parent)
    {
        clean(trees, LIMIT);
    }
}

/// Keep something else about a source, by name.
pub fn remember(name: &str, mut bytes: Vec<u8>) {
    let sum = hash(&bytes);
    bytes.extend(sum.to_le_bytes());
    if bytes.len() as u64 <= LIMIT / 16
        && let Some(path) = file("said", hash(name.as_bytes()))
    {
        let _ = write(&path, &bytes);
    }
}

/// What the last `remember` with this name kept, unless it is damaged.
pub fn remembered(name: &str) -> Option<Vec<u8>> {
    let mut bytes = fs::read(file("said", hash(name.as_bytes()))?).ok()?;
    let sum = u64::from_le_bytes(*bytes.last_chunk()?);
    bytes.truncate(bytes.len() - 8);
    (hash(&bytes) == sum).then_some(bytes)
}

/// The hashes of the longest pieces, by which the next version of a source
/// finds this one. A small edit changes one of them at most.
fn marks(pieces: &[&str]) -> impl Iterator<Item = u64> {
    let mut longest: [&str; 2] = [""; 2];
    for &piece in pieces {
        let rank = |piece: &str| (piece.len(), hash(piece.as_bytes()));
        if piece.len() < longest[1].len() || piece == longest[0] {
            continue;
        }
        if rank(piece) > rank(longest[0]) {
            longest = [piece, longest[0]];
        } else if rank(piece) > rank(longest[1]) {
            longest[1] = piece;
        }
    }
    let found = longest.into_iter().filter(|piece| !piece.is_empty());
    found.map(|piece| hash(piece.as_bytes()))
}

/// Cut a source where a line without indentation follows one that ends in a
/// period. No token or statement that is complete before such a place goes on
/// behind it, so the pieces of a program can be parsed one by one. What is
/// not complete there is a mistake in its piece.
fn pieces(source: &str) -> Vec<&str> {
    let mut pieces = vec![];
    let (mut start, mut at) = (0, 0);
    let mut ended = false;
    for line in source.split_inclusive('\n') {
        if ended && line.starts_with(|c: char| !" \t\r\n\x0c".contains(c)) {
            pieces.push(&source[start..at]);
            start = at;
        }
        at += line.len();
        let text = line.trim_ascii_end();
        if !text.is_empty() {
            ended = text.ends_with('.') && line.ends_with('\n');
        }
    }
    if start < source.len() {
        pieces.push(&source[start..]);
    }
    pieces
}

/// Another version of a source.
fn version(pieces: &[&str]) -> Option<(String, Parse)> {
    if FULL.load(atomic::Ordering::Relaxed)
        && let Ok(recent) = RECENTLY.lock()
    {
        let wanted: Vec<_> = marks(pieces).collect();
        let known = recent
            .iter()
            .find(|(source, _)| marks(&self::pieces(source)).any(|mark| wanted.contains(&mark)));
        if let Some(known) = known {
            return Some(known.clone());
        }
    }
    marks(pieces).find_map(|mark| {
        let name = fs::read(file("mark", mark)?).ok()?;
        read(&file("tree", u64::from_le_bytes(name.try_into().ok()?))?)
    })
}

/// What is known about a source before any parser starts.
enum Plan<'s> {
    Known(Parse),
    /// Parts of another version, and texts to parse between them.
    Parts(Vec<&'s str>, Vec<Part<'s>>, Option<Parse>),
}

enum Part<'s> {
    Kept(Range<usize>),
    New(&'s str),
}

fn plan(source: &str) -> Plan<'_> {
    if let Some((text, parsed)) = file("tree", hash(source.as_bytes())).and_then(|p| read(&p))
        && text == source
    {
        return Plan::Known(parsed);
    }
    let pieces = pieces(source);
    let old = version(&pieces);
    // Which children of the old root each of its pieces became.
    let mut kept = FxHashMap::default();
    if let Some((text, parsed)) = &old {
        let starts = image::starts(parsed);
        let mut at = 0;
        for piece in self::pieces(text) {
            let end = at + piece.len();
            if let (Ok(first), Ok(last)) = (starts.binary_search(&at), starts.binary_search(&end)) {
                kept.insert(piece, first..last);
            }
            at = end;
        }
    }
    let mut parts = vec![];
    let mut at = 0;
    // Neighbors among the new pieces go to one parser, up to its share.
    let share = (source.len() / super::boot::parsers()).max(SMALL);
    let mut new = 0..0;
    for &piece in &pieces {
        let end = at + piece.len();
        if let Some(range) = kept.get(piece) {
            if !new.is_empty() {
                parts.push(Part::New(&source[new]));
            }
            new = end..end;
            parts.push(Part::Kept(range.clone()));
        } else {
            new.end = end;
            if new.len() >= share {
                parts.push(Part::New(&source[new]));
                new = end..end;
            }
        }
        at = end;
    }
    if !new.is_empty() || parts.is_empty() {
        parts.push(Part::New(&source[new]));
    }
    Plan::Parts(pieces, parts, old.map(|(_, parsed)| parsed))
}

/// The trees of several sources. `run` parses texts at the same time.
pub(super) fn parse(
    sources: &[&str],
    entry: Entry,
    run: impl Fn(&[&str]) -> Vec<Parse>,
) -> Vec<Parse> {
    if entry != Entry::Program {
        return run(sources);
    }
    let plans: Vec<_> = sources.iter().map(|source| plan(source)).collect();
    let mut texts = vec![];
    for plan in &plans {
        if let Plan::Parts(_, parts, _) = plan {
            texts.extend(parts.iter().filter_map(|part| match part {
                Part::New(text) => Some(*text),
                Part::Kept(_) => None,
            }));
        }
    }
    let mut new = run(&texts).into_iter();
    let each = sources.iter().zip(plans).map(|(source, plan)| {
        let (pieces, parts, old) = match plan {
            Plan::Known(parsed) => return parsed,
            Plan::Parts(pieces, parts, old) => (pieces, parts, old),
        };
        let fresh = |part: &Part<'_>| matches!(part, Part::New(_));
        let mut parsed: Vec<_> = new
            .by_ref()
            .take(parts.iter().filter(|p| fresh(p)).count())
            .collect();
        let whole = if let [Part::New(_)] = parts[..] {
            parsed.pop()
        } else {
            join(&parts, &parsed, old.as_ref())
        };
        // A mistake can reach across pieces, and its message can too.
        let whole = whole
            .or_else(|| run(&[source]).pop())
            .expect("a tree for each source");
        save(source, &pieces, &whole);
        whole
    });
    each.collect()
}

fn join(parts: &[Part<'_>], new: &[Parse], old: Option<&Parse>) -> Option<Parse> {
    let mut new = new.iter();
    let mut slices = vec![];
    for part in parts {
        slices.push(match part {
            Part::Kept(range) => Slice(old?, range.clone()),
            Part::New(_) => {
                let parsed = new.next().filter(|parsed| parsed.diagnostics.is_empty())?;
                Slice(parsed, 0..image::starts(parsed).len() - 1)
            }
        });
    }
    image::join(&slices)
}

/// Write a file that others see complete or not at all.
fn write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    static NEXT: atomic::AtomicU32 = atomic::AtomicU32::new(0);
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(path.parent().unwrap_or(path))?;
    let next = NEXT.fetch_add(1, atomic::Ordering::Relaxed);
    let draft = path.with_extension(format!("{}-{next}", std::process::id()));
    let written = fs::File::create_new(&draft).and_then(|mut file| {
        file.write_all(bytes)?;
        drop(file);
        fs::rename(&draft, path)
    });
    if written.is_err() {
        let _ = fs::remove_file(&draft);
    }
    written
}

/// Remove the oldest files of all versions if they take more than `limit`.
fn clean(trees: &Path, limit: u64) {
    let entries = |folder: &Path| fs::read_dir(folder).into_iter().flatten().flatten();
    let mut files: Vec<_> = entries(trees)
        .flat_map(|version| entries(&version.path()))
        .filter_map(|file| {
            let known = file.metadata().ok().filter(fs::Metadata::is_file)?;
            Some((known.modified().ok()?, known.len(), file.path()))
        })
        .collect();
    let mut total: u64 = files.iter().map(|(_, size, _)| size).sum();
    if total <= limit {
        return;
    }
    files.sort_unstable();
    for (_, size, path) in files {
        if total <= limit / 4 * 3 {
            break;
        }
        if fs::remove_file(path).is_ok() {
            total -= size;
        }
    }
    for version in entries(trees) {
        // This fails for a folder that still holds a file.
        let _ = fs::remove_dir(version.path());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cleanup_removes_the_oldest_files() {
        let trees = tempfile::tempdir().unwrap();
        let [old, new] = ["old", "new"].map(|name| trees.path().join(name));
        for (age, folder, name) in [
            (3, &old, "a"),
            (2, &new, "b"),
            (1, &new, "c"),
            (0, &new, "d"),
        ] {
            let path = folder.join(name);
            write(&path, &[0; 100]).unwrap();
            let file = fs::File::options().write(true).open(&path).unwrap();
            file.set_modified(SystemTime::now() - age * DAY).unwrap();
        }
        clean(trees.path(), 400);
        assert!(old.join("a").exists());
        clean(trees.path(), 399);
        assert!(!old.exists() && !new.join("b").exists());
        assert!(new.join("c").exists() && new.join("d").exists());
    }

    /// Edits of the shipped programs, with trees made of parts and in one go.
    #[test]
    fn parts_make_the_tree_of_the_whole() {
        save_no_more();
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/lang");
        let mut random = 1_u64;
        let mut below = |n: usize| {
            random = random.wrapping_mul(6364136223846793005).wrapping_add(1);
            (random >> 33) as usize % n
        };
        let mut reused = 0;
        for name in ["package.ebo", "print.ebo", "lexer.ebo", "format.ebo"] {
            let mut source = fs::read_to_string(folder.join(name)).unwrap();
            for _ in 0..12 {
                let right = super::super::boot::all(&[&source], Entry::Program);
                let parsed = ebo_syntax::parse(&source, Entry::Program);
                assert!(
                    image::encode(&parsed) == image::encode(&right[0]),
                    "{source}"
                );
                assert_eq!(parsed.diagnostics, right[0].diagnostics, "{source}");
                let mut lines: Vec<_> = source.split_inclusive('\n').collect();
                if let Plan::Parts(_, parts, _) = plan(&source.replacen("a", "b", 1)) {
                    reused += usize::from(parts.iter().any(|p| matches!(p, Part::Kept(_))));
                }
                let (from, to) = (below(lines.len()), below(lines.len()));
                match below(6) {
                    0 => lines.swap(from, to),
                    1 => lines.insert(to, lines[from]),
                    2 => lines.insert(to, "\n"),
                    3 => lines.insert(to, "# A sentence.\n"),
                    4 => lines.insert(to, "added = \"é\".\n"),
                    _ => drop(lines.remove(from)),
                }
                source = lines.concat();
            }
        }
        assert!(reused > 10, "{reused}");
    }
}
