//! The coarsest deterministic quotient for observations under finite
//! point assignments. Every transition stays within the same domain.
use super::{Edit, Result};
use std::collections::{BTreeMap, HashSet, VecDeque};

/// IDs are canonicalized by first input, independent of hash iteration.
fn classify<K: Ord>(keys: impl Iterator<Item = K>) -> Vec<u8> {
    let mut map = BTreeMap::new();
    keys.map(|k| {
        let next = map.len() as u8;
        *map.entry(k).or_insert(next)
    })
    .collect()
}

pub(super) struct Machine {
    pub encoder: Vec<u8>,
    pub decoder: Vec<u8>,
    pub steps: Vec<u8>,
    pub levels: Vec<usize>,
}

fn count(states: &[u8]) -> usize {
    usize::from(*states.iter().max().expect("nonempty finite domain")) + 1
}

impl Machine {
    pub fn derive(outputs: &[u8], edits: &[Edit]) -> Result<Self> {
        let mut encoder = classify(outputs.iter().copied());
        let mut levels = vec![count(&encoder)];
        loop {
            let next = classify((0..outputs.len()).map(|mask| {
                let mut signature = vec![encoder[mask]];
                signature.extend(edits.iter().map(|op| encoder[op.apply(mask)]));
                signature
            }));
            if next == encoder {
                break;
            }
            levels.push(count(&next));
            encoder = next;
        }
        let n = count(&encoder);
        let mut decoder = vec![0; n];
        let mut steps = vec![0; n * edits.len()];
        for (x, &code) in encoder.iter().enumerate() {
            let s = usize::from(code);
            decoder[s] = outputs[x];
            for (i, op) in edits.iter().enumerate() {
                steps[s * edits.len() + i] = encoder[op.apply(x)];
            }
        }
        // Check all representatives, including no-op and repeated edits.
        for (x, &code) in encoder.iter().enumerate() {
            let s = usize::from(code);
            if decoder[s] != outputs[x]
                || edits
                    .iter()
                    .enumerate()
                    .any(|(i, op)| steps[s * edits.len() + i] != encoder[op.apply(x)])
            {
                return Err("invalid finite quotient".into());
            }
        }
        Ok(Self {
            encoder,
            decoder,
            steps,
            levels,
        })
    }

    /// Breadth first over pairs of *states*. A pair of worlds with the
    /// same state is indistinguishable for every allowed continuation.
    pub fn distinguish(&self, a: usize, b: usize, edits: &[Edit]) -> Result<Option<Vec<Edit>>> {
        let (x, y) = (self.encoder[a], self.encoder[b]);
        if x == y {
            return Ok(None);
        }
        let mut queue = VecDeque::from([(x, y, vec![])]);
        let mut seen = HashSet::from([(x, y)]);
        while let Some((x, y, path)) = queue.pop_front() {
            if self.decoder[x as usize] != self.decoder[y as usize] {
                return Ok(Some(path));
            }
            for (i, &edit) in edits.iter().enumerate() {
                let advance = |state: u8| self.steps[usize::from(state) * edits.len() + i];
                let pair = (advance(x), advance(y));
                if pair.0 != pair.1 && seen.insert(pair) {
                    let mut next = path.clone();
                    next.push(edit);
                    queue.push_back((pair.0, pair.1, next));
                }
            }
        }
        Err("two quotient codes admit no distinguishing continuation".into())
    }
}
