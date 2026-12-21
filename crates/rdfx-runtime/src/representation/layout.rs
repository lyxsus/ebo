//! Alternative executable realizations of the same finite observation.
//! The plan byte count covers layout-specific tables. The contract,
//! dictionary and provenance stay shared and are charged separately.
use super::{Edit, Result, Strategy, machine::Machine};
use serde_json::{Value as Json, json};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Ord, PartialOrd, Eq, PartialEq)]
pub(super) struct Node {
    bit: u8,
    low: u16,
    high: u16,
}

pub(super) enum Layout {
    Bitmap(Vec<u8>),
    Index(Vec<u8>),
    Quotient {
        encode: Vec<u8>,
        transitions: Vec<u8>,
        decode: Vec<u8>,
    },
    Residual {
        root: u16,
        nodes: Vec<Node>,
        used: u8,
    },
    Predictor {
        split: u8,
        labels: [u8; 2],
        fixes: Vec<(u8, u8)>,
    },
}

fn bits(n: usize) -> usize {
    if n <= 1 {
        0
    } else {
        usize::BITS as usize - (n - 1).leading_zeros() as usize
    }
}

fn compile(
    outputs: &[u8],
    pos: usize,
    bit: usize,
    nodes: &mut Vec<Node>,
    memo: &mut BTreeMap<Node, u16>,
) -> u16 {
    if bit == outputs.len() {
        return u16::from(outputs[pos]);
    }
    let low = compile(outputs, pos, bit << 1, nodes, memo);
    let high = compile(outputs, pos | bit, bit << 1, nodes, memo);
    if low == high {
        return low;
    }
    let key = Node {
        bit: bit as u8,
        low,
        high,
    };
    *memo.entry(key).or_insert_with(|| {
        nodes.push(key);
        255 + nodes.len() as u16
    })
}

impl Layout {
    pub fn build(strategy: Strategy, outputs: &[u8], machine: &Machine) -> Self {
        match strategy {
            Strategy::Bitmap => Self::Bitmap(outputs.to_vec()),
            Strategy::Index => Self::Index(outputs.to_vec()),
            Strategy::Quotient => Self::Quotient {
                encode: machine.encoder.clone(),
                transitions: machine.steps.clone(),
                decode: machine.decoder.clone(),
            },
            Strategy::Residual => {
                let mut nodes = vec![];
                let root = compile(outputs, 0, 1, &mut nodes, &mut BTreeMap::new());
                let used = nodes.iter().fold(0, |a, b| a | b.bit);
                Self::Residual { root, nodes, used }
            }
            Strategy::Predictor => {
                // Fit the best one-bit majority decision stump. Keep an
                // explicit dictionary of every incorrect prediction.
                let (split, labels, fixes) = (0..outputs.len().ilog2())
                    .map(|i| {
                        let split = 1u8 << i;
                        let mut counts = [[0usize; 256]; 2];
                        for (mask, &label) in outputs.iter().enumerate() {
                            counts[usize::from(mask as u8 & split != 0)][label as usize] += 1;
                        }
                        let labels = counts
                            .map(|c| c.iter().enumerate().max_by_key(|(_, n)| *n).unwrap().0 as u8);
                        let fixes: Vec<_> = outputs
                            .iter()
                            .enumerate()
                            .filter_map(|(m, &v)| {
                                (labels[usize::from(m as u8 & split != 0)] != v)
                                    .then_some((m as u8, v))
                            })
                            .collect();
                        (split, labels, fixes)
                    })
                    .min_by_key(|(_, _, e)| e.len())
                    .unwrap();
                Self::Predictor {
                    split,
                    labels,
                    fixes,
                }
            }
            Strategy::Auto => unreachable!("automatic selection compares concrete layouts"),
        }
    }

    pub fn strategy(&self) -> Strategy {
        match self {
            Self::Bitmap(_) => Strategy::Bitmap,
            Self::Index(_) => Strategy::Index,
            Self::Quotient { .. } => Strategy::Quotient,
            Self::Residual { .. } => Strategy::Residual,
            Self::Predictor { .. } => Strategy::Predictor,
        }
    }

