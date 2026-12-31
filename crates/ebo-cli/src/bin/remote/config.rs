use super::*;
use ebo_runtime::program::parallel::{MAX_WORKERS, SOURCE_LIMIT};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::Read,
    net::SocketAddr,
    path::{Path, PathBuf},
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tls {
    pub ca: PathBuf,
    pub certificate: PathBuf,
    pub key: PathBuf,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Program {
    pub source: PathBuf,
    pub sha256: String,
    pub entry: Entry,
    pub target: String,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Artifact {
    pub source: String,
    pub entry: Entry,
    pub target: String,
}

impl Program {
    pub fn load(&self) -> Result<Artifact> {
        let source = read(&self.source, SOURCE_LIMIT)?;
        if self.sha256 != format!("{:x}", Sha256::digest(&source))
            || self.target.is_empty()
            || self.target.len() > 256
        {
            return Err("pinned program or target mismatch".into());
        }
        Ok(Artifact {
            source: String::from_utf8(source).map_err(|_| "source must be UTF-8")?,
            entry: self.entry,
            target: self.target.clone(),
        })
    }
}

impl Artifact {
    pub fn pin(&self) -> [u8; 32] {
        let mut hash = Sha256::new();
        hash.update(b"ebo/remote/artifact/1");
        hash.update([match self.entry {
            Entry::Function => 0,
            Entry::Plan => 1,
        }]);
        hash.update((self.target.len() as u32).to_be_bytes());
        hash.update(self.target.as_bytes());
        hash.update(self.source.as_bytes());
        hash.finalize().into()
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Server {
    pub listen: SocketAddr,
    pub worker_id: usize,
    pub tls: Tls,
    pub controller: PathBuf,
    #[serde(default)]
    pub observers: Vec<PathBuf>,
    pub program: Program,
    pub budget: Budget,
    #[serde(default)]
    pub diagnostic: bool,
    #[serde(default)]
    pub allow_terminate: bool,
    pub capacity: usize,
}

impl Server {
    pub fn check(&self) -> Result<()> {
        self.budget.check()?;
        if self.worker_id > u32::MAX as usize
            || self.observers.len() > 16
            || !(1..=MAX_RUNNING).contains(&self.capacity)
        {
            return Err("invalid worker configuration".into());
        }
        Ok(())
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Endpoint {
    pub address: SocketAddr,
    pub server_name: String,
    pub certificate: PathBuf,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Client {
    pub tls: Tls,
    pub workers: Vec<Endpoint>,
    pub program: Program,
    pub budget: Budget,
    #[serde(default)]
    pub mode: Mode,
    #[serde(default)]
    pub retries: usize,
}

impl Client {
    pub fn check(&self) -> Result<()> {
        self.budget.check()?;
        if !(1..=MAX_WORKERS).contains(&self.workers.len()) || self.retries >= MAX_ATTEMPTS {
            return Err("invalid worker or retry count".into());
        }
        Ok(())
    }
}

pub fn read(path: &Path, limit: usize) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    let f = File::open(path).map_err(|_| "cannot open input file")?;
    if !f.metadata().is_ok_and(|m| m.is_file()) {
        return Err("expected a regular input file".into());
    }
    f.take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "cannot read file")?;
    if bytes.len() > limit {
        return Err("input file too large".into());
    }
    Ok(bytes)
}

pub fn load<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T> {
    serde_json::from_slice(&read(path, MAX_MESSAGE)?).map_err(|_| "invalid input file".into())
}

pub fn random<const N: usize>() -> Result<[u8; N]> {
    let mut value = [0u8; N];
    getrandom::fill(&mut value).map_err(|_| "identity generation failed")?;
    Ok(value)
}

pub fn runtime() -> Result<[u8; 32]> {
    static HASH: std::sync::OnceLock<[u8; 32]> = std::sync::OnceLock::new();
    if let Some(pin) = HASH.get() {
        return Ok(*pin);
    }
    let mut file = File::open(std::env::current_exe().map_err(|_| "unknown binary")?)
        .map_err(|_| "cannot read binary")?;
    let mut digest = Sha256::new();
    std::io::copy(&mut file, &mut digest).map_err(|_| "cannot hash binary")?;
    Ok(*HASH.get_or_init(|| digest.finalize().into()))
}
