use crate::{Result, hash, json};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Operation {
    pub id: u16,
    pub indices: Vec<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Bank {
    pub format: String,
    pub probe_seed: u64,
    pub probe_count: usize,
    pub rows: Vec<Operation>,
}

#[derive(Clone, Debug, Serialize, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Key {
    pub id: u16,
    pub sha256: String,
}

/// The short labels select operations. The full digest checks the ordered
/// gather map. Optional explicit probe bits reproduce the extraction labels
/// without depending on a particular training framework's PRNG.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Contract {
    pub width: usize,
    pub probe_seed: u64,
    pub probe_count: usize,
    pub operations: Vec<Key>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub challenges: Option<Vec<Vec<u8>>>,
}

#[derive(Clone, Debug)]
pub struct Bound {
    contract: Contract,
    rows: Vec<Vec<usize>>,
}

fn digest(indices: &[usize]) -> String {
    let mut state = Sha256::new();
    state.update(b"ebo.gather.v1\0");
    state.update((indices.len() as u64).to_le_bytes());
    for &index in indices {
        state.update((index as u64).to_le_bytes())
    }
    format!("{:x}", state.finalize())
}

impl Bank {
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        json(bytes)
    }
    pub fn contract(&self, challenges: Option<Vec<Vec<u8>>>) -> Result<Contract> {
        let width = self
            .rows
            .first()
            .ok_or("empty operation bank")?
            .indices
            .len();
        let contract = Contract {
            width,
            probe_seed: self.probe_seed,
            probe_count: self.probe_count,
            operations: self
                .rows
                .iter()
                .map(|row| Key {
                    id: row.id,
                    sha256: digest(&row.indices),
                })
                .collect(),
            challenges,
        };
        contract.bind(self)?;
        Ok(contract)
    }
}

impl Contract {
    pub fn identifiers(&self) -> Vec<u16> {
        self.operations.iter().map(|o| o.id).collect()
    }
    pub fn digest(&self) -> String {
        ebo_binary::digest(&serde_json::to_vec(self).unwrap())
    }
    pub(crate) fn validate(&self) -> Result<()> {
        if !(1..=4096).contains(&self.width)
            || !(1..=4096).contains(&self.operations.len())
            || self.width * self.operations.len() > 1 << 20
            || self.probe_seed > i64::MAX as u64
            || self.probe_count > 4096
        {
            return Err("bank contract outside finite limits".into());
        }
        let mut ids = BTreeSet::new();
        for op in &self.operations {
            if !hash(&op.sha256) || !ids.insert(op.id) {
                return Err("duplicate identifier or malformed operation digest".into());
            }
        }
        if let Some(probes) = &self.challenges
            && (probes.is_empty()
                || probes.len() != self.probe_count
                || self.probe_count > (1 << 24) / (self.operations.len() * self.width)
                || probes
                    .iter()
                    .any(|probe| probe.len() != self.width || probe.iter().any(|&v| v > 1)))
        {
            return Err("invalid binary probe challenge dimensions or values".into());
        }
        Ok(())
    }
    pub fn bind(&self, bank: &Bank) -> Result<Bound> {
        self.validate()?;
        if bank.format != "ebo-bank/1"
            || bank.probe_seed != self.probe_seed
            || bank.probe_count != self.probe_count
        {
            return Err("operation bank version or probe context mismatch".into());
        }
        if bank.rows.len() != self.operations.len() {
            return Err("wrong operation bank cardinality".into());
        }
        let mut by_id = BTreeMap::new();
        for row in &bank.rows {
            if row.indices.len() != self.width || row.indices.iter().any(|&i| i >= self.width) {
                return Err(format!(
                    "operation {} has invalid gather width or index",
                    row.id
                ));
            }
            if by_id.insert(row.id, &row.indices).is_some() {
                return Err(format!("ambiguous operation {}", row.id));
            }
        }
        let mut rows = Vec::with_capacity(self.operations.len());
        for op in &self.operations {
            let indices = by_id
                .remove(&op.id)
                .ok_or_else(|| format!("missing operation {}", op.id))?;
            if digest(indices) != op.sha256 {
                return Err(format!("operation {} content mismatch", op.id));
            }
            if let Some(challenges) = &self.challenges {
                let mut sha = Sha256::new();
                for probe in challenges {
                    sha.update(indices.iter().map(|&i| probe[i]).collect::<Vec<_>>());
                }
                let sig = sha.finalize();
                if u16::from_be_bytes([sig[0], sig[1]]) != op.id {
                    return Err(format!("operation {} probe mismatch", op.id));
                }
            }
            rows.push(indices.clone());
        }
        Ok(Bound {
            contract: self.clone(),
            rows,
        })
    }
}

impl Bound {
    pub fn rows(&self) -> &[Vec<usize>] {
        &self.rows
    }
    pub fn contract(&self) -> &Contract {
        &self.contract
    }

    /// Deliberately literal oracle. Perform one whole gather per action.
    pub fn apply(&self, mut payload: Vec<i64>, actions: &[usize]) -> Result<Vec<i64>> {
        if payload.len() != self.contract.width {
            return Err("input payload width mismatch".into());
        }
        for &op in actions {
            let row = self.rows.get(op).ok_or("action outside operation bank")?;
            payload = row.iter().map(|&i| payload[i]).collect();
        }
        Ok(payload)
    }
}
