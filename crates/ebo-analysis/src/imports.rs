//! Snapshot-local import facts. No linker or runtime dependency.
use ebo_syntax::{Diagnostic, TextRange};
use std::collections::BTreeSet;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reference {
    pub owner: usize,
    pub binding: usize,
    pub range: TextRange,
    pub member: String,
    pub path: String,
    pub standard_iri: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Opening {
    pub owner: usize,
    pub range: TextRange,
    pub expression: String,
    pub namespace: String,
    pub members: BTreeSet<String>,
    pub shadowed: BTreeSet<String>,
    pub overlapping: BTreeSet<String>,
    pub ambiguous: BTreeSet<String>,
    pub exported: BTreeSet<String>,
    pub public: bool,
    pub references: Vec<Reference>,
}

impl Opening {
    pub fn used(&self) -> BTreeSet<&str> {
        self.references
            .iter()
            .map(|r| r.member.as_str())
            .chain(self.exported.iter().map(String::as_str))
            .collect()
    }

    pub fn unused(&self) -> Vec<&str> {
        let used = self.used();
        self.members
            .iter()
            .map(String::as_str)
            .filter(|key| !used.contains(key))
            .collect()
    }

    pub fn diagnostics(&self) -> Vec<Diagnostic> {
        let mut result = Vec::new();
        let mut report = |code, message| {
            result.push(Diagnostic {
                code,
                range: self.range,
                message,
            })
        };
        if !self.public
            && self.references.is_empty()
            && self.exported.is_empty()
            && self.overlapping.is_empty()
        {
            report("L002", format!("Unused opening of {}", self.expression));
        }
        for name in &self.shadowed {
            report(
                "L003",
                format!("Local declaration hides {}::{name}", self.expression),
            );
        }
        for name in &self.ambiguous {
            report(
                "L004",
                format!("Ambiguous opened name {name} from {}", self.expression),
            );
        }
        result
    }
}