    /// A byte is used as the in-memory register. Only the required low
    /// bits cross a packed batch boundary. Sparse lists are self-delimiting.
    pub fn encode(&self, mask: usize) -> Vec<u8> {
        let m = mask as u8;
        match self {
            Self::Quotient { encode, .. } => vec![encode[mask]],
            Self::Index(_) => (0..8).filter(|i| m & (1 << i) != 0).collect(),
            Self::Residual { used, .. } => vec![compress(m, *used)],
            _ => vec![m],
        }
    }

    fn mask(&self, code: &[u8]) -> usize {
        match self {
            Self::Index(_) => code.iter().fold(0, |a, i| a | 1usize << i),
            Self::Residual { used, .. } => usize::from(expand(code[0], *used)),
            _ => usize::from(code[0]),
        }
    }

    /// The decoder also tells the debugger when the stump needed repair.
    pub fn read(&self, code: &[u8]) -> (u8, bool) {
        let m = self.mask(code);
        let label = match self {
            Self::Bitmap(table) | Self::Index(table) => table[m],
            Self::Quotient { decode, .. } => decode[m],
            Self::Residual { root, nodes, .. } => {
                let mut at = *root;
                while at >= 256 {
                    let node = nodes[(at - 256) as usize];
                    at = if m & usize::from(node.bit) == 0 {
                        node.low
                    } else {
                        node.high
                    };
                }
                at as u8
            }
            Self::Predictor {
                split,
                labels,
                fixes,
            } => {
                if let Ok(i) = fixes.binary_search_by_key(&(m as u8), |x| x.0) {
                    return (fixes[i].1, true);
                }
                labels[usize::from(m & usize::from(*split) != 0)]
            }
        };
        (label, false)
    }

    pub fn update(&self, code: &[u8], edits: &[Edit], slot: usize) -> Vec<u8> {
        if let Self::Quotient { transitions, .. } = self {
            return vec![transitions[usize::from(code[0]) * edits.len() + slot]];
        }
        self.encode(edits[slot].apply(self.mask(code)))
    }

    pub fn width(&self, n: usize) -> usize {
        match self {
            Self::Quotient { decode, .. } => bits(decode.len()),
            Self::Residual { used, .. } => used.count_ones() as usize,
            Self::Index(_) => bits(n + 1) + n * bits(n),
            _ => n,
        }
    }

    pub fn valid(&self, code: &[u8], n: usize) -> bool {
        match self {
            Self::Index(_) => {
                code.windows(2).all(|w| w[0] < w[1]) && code.iter().all(|&i| usize::from(i) < n)
            }
            Self::Quotient { decode, .. } => code.len() == 1 && usize::from(code[0]) < decode.len(),
            _ => code.len() == 1 && usize::from(code[0]) < (1 << self.width(n)),
        }
    }

    fn program(&self) -> Vec<u8> {
        // Array lengths follow from the checked domain and edit alphabet.
        let mut bytes = vec![self.strategy() as u8];
        match self {
            Self::Bitmap(t) | Self::Index(t) => bytes.extend(t),
            Self::Quotient {
                encode,
                transitions,
                decode,
            } => {
                bytes.extend(encode);
                bytes.extend(decode);
                bytes.extend(transitions);
            }
            Self::Residual { root, nodes, used } => {
                bytes.push(*used);
                bytes.extend(root.to_le_bytes());
                for node in nodes {
                    bytes.push(node.bit);
                    bytes.extend(node.low.to_le_bytes());
                    bytes.extend(node.high.to_le_bytes());
                }
            }
            Self::Predictor {
                split,
                labels,
                fixes,
            } => {
                bytes.push(*split);
                bytes.extend(labels);
                for &(m, y) in fixes {
                    bytes.extend([m, y]);
                }
            }
        }
        bytes
    }

