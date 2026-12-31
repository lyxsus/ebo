//! Private state for one bounded run. Never place the checkpoint on a
//! subscriber channel. Coordinator ownership and publication have different
//! locks so a cancellation can revoke a running coordinator.
use super::*;
use config::Client;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
};

const MAX_STATE: usize = 40 << 20;
const MAX_INTERVALS: u64 = 16;
const SCHEMA: &str = "ebo/recovery/1";

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Pending {
    pub id: Id,
    pub index: usize,
    pub worker_id: usize,
    pub boot: [u8; 16],
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    id: Id,
    input: [u8; 32],
    value: Json,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Data {
    schema: String,
    identity: RunIdentity,
    principal: [u8; 32],
    input: [u8; 32],
    interval: u64,
    consumers: BTreeSet<String>,
    stopped: bool,
    completed: bool,
    issued: Issued,
    pending: Vec<Pending>,
    accepted: BTreeMap<usize, Receipt>,
}

pub struct Ledger {
    dir: PathBuf,
    pub identity: RunIdentity,
    pub interval: u64,
    _owner: File,
}

pub enum Decision {
    Launch(Pending),
    Cached(Id, Json),
}

pub fn digest<T: Serialize>(value: &T) -> Result<[u8; 32]> {
    let mut h = Sha256::new();
    serde_json::to_writer(&mut h, value).map_err(|_| "checkpoint encoding failed")?;
    Ok(h.finalize().into())
}

fn principal(config: &Client) -> Result<[u8; 32]> {
    // No private key or endpoint address is serialized. Certificate order
    // is part of the grant. The actual peer must also pass a fresh handshake.
    let mut h = Sha256::new();
    h.update(transport::certificate(&config.tls.certificate)?.as_ref());
    for endpoint in &config.workers {
        h.update(Sha256::digest(
            transport::certificate(&endpoint.certificate)?.as_ref(),
        ));
    }
    Ok(h.finalize().into())
}

fn owner_only(path: &Path, dir: bool) -> Result<()> {
    let meta = path
        .symlink_metadata()
        .map_err(|_| "missing private run file")?;
    if !(if dir { meta.is_dir() } else { meta.is_file() }) {
        return Err("unexpected run path type".into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        // SAFETY: geteuid reads the process identity and takes no pointers.
        if meta.mode() & 0o077 != 0 || meta.uid() != unsafe { libc::geteuid() } {
            return Err("run storage must be private to its owner".into());
        }
    }
    Ok(())
}

fn lock(path: &Path, exclusive: bool) -> Result<File> {
    let mut options = OpenOptions::new();
    options.create(true).write(true).read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    let file = options
        .open(path)
        .map_err(|_| "cannot open coordinator lock")?;
    owner_only(path, false)?;
    if exclusive {
        file.try_lock()
            .map_err(|_| "run already has an active coordinator")?;
    } else {
        file.lock().map_err(|_| "cannot serialize publication")?;
    }
    Ok(file)
}

fn write(dir: &Path, state: &Data) -> Result<()> {
    use tempfile::NamedTempFile;
    let mut tmp = NamedTempFile::new_in(dir).map_err(|_| "cannot stage decision")?;
    let bytes = serde_json::to_vec(state).map_err(|_| "invalid checkpoint")?;
    if bytes.len() > MAX_STATE {
        return Err("private checkpoint limit exceeded".into());
    }
    tmp.write_all(&Sha256::digest(&bytes))
        .and_then(|_| tmp.write_all(&bytes))
        .and_then(|_| tmp.as_file().sync_all())
        .map_err(|_| "cannot persist decision")?;
    tmp.persist(dir.join("checkpoint"))
        .map_err(|_| "cannot publish decision")?;
    #[cfg(unix)]
    File::open(dir)
        .and_then(|d| d.sync_all())
        .map_err(|_| "cannot sync decision")?;
    Ok(())
}

fn read(dir: &Path) -> Result<Data> {
    let path = dir.join("checkpoint");
    owner_only(&path, false)?;
    let bytes = config::read(&path, MAX_STATE + 32)?;
    if bytes.len() < 32 || Sha256::digest(&bytes[32..])[..] != bytes[..32] {
        return Err("corrupt checkpoint".into());
    }
    let data: Data = serde_json::from_slice(&bytes[32..]).map_err(|_| "malformed checkpoint")?;
    if data.consumers.len() > 64
        || data.stopped != data.consumers.is_empty()
        || data.schema != SCHEMA
        || data.interval >= MAX_INTERVALS
        || (data.stopped && data.completed)
        || !valid_issued(&data.issued)
        || data.pending.len() > MAX_ATTEMPTS * 256
        || data.pending.iter().any(|p| {
            p.id.check().is_err()
                || p.id.run != data.identity.run
                || p.index >= ebo_runtime::program::parallel::MAX_WORKERS
                || data
                    .issued
                    .get(&p.id.task)
                    .is_none_or(|n| *n < p.id.attempt)
        })
        || data.accepted.iter().any(|(task, r)| {
            r.id.check().is_err()
                || r.id.run != data.identity.run
                || *task != r.id.task
                || data.issued.get(task) != Some(&r.id.attempt)
        })
    {
        return Err("invalid checkpoint authority".into());
    }
    Ok(data)
}

impl Ledger {
    pub fn open(dir: &Path, config: &Client, inputs: &[Json], resume: bool) -> Result<Self> {
        let input = digest(&inputs)?;
        let owner_id = principal(config)?;
        let artifact = config.program.load()?;
        if !resume {
            let mut builder = fs::DirBuilder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                builder.mode(0o700);
            }
            builder
                .create(dir)
                .map_err(|_| "expected a new private run directory")?;
        }
        owner_only(dir, true)?;
        let owner = lock(&dir.join("owner.lock"), true)?;
        let _guard = lock(&dir.join("decision.lock"), false)?;
        let data = if resume {
            let mut data = read(dir)?;
            if data.stopped {
                return Err("run cancelled".into());
            }
            if data.input != input
                || data.identity.program != artifact.pin()
                || data.identity.runtime != config::runtime()?
                || data.principal != owner_id
                || data.pending.iter().any(|p| p.index >= config.workers.len())
            {
                return Err("checkpoint input, program, runtime or grant changed".into());
            }
            if data.interval + 1 >= MAX_INTERVALS {
                return Err("resume limit reached".into());
            }
            data.interval += 1;
            data
        } else {
            Data {
                schema: SCHEMA.into(),
                identity: observe::identity(artifact.pin())?,
                principal: owner_id,
                input,
                interval: 0,
                consumers: BTreeSet::from(["owner".into()]),
                stopped: false,
                completed: false,
                issued: BTreeMap::new(),
                pending: Vec::new(),
                accepted: BTreeMap::new(),
            }
        };
        if !resume {
            write(dir, &data)?;
        }
        Ok(Self {
            dir: dir.into(),
            identity: data.identity,
            interval: data.interval,
            _owner: owner,
        })
    }

    /// Reserve the next interval only after all peers have revalidated the
    /// grant. The owner lock excludes another coordinator. A parallel cancel
    /// or retain remains effective, so reload the decision under its lock.
    pub fn activate(&self) -> Result<()> {
        let _guard = lock(&self.dir.join("decision.lock"), false)?;
        let mut state = read(&self.dir)?;
        if state.identity != self.identity || state.interval + 1 != self.interval {
            return Err("coordinator replaced".into());
        }
        if state.stopped {
            return Err("run cancelled".into());
        }
        state.interval = self.interval;
        write(&self.dir, &state)
    }

    fn update<T>(&self, edit: impl FnOnce(&mut Data) -> Result<T>) -> Result<T> {
        let _guard = lock(&self.dir.join("decision.lock"), false)?;
        let mut state = read(&self.dir)?;
        if state.identity != self.identity || state.interval != self.interval {
            return Err("coordinator replaced".into());
        }
        if state.stopped {
            return Err("run cancelled".into());
        }
        let answer = edit(&mut state)?;
        write(&self.dir, &state)?;
        Ok(answer)
    }

    pub fn trace_path(&self) -> PathBuf {
        if self.interval == 0 {
            self.dir.join("events.ndjson")
        } else {
            self.dir.join(format!("events-{:02}.ndjson", self.interval))
        }
    }

    pub fn cancelled(&self) -> bool {
        self.dir.join("cancelled").exists()
    }

    pub fn begin(
        &self,
        task: usize,
        index: usize,
        worker_id: usize,
        boot: [u8; 16],
        inputs: &[Json],
    ) -> Result<Decision> {
        self.update(|state| {
            if let Some(receipt) = state.accepted.get(&task) {
                if receipt.input != digest(&inputs)? {
                    return Err("checkpoint dependency mismatch".into());
                }
                return Ok(Decision::Cached(receipt.id, receipt.value.clone()));
            }
            if state.completed {
                return Err("missing receipt for completed run".into());
            }
            let attempt = state.issued.entry(task).or_default();
            if *attempt >= MAX_ATTEMPTS {
                return Err("task attempt limit reached".into());
            }
            *attempt += 1;
            let id = Id {
                run: self.identity.run,
                task,
                attempt: *attempt,
            };
            id.check()?;
            let pending = Pending {
                id,
                index,
                worker_id,
                boot,
            };
            // Persist the route before sending so cancel can overtake submit.
            state.pending.push(pending);
            Ok(Decision::Launch(pending))
        })
    }

    pub fn accept(
        &self,
        id: Id,
        input: [u8; 32],
        value: &Json,
        final_result: bool,
    ) -> Result<bool> {
        self.update(|state| {
            if id.run != state.identity.run || state.issued.get(&id.task) != Some(&id.attempt) {
                return Err("stale attempt".into());
            }
            if let Some(receipt) = state.accepted.get(&id.task) {
                if receipt.id != id || receipt.input != input || &receipt.value != value {
                    return Err("conflicting accepted receipt".into());
                }
                return Ok(false);
            }
            if state.completed || !state.pending.iter().any(|p| p.id == id) {
                return Err("no active attempt".into());
            }
            state.pending.retain(|p| p.id != id);
            state.accepted.insert(
                id.task,
                Receipt {
                    id,
                    input,
                    value: value.clone(),
                },
            );
            if final_result {
                state.completed = true
            }
            Ok(true)
        })
    }

    pub fn publish(&self) -> Result<()> {
        self.update(|state| {
            if state.accepted.is_empty() || state.accepted.len() != state.issued.len() {
                return Err("unfinished dependencies".into());
            }
            state.completed = true;
            Ok(())
        })
    }

    pub fn owner_active(&self) -> Result<bool> {
        let _guard = lock(&self.dir.join("decision.lock"), false)?;
        Ok(read(&self.dir)?.consumers.contains("owner"))
    }

    /// Stop reporting a retired route on every further restart. The issued
    /// counter remains monotone so late replies cannot become current again.
    pub fn retire(&self, id: Id) -> Result<()> {
        self.update(|state| {
            state.pending.retain(|route| route.id != id);
            Ok(())
        })
    }

    /// Freeze the old interval's attempt limits before any replacement
    /// can be issued. Cleanup after a delayed request is bounded by these.
    pub fn recovery(&self) -> Result<(Vec<Pending>, Issued)> {
        let _guard = lock(&self.dir.join("decision.lock"), false)?;
        let state = read(&self.dir)?;
        if state.identity != self.identity || state.interval != self.interval || state.stopped {
            return Err("recovery no longer authorized".into());
        }
        Ok((state.pending, state.issued))
    }
}

pub enum Revocation {
    Retained,
    Complete,
    Stop(Vec<Pending>),
}

pub fn retain(dir: &Path, config: &Client) -> Result<String> {
    owner_only(dir, true)?;
    let _credentials = config.tls.client()?;
    let _guard = lock(&dir.join("decision.lock"), false)?;
    let mut data = read(dir)?;
    if principal(config)? != data.principal
        || data.completed
        || data.stopped
        || data.consumers.len() >= 64
    {
        return Err("run unavailable".into());
    }
    let consumer = config::random::<16>()?
        .iter()
        .map(|n| format!("{n:02x}"))
        .collect::<String>();
    data.consumers.insert(consumer.clone());
    write(dir, &data)?;
    Ok(consumer)
}

pub fn result(dir: &Path, config: &Client, consumer: &str) -> Result<Json> {
    owner_only(dir, true)?;
    let _credentials = config.tls.client()?;
    let _guard = lock(&dir.join("decision.lock"), false)?;
    let data = read(dir)?;
    if data.identity.runtime != config::runtime()? {
        return Err("runtime changed".into());
    }
    if !data.completed
        || principal(config)? != data.principal
        || !data.consumers.contains(consumer)
        || data.identity.program != config.program.load()?.pin()
    {
        return Err("result unavailable".into());
    }
    data.accepted
        .last_key_value()
        .map(|(_, r)| r.value.clone())
        .ok_or_else(|| "missing receipt".into())
}

pub fn revoke(dir: &Path, config: &Client, consumer: &str) -> Result<Revocation> {
    let _credentials = config.tls.client()?;
    owner_only(dir, true)?;
    let _guard = lock(&dir.join("decision.lock"), false)?;
    let mut data = read(dir)?;
    if principal(config)? != data.principal
        || data.pending.iter().any(|p| p.index >= config.workers.len())
    {
        return Err("cancellation grant changed".into());
    }
    if data.completed {
        if !data.consumers.contains(consumer) {
            return Err("unknown consumer".into());
        }
        return Ok(Revocation::Complete);
    }
    if !data.stopped {
        if !data.consumers.remove(consumer) {
            return Err("unknown consumer".into());
        }
        if !data.consumers.is_empty() {
            write(dir, &data)?;
            return Ok(Revocation::Retained);
        }
    }
    data.stopped = true;
    write(dir, &data)?;
    // A cheap advisory signal accompanies the durable decision. The checked
    // state above, never marker absence, is authoritative at acceptance.
    if !dir.join("cancelled").exists() {
        let _ = lock(&dir.join("cancelled"), true);
    }
    Ok(Revocation::Stop(data.pending))
}
