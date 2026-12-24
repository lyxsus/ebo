//! Syntax trees of sources that were parsed before, kept on disk.
//!
//! A file is named after the hash of its source. Its folder is named after
//! everything that decides how a source is parsed, so another version of Ebo
//! never reads it. Whatever goes wrong here only costs time: the source is
//! parsed again.
use ebo_syntax::{Entry, Parse, image};
use sha2::{Digest, Sha256};
use std::{
    fmt::Write as _,
    fs,
    io::Write as _,
    path::{Path, PathBuf},
    sync::{OnceLock, atomic},
    time::{Duration, SystemTime},
};

/// Names another folder, or `off`.
pub const VARIABLE: &str = "EBO_CACHE";
/// Raise this when the same parser gives another tree or other bytes for it.
const FORM: u8 = 1;
/// Bytes that the trees may take. A cleanup leaves three quarters of them.
const LIMIT: u64 = 256 << 20;
/// One of this many new files looks for others to remove.
const SELDOM: u8 = 32;
const DAY: Duration = Duration::from_secs(24 * 60 * 60);

static FOLDER: OnceLock<Option<PathBuf>> = OnceLock::new();
static FULL: atomic::AtomicBool = atomic::AtomicBool::new(false);

/// Keep trees from now on. Programs that check proofs for others don't, so
/// that they trust no file besides their own.
pub fn keep() {
    FOLDER.get_or_init(|| Some(place()?.join("trees")));
}

/// Read trees but save no more. An editor sends a new source for every key.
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

fn hex(digest: &[u8]) -> String {
    digest.iter().fold(String::new(), |mut text, byte| {
        let _ = write!(text, "{byte:02x}");
        text
    })
}

/// The folder for the trees of this parser.
fn folder() -> Option<&'static Path> {
    static OURS: OnceLock<Option<PathBuf>> = OnceLock::new();
    let ours = OURS.get_or_init(|| {
        let mut hash = Sha256::new();
        hash.update([FORM]);
        hash.update(env!("CARGO_PKG_VERSION"));
        for part in super::boot::PARSED_BY {
            hash.update(part);
        }
        Some(FOLDER.get()?.as_ref()?.join(hex(&hash.finalize()[..8])))
    });
    ours.as_deref()
}

fn file(source: &str, entry: Entry) -> Option<PathBuf> {
    let known = entry == Entry::Program && !source.is_empty();
    known.then_some(())?;
    Some(folder()?.join(hex(&Sha256::digest(source))))
}

/// The tree of a source that was parsed before.
pub(super) fn find(source: &str, entry: Entry) -> Option<Parse> {
    let path = file(source, entry)?;
    let bytes = fs::read(&path).ok()?;
    let (sum, tree) = bytes.split_at_checked(32)?;
    if Sha256::digest(tree)[..] != *sum {
        return None;
    }
    let parsed = image::decode(entry, tree).ok()?;
    // Cleanups remove what nobody has read for the longest time.
    let old = |at: SystemTime| at.elapsed().is_ok_and(|age| age > DAY);
    if fs::metadata(&path)
        .and_then(|m| m.modified())
        .is_ok_and(old)
        && let Ok(file) = fs::File::options().write(true).open(&path)
    {
        let _ = file.set_modified(SystemTime::now());
    }
    Some(parsed)
}

/// Keep the tree of a source without mistakes.
pub(super) fn save(source: &str, entry: Entry, parsed: &Parse) {
    if !FULL.load(atomic::Ordering::Relaxed)
        && parsed.diagnostics.is_empty()
        && let Some(path) = file(source, entry)
        && let Some(folder) = path.parent()
    {
        let tree = image::encode(parsed);
        let sum = Sha256::digest(&tree);
        if (tree.len() as u64) < LIMIT / 4 && write(folder, &path, &[&sum, &tree]).is_ok() {
            if sum[0].is_multiple_of(SELDOM) {
                clean(folder.parent().unwrap_or(folder), LIMIT);
            }
        }
    }
}

/// Write a file that others see complete or not at all.
fn write(folder: &Path, path: &Path, parts: &[&[u8]]) -> std::io::Result<()> {
    static NEXT: atomic::AtomicU32 = atomic::AtomicU32::new(0);
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(folder)?;
    let next = NEXT.fetch_add(1, atomic::Ordering::Relaxed);
    let draft = path.with_extension(format!("{}-{next}", std::process::id()));
    let written = fs::File::create_new(&draft).and_then(|mut file| {
        parts.iter().try_for_each(|part| file.write_all(part))?;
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
            write(folder, &path, &[&[0; 60], &[0; 40]]).unwrap();
            let file = fs::File::options().write(true).open(&path).unwrap();
            file.set_modified(SystemTime::now() - age * DAY).unwrap();
        }
        clean(trees.path(), 400);
        assert!(old.join("a").exists());
        clean(trees.path(), 399);
        assert!(!old.exists() && !new.join("b").exists());
        assert!(new.join("c").exists() && new.join("d").exists());
    }
}
