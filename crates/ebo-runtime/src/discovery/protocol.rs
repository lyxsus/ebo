//! Optimal batch reads for a small finite observer. Cost is counted in
//! total reads over all compatible assignments, so no rounding affects ties.
use super::{Result, residual};
use crate::exact::integer;
use serde_json::{Value as Json, json};
use std::collections::{BTreeMap, BTreeSet};

type Mask = usize;
type State = (Mask, Mask, usize); // known positions, their values, remaining rounds

fn subsets(bits: Mask) -> impl Iterator<Item = Mask> {
    std::iter::successors(Some(bits), move |&x| (x != 0).then(|| (x - 1) & bits))
}

#[derive(Default, Clone, Copy)]
struct Cost<A> {
    reads: usize,
    worst: usize,
    batch: Mask,
    answer: Option<A>,
}

struct Search<'a, A> {
    answers: &'a [A],
    memo: BTreeMap<State, Cost<A>>,
    remaining: usize,
}

impl<A: Copy + Default + Eq + serde::Serialize> Search<'_, A> {
    fn solve(&mut self, state: State) -> Option<Cost<A>> {
        let (known, bits, rounds) = state;
        if let Some(cost) = self.memo.get(&state) {
            return Some(*cost);
        }
        let unknown = (self.answers.len() - 1) ^ known;
        let mut needed = 0;
        // A bit is necessary iff its two cofactors differ somewhere.
        for i in 0..self.answers.len().ilog2() {
            let bit = 1usize << i;
            if unknown & bit != 0
                && subsets(unknown ^ bit)
                    .any(|s| self.answers[s | bits] != self.answers[s | bits | bit])
            {
                needed |= bit;
            }
        }
        if needed == 0 {
            let leaf = Cost {
                answer: Some(self.answers[bits]),
                ..Cost::default()
            };
            self.memo.insert(state, leaf);
            return Some(leaf);
        }
        let mut best = None;
        for batch in subsets(needed).take_while(|&s| s != 0) {
            // With one round all essential bits must be read. With many,
            // one may always simulate a batch by asking one bit at a time.
            if (rounds == 1 && batch != needed)
                || (rounds >= needed.count_ones() as usize && batch.count_ones() > 1)
            {
                continue;
            }
            self.remaining = self.remaining.checked_sub(1)?;
            let n = batch.count_ones() as usize;
            let mut reads = n << unknown.count_ones();
            let mut worst = 0;
            for values in subsets(batch) {
                let c = self.solve((known | batch, bits | values, rounds - 1))?;
                reads += c.reads;
                worst = worst.max(c.worst);
            }
            let score = (reads, worst + n, batch);
            best = Some(best.map_or(score, |b| score.min(b)));
        }
        let (reads, worst, batch) = best?;
        let cost = Cost {
            reads,
            worst,
            batch,
            answer: None,
        };
        self.memo.insert(state, cost);
        Some(cost)
    }

    /// Replay the frozen choices, including every response a sender can
    /// supply. Unreachable candidates in the search cache stay private.
    fn replay(&self, rounds: usize, allowed: Mask) -> Result<(BTreeSet<State>, usize, usize)> {
        let mut nodes = BTreeSet::new();
        let mut total = 0;
        let mut worst = 0;
        for (world, &reference) in self.answers.iter().enumerate() {
            let mut state = (0, 0, rounds);
            let mut reads = 0;
            loop {
                let (known, bits, left) = state;
                let step = self.memo.get(&state).ok_or("incomplete decision policy")?;
                let batch = step.batch;
                nodes.insert(state);
                if let Some(result) = step.answer {
                    if reference != result {
                        return Err("policy differs from direct answer".into());
                    }
                    break;
                }
                if left == 0 || batch == 0 || batch & (!allowed | known) != 0 {
                    return Err("unrealizable read policy".into());
                }
                reads += batch.count_ones() as usize;
                state = (known | batch, bits | (world & batch), left - 1);
            }
            total += reads;
            worst = worst.max(reads);
        }
        Ok((nodes, total, worst))
    }
}

