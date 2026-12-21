use crate::{Contract, Result, hash, json};
use ebo_binary::DType;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Domain {
    pub states: Vec<usize>,
    pub events: usize,
    pub actions: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Origin {
    pub run: String,
    pub source: String,
    pub sha256: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Resource {
    pub path: String,
    pub name: String,
    pub dtype: String,
    pub shape: Vec<usize>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Spec {
    pub format: String,
    pub entry: String,
    pub origin: Origin,
    pub evidence: String,
    pub tensors: Vec<Resource>,
    pub domain: Domain,
    pub bank: Contract,
}

#[derive(Clone, Debug, Serialize, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Step {
    pub next: Vec<usize>,
    pub actions: Vec<usize>,
}

/// A complete finite observation, with the event axis varying fastest.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Table {
    pub format: String,
    pub source_sha256: String,
    pub domain: Domain,
    pub identifiers: Vec<u16>,
    pub probe_seed: u64,
    pub probe_count: usize,
    pub rows: Vec<Step>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Input {
    pub state: Vec<usize>,
    pub payload: Vec<i64>,
    pub events: Vec<usize>,
}
impl Input {
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        json(bytes)
    }
    pub fn validate(&self, spec: &Spec) -> Result<()> {
        spec.bank.validate()?;
        spec.domain.id(&self.state, 0)?;
        if self.events.len() > 4096 || self.events.iter().any(|&e| e >= spec.domain.events) {
            return Err("invalid event stream".into());
        }
        if self.payload.len() != spec.bank.width
            || self.events.len() > (1 << 24) / spec.bank.width / spec.domain.actions
        {
            return Err("wrong payload width or input exceeds replay budget".into());
        }
        Ok(())
    }
}

impl Domain {
    pub fn size(&self) -> Result<usize> {
        if self.states.is_empty()
            || self.states.len() > 16
            || self.states.contains(&0)
            || self.events == 0
            || !(1..=64).contains(&self.actions)
        {
            return Err("invalid transition domain".into());
        }
        self.states.iter().try_fold(self.events, |n, k| {
            n.checked_mul(*k)
                .filter(|&x| x <= 65536)
                .ok_or_else(|| "transition domain exceeds 65536 cases".to_owned())
        })
    }
    pub fn coords(&self, id: usize) -> Result<(Vec<usize>, usize)> {
        if id >= self.size()? {
            return Err("case index out of bounds".into());
        }
        let mut k = id / self.events;
        let mut state = vec![0; self.states.len()];
        for (x, &n) in state.iter_mut().zip(&self.states).rev() {
            *x = k % n;
            k /= n;
        }
        Ok((state, id % self.events))
    }
    pub fn id(&self, state: &[usize], event: usize) -> Result<usize> {
        self.size()?;
        if state.len() != self.states.len() || event >= self.events {
            return Err("state rank or event outside domain".into());
        }
        let mut i = 0;
        for (&x, &n) in state.iter().zip(&self.states) {
            if x >= n {
                return Err("state outside domain".into());
            }
            i = i * n + x;
        }
        Ok(i * self.events + event)
    }
    pub fn check(&self, step: &Step, bank_size: usize) -> Result<()> {
        self.id(&step.next, 0)?;
        if step.actions.len() != self.actions || step.actions.iter().any(|&a| a >= bank_size) {
            return Err("invalid action schedule".into());
        }
        Ok(())
    }
}

impl Spec {
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let spec: Self = json(bytes)?;
        if spec.format != "ebo-skill/1"
            || !spec.entry.ends_with(".ebo")
            || !spec.origin.source.ends_with(".ebo")
            || !spec.evidence.ends_with(".json")
            || spec.origin.run.trim().is_empty()
            || !hash(&spec.origin.sha256)
        {
            return Err("invalid skill format, origin or entry".into());
        }
        spec.bank.validate()?;
        if spec.domain.size()? > (1 << 24) / spec.bank.width / spec.domain.actions {
            return Err("skill exceeds reference replay limit".into());
        }
        let mut unique = BTreeSet::new();
        for tensor in &spec.tensors {
            if !tensor.path.ends_with(".safetensors")
                || !unique.insert((&tensor.path, &tensor.name))
            {
                return Err("duplicate or invalid resource declaration".into());
            }
            let dtype = tensor.dtype.parse::<DType>()?;
            dtype.byte_len(ebo_binary::elements(&tensor.shape)?)?;
        }
        Ok(spec)
    }
}

impl Table {
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let table: Self = json(bytes)?;
        table.validate()?;
        Ok(table)
    }
    pub fn validate(&self) -> Result<()> {
        if self.format != "ebo-trace/1"
            || !hash(&self.source_sha256)
            || self.domain.size()? != self.rows.len()
            || self.identifiers.is_empty()
            || self.identifiers.len() > 4096
            || self.identifiers.iter().collect::<BTreeSet<_>>().len() != self.identifiers.len()
        {
            return Err("invalid, ambiguous or incomplete transition evidence".into());
        }
        for (id, row) in self.rows.iter().enumerate() {
            self.domain
                .check(row, self.identifiers.len())
                .map_err(|e| format!("case {id}: {e}"))?;
        }
        Ok(())
    }
    pub fn matches(&self, spec: &Spec) -> Result<()> {
        self.validate()?;
        if self.source_sha256 != spec.origin.sha256
            || self.domain != spec.domain
            || self.identifiers != spec.bank.identifiers()
            || self.probe_seed != spec.bank.probe_seed
            || self.probe_count != spec.bank.probe_count
        {
            return Err("evidence does not match the source, domain or operation contract".into());
        }
        Ok(())
    }
    pub fn step(&self, state: &[usize], event: usize) -> Result<&Step> {
        self.rows
            .get(self.domain.id(state, event)?)
            .ok_or_else(|| "missing transition".into())
    }
}
