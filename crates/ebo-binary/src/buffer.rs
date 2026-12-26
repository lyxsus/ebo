use super::Result;
use base64::{Engine, engine::general_purpose::STANDARD};
use std::{
    fmt,
    ops::Range,
    sync::{Arc, Weak},
};

enum Storage {
    Owned(Vec<u8>),
    #[cfg(not(target_family = "wasm"))]
    // The pages, the first byte of the file in them, and the file's hash if
    // it was read when the file was opened.
    Mapped(memmap2::Mmap, usize, Option<String>),
}

/// An immutable shared buffer. A subrange keeps its backing store alive.
#[derive(Clone)]
pub struct Bytes {
    storage: Arc<Storage>,
    range: Range<usize>,
}

/// Weak cache identity: a cached decoded frame must not keep an obsolete
/// mapped database segment (and its unlinked file) alive after compaction.
pub(crate) struct BufferIdentity {
    storage: Weak<Storage>,
    range: Range<usize>,
}
impl BufferIdentity {
    pub(crate) fn matches(&self, bytes: &Bytes) -> bool {
        self.range == bytes.range && self.storage.ptr_eq(&Arc::downgrade(&bytes.storage))
    }
    pub(crate) fn alive(&self) -> bool {
        self.storage.strong_count() != 0
    }
}
impl From<Vec<u8>> for Bytes {
    fn from(bytes: Vec<u8>) -> Self {
        Self {
            range: 0..bytes.len(),
            storage: Arc::new(Storage::Owned(bytes)),
        }
    }
}
impl fmt::Debug for Bytes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Bytes")
            .field("length", &self.len())
            .field("mapped", &self.mapped())
            .finish()
    }
}
impl PartialEq for Bytes {
    fn eq(&self, other: &Self) -> bool {
        (self.range == other.range && Arc::ptr_eq(&self.storage, &other.storage))
            || self.as_slice() == other.as_slice()
    }
}
impl Eq for Bytes {}

