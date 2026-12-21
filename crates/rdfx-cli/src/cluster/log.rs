//! Publish a bounded immutable prefix after each accepted fragment or loss.
//! An abandoned temporary file is never part of the recovery chain.
use super::{Result, err};
use rdfx_runtime::distributed::Checkpoint;
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    checkpoint: Checkpoint,
    digest: String,
}

pub(super) struct Log {
    dir: PathBuf,
    _lock: File,
}

impl Log {
    pub fn open(path: &Path) -> Result<Self> {
        fs::create_dir_all(path).map_err(err)?;
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path.join("writer.lock"))
            .map_err(err)?;
        lock.try_lock()
            .map_err(|e| format!("checkpoint busy: {e}"))?;
        Ok(Self {
            dir: path.to_owned(),
            _lock: lock,
        })
    }

    fn path(&self, n: usize) -> PathBuf {
        self.dir.join(format!("prefix-{n:02}.json"))
    }

    pub fn head(&self) -> Result<Option<Checkpoint>> {
        let mut latest: Option<Checkpoint> = None;
        for entry in fs::read_dir(&self.dir).map_err(err)? {
            let name = entry.map_err(err)?.file_name();
            let name = name.to_string_lossy();
            if name.starts_with("prefix-")
                && !(0..=12).any(|i| name == format!("prefix-{i:02}.json"))
            {
                return Err("unexpected checkpoint file".into());
            }
        }
        for n in 0..=12 {
            let path = self.path(n);
            let file = match File::open(&path) {
                Ok(file) => file,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => return Err(err(e)),
            };
            let mut bytes = vec![];
            file.take(65537).read_to_end(&mut bytes).map_err(err)?;
            if bytes.len() > 65536 {
                return Err("checkpoint exceeds 64 KiB".into());
            }
            let record: Record = serde_json::from_slice(&bytes).map_err(err)?;
            let c = record.checkpoint;
            if record.digest != c.stamp()
                || c.events().len() != n
                || !match &latest {
                    None => n == 0,
                    Some(prev) => c.extends(prev),
                }
            {
                return Err("corrupt or missing checkpoint prefix".into());
            }
            latest = Some(c);
        }
        Ok(latest)
    }

    pub fn append(&self, checkpoint: &Checkpoint) -> Result<()> {
        let record = Record {
            checkpoint: checkpoint.clone(),
            digest: checkpoint.stamp(),
        };
        let mut bytes = serde_json::to_vec(&record).map_err(err)?;
        bytes.push(b'\n');
        if bytes.len() > 65536 {
            return Err("checkpoint exceeds 64 KiB".into());
        }
        let mut file = tempfile::NamedTempFile::new_in(&self.dir).map_err(err)?;
        file.write_all(&bytes).map_err(err)?;
        file.as_file().sync_all().map_err(err)?;
        file.persist_noclobber(self.path(checkpoint.events().len()))
            .map_err(err)?;
        #[cfg(unix)]
        File::open(&self.dir)
            .and_then(|f| f.sync_all())
            .map_err(err)?;
        Ok(())
    }
}
