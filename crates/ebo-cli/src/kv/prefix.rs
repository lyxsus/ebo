//! Unix, opt-in only. The owner supplies a dedicated trusted directory, an
//! independent 32-byte secret and a profile (including an invalidation epoch).
//! Neither tokens nor unkeyed prompt hashes appear on disk or in diagnostics.
use super::{KvBudget, KvCache, Result, bytes};
use ebo_binary::{BlockBytes, BlockCodec, BlockPolicy};
use ebo_runtime::program::Value;
use ring::{aead, hmac};
use sha2::{Digest, Sha256};
use std::{
    env,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};

const INVALID: &str = "invalid or incomplete KV prefix";
const QUOTA: &str = "KV prefix disk quota exceeded";
const MAX_RECORD: usize = 16 << 20;
fn err(e: io::Error) -> String {
    format!("KV prefix I/O: {}", e.kind())
}
fn bind(h: &mut Sha256, input: &[u8]) {
    h.update((input.len() as u64).to_le_bytes());
    h.update(input);
}
fn file_hash(path: &Path) -> Result<[u8; 32]> {
    let mut h = Sha256::new();
    io::copy(&mut File::open(path).map_err(err)?, &mut h).map_err(err)?;
    Ok(h.finalize().into())
}
pub(crate) fn identity(
    root: &Path,
    config: &serde_json::Value,
    weights: &Value,
    program: &ebo_modules::Program,
) -> Result<[u8; 32]> {
    let mut h = Sha256::new();
    bind(&mut h, b"ebo/kv/1:cpu:ordered-fp32:32");
    bind(&mut h, &file_hash(&env::current_exe().map_err(err)?)?);
    for m in program.modules() {
        bind(&mut h, m.digest.as_bytes());
    }
    bind(&mut h, config.to_string().as_bytes());
    let tokenizer = root.join("tokenizer.json");
    if tokenizer.try_exists().map_err(err)? {
        bind(&mut h, &file_hash(&tokenizer)?)
    } else {
        bind(&mut h, b"ids-only")
    }
    // Use the actual immutable tensors supplied to this pass. Reopening the
    // checkpoint paths could bind old mapped tensors to a newer file.
    let Value::Namespace(ns) = weights else {
        return Err("expected weights".into());
    };
    for item in ns.iter() {
        let Value::Single(w) = item else {
            return Err("expected named weight".into());
        };
        let Value::Dense(t) = w.value.as_ref() else {
            return Err("expected tensor".into());
        };
        bind(&mut h, w.name.as_bytes());
        bind(&mut h, t.dtype().to_string().as_bytes());
        bind(&mut h, format!("{:?}", t.shape()).as_bytes());
        bind(&mut h, t.bytes().as_slice());
    }
    Ok(h.finalize().into())
}
fn owned(file: &File, dir: bool) -> Result<()> {
    let m = file.metadata().map_err(err)?;
    // SAFETY: geteuid takes no pointers and always returns the calling uid.
    if m.uid() != unsafe { libc::geteuid() }
        || m.mode() & 0o077 != 0
        || !(if dir {
            m.is_dir()
        } else {
            m.is_file() && m.nlink() == 1
        })
    {
        return Err(
            "expected private KV directory (0700) or regular file (0600) owned by this user".into(),
        );
    }
    Ok(())
}
fn open(path: &Path, dir: bool) -> io::Result<File> {
    let flags = libc::O_NOFOLLOW | libc::O_NONBLOCK | if dir { libc::O_DIRECTORY } else { 0 };
    OpenOptions::new().read(true).custom_flags(flags).open(path)
}
fn setting(name: &str) -> Result<PathBuf> {
    let p = env::var_os(name)
        .map(PathBuf::from)
        .ok_or_else(|| format!("{name} is required"))?;
    if !p.is_absolute() || p.canonicalize().map_err(err)? != p {
        return Err(format!("{name} must be an absolute canonical path"));
    }
    Ok(p)
}
pub(crate) struct Prefix {
    dir: PathBuf,
    id: String,
    key: hmac::Key,
    quota: u64,
}
impl Prefix {
    pub fn open(model: [u8; 32], tokens: &[Value], fusion: bool) -> Result<Self> {
        let dir = setting("EBO_KV_PREFIX_DIR")?;
        owned(&open(&dir, true).map_err(err)?, true)?;
        let path = setting("EBO_KV_KEY_FILE")?;
        if path.starts_with(&dir) {
            return Err("store the KV key outside the cache".into());
        }
        let mut file = open(&path, false).map_err(err)?;
        owned(&file, false)?;
        let mut secret = [0; 32];
        if file.metadata().map_err(err)?.len() != 32 {
            return Err("expected a 32-byte KV key".into());
        }
        file.read_exact(&mut secret).map_err(err)?;
        let key = hmac::Key::new(hmac::HMAC_SHA256, &secret);
        let profile = env::var("EBO_KV_PROFILE")
            .ok()
            .filter(|x| !x.trim().is_empty())
            .ok_or("EBO_KV_PROFILE is required")?;
        let mut h = Sha256::new();
        bind(&mut h, b"prefix-name-v1");
        bind(&mut h, &model);
        bind(&mut h, profile.as_bytes());
        bind(&mut h, &[fusion as u8]);
        for t in tokens {
            let Value::Integer(x) = t else {
                return Err("expected token ID".into());
            };
            h.update(x.to_le_bytes());
        }
        let id = ebo_binary::digest(hmac::sign(&key, &h.finalize()).as_ref());
        Ok(Self {
            dir,
            id,
            key,
            quota: bytes("EBO_KV_DISK_BYTES", 512 << 20)? as u64,
        })
    }
    fn path(&self) -> PathBuf {
        self.dir.join(format!("{}.kv", self.id))
    }
    fn cipher(&self, salt: &[u8; 32]) -> Result<aead::LessSafeKey> {
        // Fresh per-file key. Each record counter is used exactly once.
        let mut derivation = hmac::Context::with_key(&self.key);
        derivation.update(b"prefix-file-v1");
        derivation.update(self.id.as_bytes());
        derivation.update(salt);
        let k = aead::UnboundKey::new(&aead::CHACHA20_POLY1305, derivation.sign().as_ref())
            .map_err(|_| INVALID)?;
        Ok(aead::LessSafeKey::new(k))
    }
    pub fn read(&self, budget: &KvBudget, count: usize) -> Result<Option<KvCache>> {
        let mut f = match open(&self.path(), false) {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(err(e)),
        };
        owned(&f, false)?;
        if f.metadata().map_err(err)?.len() > self.quota {
            return Err(QUOTA.into());
        }
        let mut salt = [0; 32];
        f.read_exact(&mut salt).map_err(err)?;
        let key = self.cipher(&salt)?;
        let mut seq = 0;
        let cache = budget.read_prefix(count, |len| {
            if len > MAX_RECORD {
                return Err("KV record too large".into());
            }
            let mut size = [0; 4];
            f.read_exact(&mut size).map_err(err)?;
            let n = u32::from_le_bytes(size) as usize;
            if !(17..=len + 16).contains(&n) {
                return Err(INVALID.into());
            }
            let mut buf = vec![0; n];
            f.read_exact(&mut buf).map_err(err)?;
            let raw = key
                .open_in_place(
                    nonce(&mut seq)?,
                    aead::Aad::from((len as u64).to_le_bytes()),
                    &mut buf,
                )
                .map_err(|_| INVALID)?;
            if raw.len() == len {
                buf.truncate(len);
                return Ok(buf);
            }
            let blocks = BlockBytes::read(raw.to_vec().into())?;
            if blocks.len() != len || blocks.width() != 4 {
                return Err(INVALID.into());
            }
            blocks.verify()?;
            Ok(blocks.range(0..len)?.as_slice().to_vec())
        })?;
        if f.read(&mut [0]).map_err(err)? != 0 {
            return Err(INVALID.into());
        }
        Ok(Some(cache))
    }
    pub fn write(&self, c: &KvCache) -> Result<bool> {
        // The lock covers admission plus atomic publication, not inference.
        let dir = open(&self.dir, true).map_err(err)?;
        owned(&dir, true)?;
        let start = std::time::Instant::now();
        loop {
            match dir.try_lock() {
                Ok(()) => break,
                Err(fs::TryLockError::WouldBlock) => {
                    ebo_runtime::memory::checkpoint()
                        .map_err(|_| "cancelled prefix publication")?;
                    if start.elapsed() >= std::time::Duration::from_secs(10) {
                        return Err("busy KV directory".into());
                    }
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                Err(fs::TryLockError::Error(e)) => return Err(err(e)),
            }
        }
        let path = self.path();
        if path.try_exists().map_err(err)? {
            // A racing writer may already have won. Never overwrite it.
            owned(&open(&path, false).map_err(err)?, false)?;
            return Ok(false);
        }
        let mut remaining = self.quota;
        for entry in fs::read_dir(&self.dir).map_err(err)? {
            let m = fs::symlink_metadata(entry.map_err(err)?.path()).map_err(err)?;
            if !m.is_file() {
                return Err("expected a dedicated KV directory".into());
            }
            remaining = remaining.checked_sub(m.len()).ok_or(QUOTA)?;
        }
        let mut salt = [0; 32];
        getrandom::fill(&mut salt).map_err(|_| "KV entropy unavailable")?;
        let key = self.cipher(&salt)?;
        let mut tmp = tempfile::NamedTempFile::new_in(&self.dir).map_err(err)?;
        remaining = remaining.checked_sub(32).ok_or(QUOTA)?;
        tmp.write_all(&salt).map_err(err)?;
        let mut seq = 0;
        c.write_prefix(|raw| {
            if raw.len() > MAX_RECORD {
                return Err("KV record too large".into());
            }
            let packed = BlockBytes::encode(
                raw,
                4,
                BlockPolicy {
                    codec: BlockCodec::Auto,
                    ..Default::default()
                },
            )?;
            let mut buf = packed.as_ref().map_or(raw, |x| x.as_slice()).to_vec();
            key.seal_in_place_append_tag(
                nonce(&mut seq)?,
                aead::Aad::from((raw.len() as u64).to_le_bytes()),
                &mut buf,
            )
            .map_err(|_| INVALID)?;
            remaining = remaining.checked_sub(buf.len() as u64 + 4).ok_or(QUOTA)?;
            tmp.write_all(&(buf.len() as u32).to_le_bytes())
                .map_err(err)?;
            tmp.write_all(&buf).map_err(err)
        })?;
        tmp.as_file().sync_all().map_err(err)?;
        ebo_runtime::memory::checkpoint().map_err(|_| "cancelled prefix publication")?;
        tmp.persist_noclobber(path).map_err(|e| err(e.error))?;
        dir.sync_all().map_err(err)?;
        Ok(true)
    }
}
fn nonce(counter: &mut u64) -> Result<aead::Nonce> {
    *counter = counter.checked_add(1).ok_or(INVALID)?;
    let mut value = [0; 12];
    value[4..].copy_from_slice(&counter.to_le_bytes());
    Ok(aead::Nonce::assume_unique_for_key(value))
}