impl Bytes {
    /// Is this view backed by the very same frozen allocation? This is
    /// process-local cache identity, never a substitute for a content pin.
    pub(crate) fn cache_identity(&self) -> BufferIdentity {
        BufferIdentity {
            storage: Arc::downgrade(&self.storage),
            range: self.range.clone(),
        }
    }
    pub fn shares_storage(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.storage, &other.storage)
    }
    pub fn same_region(&self, other: &Self) -> bool {
        self.range == other.range && self.shares_storage(other)
    }
    /// Byte position of this view inside another view of the same storage.
    pub fn offset_in(&self, file: &Self) -> Option<usize> {
        (self.shares_storage(file)
            && self.range.start >= file.range.start
            && self.range.end <= file.range.end)
            .then(|| self.range.start - file.range.start)
    }
    pub fn len(&self) -> usize {
        self.range.len()
    }
    pub fn is_empty(&self) -> bool {
        self.range.is_empty()
    }
    /// The whole page-aligned mapping behind this view and the view's position
    /// in it, for devices that address memory by page.
    #[cfg(not(target_family = "wasm"))]
    pub fn pages(&self) -> Option<(&[u8], usize)> {
        match &*self.storage {
            Storage::Mapped(map, ..) => Some((map, self.range.start)),
            Storage::Owned(_) => None,
        }
    }
    pub fn mapped(&self) -> bool {
        !matches!(*self.storage, Storage::Owned(_))
    }
    pub fn sha256(&self) -> String {
        #[cfg(not(target_family = "wasm"))]
        if let Storage::Mapped(map, start, Some(hash)) = &*self.storage
            && self.range == (*start..map.len())
        {
            return hash.clone();
        }
        super::digest(self.as_slice())
    }
    pub fn as_slice(&self) -> &[u8] {
        let data: &[u8] = match &*self.storage {
            Storage::Owned(v) => v,
            #[cfg(not(target_family = "wasm"))]
            Storage::Mapped(m, ..) => m,
        };
        &data[self.range.clone()]
    }
    pub fn slice(&self, range: Range<usize>) -> Result<Self> {
        if range.start > range.end || range.end > self.len() {
            return Err("buffer slice out of bounds".into());
        }
        Ok(Self {
            storage: self.storage.clone(),
            range: self.range.start + range.start..self.range.start + range.end,
        })
    }
    pub fn from_base64(text: &str) -> Result<Self> {
        STANDARD
            .decode(text)
            .map(Into::into)
            .map_err(|e| format!("invalid base64 ({e})"))
    }
    pub fn base64(&self) -> String {
        STANDARD.encode(self.as_slice())
    }
    pub fn from_hex(text: &str) -> Result<Self> {
        if !text.bytes().all(|v| v.is_ascii_hexdigit()) || !text.len().is_multiple_of(2) {
            return Err("expected pairs of hex digits".into());
        }
        (0..text.len())
            .step_by(2)
            .map(|i| {
                u8::from_str_radix(&text[i..i + 2], 16).map_err(|_| "invalid hex byte".to_string())
            })
            .collect::<Result<Vec<_>>>()
            .map(Into::into)
    }
    pub fn hex(&self) -> String {
        use std::fmt::Write;
        let mut text = String::new();
        for b in self.as_slice() {
            write!(&mut text, "{b:02x}").unwrap();
        }
        text
    }

    /// Stream a mutable host file into an unlinked, private snapshot. This costs
    /// one sequential copy, but prevents a later write/truncate from invalidating
    /// any live Rust references. Pages in the read-only map fault in on demand.
    ///
    /// A SafeTensors header may have any length, which can leave every tensor
    /// at an odd address. The private copy of such a file starts a few bytes
    /// into its first page, so that the payload is aligned to eight bytes.
    #[cfg(not(target_family = "wasm"))]
    pub fn snapshot(path: &std::path::Path) -> Result<Self> {
        let mut file = std::fs::File::open(path).map_err(|e| e.to_string())?;
        if !file.metadata().map_err(|e| e.to_string())?.is_file() {
            return Err("expected a regular file".into());
        }
        let mut private = tempfile::tempfile().map_err(|e| e.to_string())?;
        use sha2::{Digest, Sha256};
        use std::io::{Read, Write};
        let mut sha = Sha256::new();
        let mut buffer = vec![0; 256 * 1024];
        let mut start = 0;
        if path.extension().is_some_and(|e| e == "safetensors") {
            let mut prefix = Vec::with_capacity(8);
            Read::by_ref(&mut file)
                .take(8)
                .read_to_end(&mut prefix)
                .map_err(|e| e.to_string())?;
            if let Ok(length) = <[u8; 8]>::try_from(prefix.as_slice()) {
                start = u64::from_le_bytes(length).wrapping_neg() as usize % 8;
            }
            sha.update(&prefix);
            private
                .write_all(&[0; 8][..start])
                .and_then(|_| private.write_all(&prefix))
                .map_err(|e| e.to_string())?;
        }
        loop {
            let size = file.read(&mut buffer).map_err(|e| e.to_string())?;
            if size == 0 {
                break;
            }
            sha.update(&buffer[..size]);
            private
                .write_all(&buffer[..size])
                .map_err(|e| e.to_string())?;
        }
        if private.metadata().map_err(|e| e.to_string())?.len() == 0 {
            return Ok(Vec::new().into());
        }
        // SAFETY: the snapshot is anonymous, its sole handle is local, no
        // writable mapping is created, and the handle is dropped on return.
        let map = unsafe { memmap2::Mmap::map(&private) }.map_err(|e| e.to_string())?;
        Ok(Self {
            range: start..map.len(),
            storage: Arc::new(Storage::Mapped(
                map,
                start,
                Some(format!("{:x}", sha.finalize())),
            )),
        })
    }

    /// Map a file where it is, without reading or copying it.
    ///
    /// # Safety
    /// Nothing may write to the file or shorten it while any view of these
    /// bytes is alive. Replacing or deleting its directory entry is fine.
    #[cfg(not(target_family = "wasm"))]
    pub unsafe fn map(path: &std::path::Path) -> Result<Self> {
        let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
        if file.metadata().map_err(|e| e.to_string())?.len() == 0 {
            return Ok(Vec::new().into());
        }
        // SAFETY: the caller keeps the file unchanged.
        let map = unsafe { memmap2::Mmap::map(&file) }.map_err(|e| e.to_string())?;
        Ok(Self {
            range: 0..map.len(),
            storage: Arc::new(Storage::Mapped(map, 0, None)),
        })
    }
}
