//! Read-only wire types. A worker sees one projection and only its own
//! requests. It needs no import resolver, address book or query program.
use crate::discovery::Result;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Shard {
    pub deployment: String,
    pub revision: String,
    pub site: usize,
    pub mask: usize,
    pub values: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Command {
    pub deployment: String,
    pub revision: String,
    pub site: usize,
    pub round: usize,
    pub attempt: usize,
    pub mask: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Fragment {
    pub command: Command,
    pub values: usize,
}

impl Shard {
    pub fn validate(&self) -> Result<()> {
        if self.site >= 4
            || self.mask == 0
            || self.mask > 255
            || self.values & !self.mask != 0
            || [&self.deployment, &self.revision]
                .iter()
                .any(|s| s.len() != 64 || !s.bytes().all(|x| x.is_ascii_hexdigit()))
        {
            return Err("invalid projection".into());
        }
        Ok(())
    }
    pub fn respond(&self, request: &Command) -> Result<Fragment> {
        self.validate()?;
        if request.site != self.site
            || request.deployment != self.deployment
            || request.revision != self.revision
            || request.mask == 0
            || request.mask & !self.mask != 0
            || !(1..=8).contains(&request.round)
            || !(1..=5).contains(&request.attempt)
        {
            return Err("request outside installed worker projection".into());
        }
        Ok(Fragment {
            command: request.clone(),
            values: self.values & request.mask,
        })
    }
}