pub(super) fn batches(
    answers: &[bool],
    rounds: usize,
    allowed: usize,
    budget: usize,
) -> Result<Json> {
    compile(answers, rounds, allowed, budget).map(|(report, _)| report)
}

/// Only the verified reachable program escapes the optimizer.
pub(crate) struct Tree<A> {
    nodes: BTreeMap<State, Cost<A>>,
}

impl<A: Copy> Tree<A> {
    pub(crate) fn node(
        &self,
        known: usize,
        bits: usize,
        left: usize,
    ) -> Result<(usize, Option<A>)> {
        self.nodes
            .get(&(known, bits, left))
            .map(|c| (c.batch, c.answer))
            .ok_or_else(|| "invalid policy state".into())
    }
}

pub(crate) fn compile<A: Copy + Default + Eq + serde::Serialize>(
    answers: &[A],
    rounds: usize,
    allowed: usize,
    budget: usize,
) -> Result<(Json, Option<Tree<A>>)> {
    if !answers.len().is_power_of_two() || answers.len() > 256 {
        return Err("protocol table needs 1 to 256 power-of-two outcomes".into());
    }
    let all = answers.len() - 1;
    if allowed > all || !(1..=8).contains(&rounds) {
        return Err("invalid read mask or round bound (1..8)".into());
    }
    let mut seen = BTreeMap::new();
    for (mask, &answer) in answers.iter().enumerate() {
        if let Some((a, b)) = seen.insert(mask & allowed, (mask, answer))
            && b != answer
        {
            return Ok((
                json!({"status":"impossible","scope":"only reads in allowed mask","allowed":allowed,
                "indistinguishable":[a,mask],"answers":[b,answer],"rounds":rounds}),
                None,
            ));
        }
    }
    let mut search = Search {
        answers,
        memo: BTreeMap::new(),
        remaining: budget,
    };
    let Some(best) = search.solve((0, 0, rounds)) else {
        let mut r = residual("batch policy", budget, "candidate batches");
        r["allowed"] = json!(allowed);
        r["rounds"] = json!(rounds);
        return Ok((r, None));
    };
    let (nodes, reads, worst) = search.replay(rounds, allowed)?;
    if reads != best.reads || worst != best.worst {
        return Err("batch cost mismatch".into());
    }
    search.memo.retain(|k, _| nodes.contains(k));
    let nodes: Vec<_> = search.memo.iter().map(|(&(known,bits,left), step)| json!({"known":known,"bits":bits,"left":left,"batch":step.batch,"answer":step.answer})).collect();
    Ok((
        json!({"status":"verified","assumptions":"static independent fair bits, unit reads, arbitrary batches, exact answer",
        "worlds":answers.len(),"rounds":rounds,"allowed":allowed,"candidates":budget-search.remaining,
        "budget":budget,"expectedReads":(integer(reads)/integer(answers.len())).to_string(),"worst":worst,"nodes":nodes}),
        Some(Tree { nodes: search.memo }),
    ))
}

// A sender may erase its input in isolation if the other side can still
// distinguish every answer. Verify the *pair* of projections as well.
pub fn check_cut(rows: &[(usize, usize, bool)]) -> Result<Json> {
    if rows.is_empty() || rows.len() > 256 {
        return Err("expected 1..256 feasible triples".into());
    }
    let mut worlds = BTreeSet::new();
    if rows.iter().any(|&(x, y, _)| !worlds.insert((x, y))) {
        return Err("duplicate feasible input pair".into());
    }
    let mut left = true;
    let mut right = true;
    let mut conflict = None;
    for (i, &(x, y, z)) in rows.iter().enumerate() {
        for (j, &(a, b, c)) in rows.iter().enumerate().take(i) {
            if z != c {
                left &= y != b;
                right &= x != a;
                conflict.get_or_insert([j, i]);
            }
        }
    }
    let joint = conflict.is_none();
    Ok(
        json!({"domain":"cut","status":if joint {"verified"}else{"refuted"},"canDropLeft":left,"canDropRight":right,
        "canDropBoth":joint,"rows":rows,"distinguishingRows":conflict,"authority":"none","scope":"listed feasible pairs, no receiver side information",
        "fallback":if left {"retain right"} else if right {"retain left"}else{"retain both"}}),
    )
}