    pub fn certificate(
        &self,
        outputs: &[u8],
        edits: &[Edit],
        copies: usize,
    ) -> Result<(usize, Json)> {
        let n = outputs.len().ilog2() as usize;
        let mut repairs = 0;
        for (mask, &expected) in outputs.iter().enumerate() {
            let code = self.encode(mask);
            if !self.valid(&code, n) {
                return Err("invalid encoded state".into());
            }
            let (label, repair) = self.read(&code);
            repairs += usize::from(repair);
            if label != expected {
                return Err(format!("decoder mismatch at mask {mask}"));
            }
            for (slot, op) in edits.iter().enumerate() {
                if self.update(&code, edits, slot) != self.encode(op.apply(mask)) {
                    return Err(format!("transition mismatch at mask {mask} edit {slot}"));
                }
            }
        }
        let bytes = self.program();
        let width = self.width(n);
        let cost = bytes.len() + (width * copies).div_ceil(8);
        let mut report = json!({"strategy":self.strategy(),"programBytes":bytes.len(),"worstBits":width,
            "costBytes":cost,"statesChecked":outputs.len(),"transitionsChecked":outputs.len()*edits.len(),
            "repairs":repairs,"programDigest":rdfx_modules::content_id(&bytes)});
        match self {
            Self::Predictor {
                split,
                labels,
                fixes,
            } => {
                report["split"] = json!(split.trailing_zeros());
                report["labels"] = json!(labels);
                report["exceptions"] = json!(fixes);
            }
            Self::Residual { nodes, used, .. } => {
                report["nodes"] = json!(nodes.len());
                report["essential"] = json!(used);
            }
            _ => (),
        }
        Ok((cost, report))
    }

    pub fn pack(&self, n: usize, masks: &[usize]) -> Result<Vec<u8>> {
        let mut bytes = vec![];
        let mut cursor = 0usize;
        let mut push = |v: u8, len: usize| {
            for i in 0..len {
                if cursor.is_multiple_of(8) {
                    bytes.push(0u8);
                }
                bytes[cursor / 8] |= ((v >> i) & 1) << (cursor % 8);
                cursor += 1;
            }
        };
        // At most 256 source words. Avoid allocating per packed record.
        let codes: Vec<_> = (0..1 << n).map(|m| self.encode(m)).collect();
        for &mask in masks {
            let code = codes.get(mask).ok_or("mask outside finite contract")?;
            if matches!(self, Self::Index(_)) {
                push(code.len() as u8, bits(n + 1));
                for i in code {
                    push(*i, bits(n));
                }
            } else {
                push(code[0], self.width(n));
            }
        }
        Ok(bytes)
    }

    pub fn unpack(&self, n: usize, bytes: &[u8], count: usize) -> Result<Vec<u8>> {
        let mut cursor = 0usize;
        let mut pop = |len: usize| -> Result<u8> {
            let mut v = 0;
            for i in 0..len {
                v |= ((bytes.get(cursor / 8).ok_or("truncated batch")? >> (cursor % 8)) & 1) << i;
                cursor += 1;
            }
            Ok(v)
        };
        let mut out = Vec::with_capacity(count);
        let mut code = Vec::with_capacity(8);
        for _ in 0..count {
            code.clear();
            if matches!(self, Self::Index(_)) {
                let len = pop(bits(n + 1))? as usize;
                if len > n {
                    return Err("invalid index length".into());
                }
                for _ in 0..len {
                    code.push(pop(bits(n))?);
                }
            } else {
                code.push(pop(self.width(n))?);
            }
            if !self.valid(&code, n) {
                return Err("noncanonical representation".into());
            }
            out.push(self.read(&code).0);
        }
        if cursor.div_ceil(8) != bytes.len()
            || (!cursor.is_multiple_of(8) && bytes[cursor / 8] >> (cursor % 8) != 0)
        {
            return Err("trailing bytes or nonzero padding".into());
        }
        Ok(out)
    }
}

fn compress(mask: u8, used: u8) -> u8 {
    let mut out = 0;
    let mut i = 0;
    for b in 0..8 {
        if used & (1 << b) != 0 {
            out |= ((mask >> b) & 1) << i;
            i += 1;
        }
    }
    out
}
fn expand(code: u8, used: u8) -> u8 {
    let mut out = 0;
    let mut i = 0;
    for b in 0..8 {
        if used & (1 << b) != 0 {
            out |= ((code >> i) & 1) << b;
            i += 1;
        }
    }
    out
}
