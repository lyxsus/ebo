//! Independent checker for the Ebo scalar register format. An artifact
//! supplies instructions and references only. All axioms, input facts and
//! obligations come from this crate and the caller's original source.
#![forbid(unsafe_code)]

pub mod command;
mod replay;
pub mod source;
mod vm;
pub use vm::Scalar;

use serde::{Deserialize, Serialize};
use serde_json::{Value as Json, json};
use sha2::{Digest, Sha256};
use source::{NS, Syntax};

pub const FORMAT: &str = "ebo-code/1";
pub const ABI: &str = include_str!("../abi-v1.json");
pub const CODE: &str = "urn:ebo:code:";
pub const MAX_BYTES: usize = 1 << 20;
pub const MAX_BITS: u64 = 65_536;
pub type Row = [String; 3];
type Result<T> = std::result::Result<T, String>;

fn content_id(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

pub fn policy_id() -> String {
    content_id(ABI.as_bytes())
}

#[derive(Debug, Copy, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum Sort {
    Int,
    Bool,
}

#[derive(Debug, Copy, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum Op {
    LoadInt(i64),
    LoadBool(bool),
    Move(u32),
    Sum([u32; 2]),
    Product([u32; 2]),
    Equal([u32; 2]),
}

impl Op {
    fn opcode(&self) -> &'static str {
        match self {
            Self::LoadInt(_) => "LoadInt",
            Self::LoadBool(_) => "LoadBool",
            Self::Move(_) => "Move",
            Self::Sum(_) => "Sum",
            Self::Product(_) => "Product",
            Self::Equal(_) => "Equal",
        }
    }
    fn operands(&self) -> &[u32] {
        match self {
            Self::LoadInt(_) | Self::LoadBool(_) => &[],
            Self::Move(i) => std::slice::from_ref(i),
            Self::Sum(v) | Self::Product(v) | Self::Equal(v) => v,
        }
    }
}

#[derive(Debug, Copy, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Instruction {
    pub sort: Sort,
    pub op: Op,
}

/// `claim` indexes the obligations, whereas `inputs` index source facts
/// followed by the conclusions of preceding lines in proof order.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Line {
    pub claim: u32,
    pub rule: u32,
    pub inputs: Vec<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Artifact {
    pub format: String,
    pub source: String,
    pub policy: String,
    pub result: u32,
    pub instructions: Vec<Instruction>,
    pub proof: Vec<Line>,
}

impl Artifact {
    /// Reconstruct the exact obligation for every field. Nodes are addressed
    /// by source occurrence, including each use of a shared definition.
    pub fn claims(&self, tree: &Syntax) -> Result<Vec<Row>> {
        if self.instructions.len() != tree.nodes().len() || self.result as usize != tree.root() {
            return Err("instruction coverage or result does not match source".into());
        }
        let id = |i: u32| {
            tree.nodes()
                .get(i as usize)
                .map(|n| n.id.as_str().to_owned())
                .ok_or_else(|| format!("invalid register {i}"))
        };
        let mut rows = vec![];
        for (node, inst) in tree.nodes().iter().zip(&self.instructions) {
            let mut add = |p: String, o: String| rows.push([node.id.as_str().into(), p, o]);
            let sort = match inst.sort {
                Sort::Int => "Int",
                Sort::Bool => "Bool",
            };
            add(format!("{NS}type"), format!("{NS}{sort}"));
            add(format!("{CODE}op"), format!("{CODE}{}", inst.op.opcode()));
            match inst.op {
                Op::LoadInt(i) => add(format!("{CODE}immediate"), format!("{NS}int:{i}")),
                Op::LoadBool(b) => add(format!("{CODE}immediate"), format!("{NS}bool:{b}")),
                _ => {
                    for (j, &operand) in inst.op.operands().iter().enumerate() {
                        add(format!("{CODE}arg{j}"), id(operand)?);
                    }
                }
            }
        }
        rows.push([
            format!("{NS}{}", tree.digest()),
            format!("{CODE}result"),
            id(self.result)?,
        ]);
        Ok(rows)
    }
}

/// Construction requires successful independent proof replay. No public
/// deserializer or mutable access to checked instructions is provided.
pub struct Verified {
    artifact: Artifact,
    order: Vec<usize>,
}

impl Verified {
    pub fn receipt(&self) -> Json {
        let a = &self.artifact;
        json!({"verified":true,"format":FORMAT,"source":a.source,"policy":a.policy,
               "instructions":a.instructions.len(),"steps":a.proof.len(),
               "result":a.result,"resultType":a.instructions[a.result as usize].sort})
    }
}

pub fn verify(source: &str, wire: &[u8]) -> Result<Verified> {
    if wire.len() > MAX_BYTES {
        return Err("artifact exceeds 1 MiB".into());
    }
    let artifact: Artifact =
        serde_json::from_slice(wire).map_err(|e| format!("invalid artifact: {e}"))?;
    // Serde can decode a positional array into a named struct. Require the
    // documented object form while permitting harmless field reordering.
    let raw: Json = serde_json::from_slice(wire).map_err(|e| e.to_string())?;
    if serde_json::to_value(&artifact).map_err(|e| e.to_string())? != raw {
        return Err("invalid artifact field shape".into());
    }
    if artifact.format != FORMAT || artifact.policy != policy_id() {
        return Err("unrecognized compiler format or policy".into());
    }
    let tree = Syntax::parse(source)?;
    if artifact.source != tree.digest() {
        return Err("artifact belongs to a different source".into());
    }
    let goals = artifact.claims(&tree)?;
    replay::check(tree.rows(), goals, &artifact.proof)?;
    let order = vm::schedule(&artifact.instructions)?;
    Ok(Verified { artifact, order })
}

impl Verified {
    /// Only numeric register IDs, typed literals and fixed tokens reach rustc.
    pub fn native_source(&self) -> String {
        let mut text = String::from("fn main(){\n");
        let mut needed = vec![false; self.artifact.instructions.len()];
        needed[self.artifact.result as usize] = true;
        for &i in self.order.iter().rev() {
            if needed[i] {
                for &j in self.artifact.instructions[i].op.operands() {
                    needed[j as usize] = true;
                }
            }
        }
        for &i in &self.order {
            if !needed[i] {
                continue;
            }
            let rhs = match self.artifact.instructions[i].op {
                Op::LoadInt(x) => format!("std::hint::black_box({x}i128)"),
                Op::LoadBool(x) => x.to_string(),
                Op::Move(j) => format!("r{j}"),
                Op::Sum([a, b]) => format!("r{a}+r{b}"),
                Op::Product([a, b]) => format!("r{a}*r{b}"),
                Op::Equal([a, b]) => format!("r{a}==r{b}"),
            };
            text.push_str(&format!("let r{i}={rhs};\n"));
        }
        text.push_str(&format!("println!(\"{{}}\",r{});}}", self.artifact.result));
        text
    }
}
