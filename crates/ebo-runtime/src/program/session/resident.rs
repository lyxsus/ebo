//! Keep the checked evaluator's actual call stack across observation gaps.
//! A cold restore replays a checkpoint once. Normal replies return directly
//! into the suspended demand without serializing or rebuilding earlier values.
use super::super::{ad::Kernels, weights::ModelCache};
use super::{
    Checked, Checkpoint, DatasetPin, Engine, Json, MAX_BYTES, METAL, PROFILE, Program, Reader,
    Receipt, Reply, Request, Value, duplicate, identity,
};
use crate::neural::device::Device;

pub struct Resident<'p> {
    program: &'p Program,
    identity: String,
    profile: &'static str,
    handles: ModelCache,
    fallback: Option<String>,
}
/// A host obtains an accepted value only by checking the pending demand.
pub struct Accepted {
    pub(super) receipt: Receipt,
    pub(super) value: Value,
    pub(super) bytes: usize,
}

pub struct Pause<'a> {
    base: &'a Checkpoint,
    pending: &'a Request,
    receipts: &'a [Receipt],
    datasets: &'a [DatasetPin],
    kernels: &'a Kernels,
    bytes: usize,
}
impl Pause<'_> {
    pub fn request(&self) -> &Request {
        self.pending
    }
    pub fn work(&self) -> Json {
        self.kernels.report()
    }
    /// Serialize only on an explicit durable checkpoint request.
    pub fn checkpoint(&self) -> Checked<Checkpoint> {
        let mut result = self.base.clone();
        result.receipts = self.receipts.to_vec();
        result.datasets = self.datasets.to_vec();
        result.pending = Some(self.pending.clone());
        result.seal = result.checksum()?;
        Ok(result)
    }
    /// Return None for an identical redelivery. A refused reply never
    /// consumes the continuation, so a host may correct it and try again.
    pub fn accept(&self, reply: Reply, permit: &str) -> Checked<Option<Accepted>> {
        if self.pending.id != reply.id {
            if duplicate(self.receipts, &reply, permit)? {
                return Ok(None);
            }
            return Err("stale or unknown request identity".into());
        }
        if self.pending.channel != permit {
            return Err("channel denied".into());
        }
        let receipt = Receipt {
            request: self.pending.clone(),
            value: reply.value,
        };
        let added = serde_json::to_vec(&receipt)
            .map_err(|e| e.to_string())?
            .len();
        let bytes = self.bytes.saturating_add(added + 1);
        if bytes > MAX_BYTES {
            return Err("resident receipt budget exceeds 64 MiB".into());
        }
        let value = self.pending.contract.decode(&receipt.value)?;
        Ok(Some(Accepted {
            receipt,
            value,
            bytes,
        }))
    }
}

impl<'p> Resident<'p> {
    pub fn new(program: &'p Program, device: Device) -> Checked<Self> {
        Self::with_model_cache_limit(program, device, 512 << 20)
    }
    /// Maximum bytes retained for reuse on this worker. Zero disables
    /// retention. A binding in the active evaluator still owns its value.
    pub fn with_model_cache_limit(
        program: &'p Program,
        device: Device,
        bytes: usize,
    ) -> Checked<Self> {
        let mut profile = PROFILE;
        let mut fallback = None;
        if device != Device::Cpu {
            let mut denied =
                |_: &str, _: &str| Err("no reads at device initialization".to_string());
            match Engine::new(program, &mut denied).enable_dense_metal() {
                Ok(()) => profile = METAL,
                Err(e) if device == Device::Auto => fallback = Some(e),
                Err(e) => return Err(e),
            }
        }
        Ok(Self {
            program,
            identity: identity(program)?,
            profile,
            handles: ModelCache::for_program(program, bytes),
            fallback,
        })
    }
    pub fn profile(&self) -> &str {
        self.profile
    }
    pub fn fallback(&self) -> Option<&str> {
        self.fallback.as_deref()
    }
    pub fn program_id(&self) -> &str {
        &self.identity
    }

    /// All per-trajectory values, observations, caches, lexical frames and
    /// optimizer state live in one fresh Engine. Only immutable archive
    /// handles survive between sessions on this resident.
    pub fn run(
        &self,
        read: &mut Reader<'_>,
        target: &str,
        session: &str,
        restore: Option<Checkpoint>,
        mut respond: impl FnMut(Pause<'_>) -> Checked<Accepted>,
    ) -> Checked<(Checkpoint, Json)> {
        let base = Checkpoint::initial(self.identity.clone(), target, session, self.profile)?;
        let mut input = base.clone();
        let mut saved = None;
        if let Some(checkpoint) = restore {
            checkpoint.inspect()?;
            if checkpoint.program != self.identity
                || checkpoint.target != target
                || checkpoint.session != session
                || checkpoint.profile != self.profile
            {
                return Err(
                    "stale checkpoint: program, target, session or device profile changed".into(),
                );
            }
            saved = Some((checkpoint.seal.clone(), checkpoint.pending.is_some()));
            input = checkpoint;
        }
        let mut reader = |from: &str, path: &str| read(from, path);
        let mut engine = Engine::new(self.program, &mut reader);
        if self.profile == METAL {
            engine.enable_dense_metal()?;
        }
        engine.use_model_cache(&self.handles);
        let kernels = engine.kernels.clone();
        let stats = kernels.clone();
        let complete = saved
            .as_ref()
            .filter(|(_, pending)| !*pending)
            .map(|(seal, _)| seal.clone());
        let prior = saved.clone();
        let mut handler = move |pending: &Request,
                                receipts: &[Receipt],
                                datasets: &[DatasetPin],
                                bytes: usize| {
            let pause = Pause {
                base: &base,
                pending,
                receipts,
                datasets,
                kernels: &kernels,
                bytes,
            };
            if let Some((seal, was_pending)) = saved.take()
                && (!was_pending || pause.checkpoint()?.seal != seal)
            {
                return Err("stale checkpoint: changed dataset or pending demand".into());
            }
            respond(pause)
        };
        // A previously pending checkpoint must reproduce that exact demand
        // before any new value is accepted. A completed one must match in full.
        let accepted = input.receipts.len();
        let result = input.evaluate(&mut engine, Some(&mut handler))?;
        if complete.is_some_and(|seal| result.seal != seal)
            || prior.is_some_and(|(_, pending)| pending && result.receipts.len() == accepted)
        {
            return Err("stale checkpoint: demand or terminal result changed".into());
        }
        Ok((result, stats.report()))
    }
}