/// Model a lost acknowledgement separately from an undelivered request.
/// An increment is deliberately non-idempotent. No real write is issued.
pub fn retry(pending_possible: bool, deduplicate: bool) -> Json {
    let mut outcomes = vec![];
    let mut safe = true;
    for delayed in [false, true]
        .into_iter()
        .take(if pending_possible { 2 } else { 1 })
    {
        let mut committed = false;
        let mut value = 0;
        // The first delivery was dropped or is still in flight when
        // the status read returns empty. The retry reaches the store.
        for _ in 0..if delayed { 2 } else { 1 } {
            if !deduplicate || !committed {
                value += 1;
                committed = true;
            }
        }
        safe &= value == 1;
        outcomes.push(json!({"pending":delayed,"observed":"absent","afterRetryAndDrain":value}));
    }
    json!({"domain":"retry","status":if safe {"verified"}else{"refuted"},
        "scope":"one increment, one delivered retry, absent status before retry, optional delayed original",
        "authority":"none","atomicIntentReceipt":deduplicate,"histories":outcomes,"livenessClaim":false,
        "fallback":"wait for a definitive outcome or use a stable ID and atomic receipt"})
}

#[cfg(test)]
mod tests {
    use super::*;

    // An independent optimizer for three bits. Split the candidate rows on
    // every nonempty legal batch, including irrelevant and oversized batches.
    // No cofactor pruning, memoization, or singleton shortcut.
    fn brute(
        answers: &[bool],
        rows: &[usize],
        available: usize,
        rounds: usize,
    ) -> Option<(usize, usize)> {
        if rows.iter().all(|&m| answers[m] == answers[rows[0]]) {
            return Some((0, 0));
        }
        if rounds == 0 {
            return None;
        }
        (1usize..8)
            .filter(|&k| k & available == k)
            .filter_map(|k| {
                let mut groups = BTreeMap::<usize, Vec<usize>>::new();
                for &m in rows {
                    groups.entry(m & k).or_default().push(m);
                }
                let mut total = 0;
                let mut worst = 0;
                for group in groups.values() {
                    let (read, depth) = brute(answers, group, available ^ k, rounds - 1)?;
                    total += read;
                    worst = worst.max(depth);
                }
                let count = k.count_ones() as usize;
                Some((total + rows.len() * count, worst + count))
            })
            .min()
    }

    #[test]
    fn optimal_cost_or_separation_for_every_three_bit_truth_table_and_read_mask() {
        let rows: Vec<_> = (0..8).collect();
        for table in 0usize..256 {
            let answers: Vec<_> = rows.iter().map(|&m| table & (1 << m) != 0).collect();
            for legal in 0..8 {
                for rounds in 1..=3 {
                    let report = batches(&answers, rounds, legal, 1000).unwrap();
                    if let Some((cost, worst)) = brute(&answers, &rows, legal, rounds) {
                        assert_eq!(report["status"], "verified");
                        assert_eq!(
                            report["expectedReads"],
                            (integer(cost) / integer(8)).to_string()
                        );
                        assert_eq!(report["worst"], worst);
                    } else {
                        assert_eq!(report["status"], "impossible");
                        let [a, b] = [0, 1]
                            .map(|j| report["indistinguishable"][j].as_u64().unwrap() as usize);
                        assert_eq!(a & legal, b & legal);
                        assert_ne!(answers[a], answers[b]);
                    }
                }
            }
        }
    }
}
