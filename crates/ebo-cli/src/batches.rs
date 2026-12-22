//! Exact minimum expected cost for a supplied finite observation family.
//! Memo keys are sets of surviving cases. Constant questions never help.
use crate::app::{Result, call};
use ebo_modules::Program;
use serde_json::{Value, json};
use std::collections::BTreeMap;
#[derive(serde::Deserialize)]
struct Case {
    answers: Vec<bool>,
    value: Value,
    weight: u64,
}
struct Search {
    keys: Vec<String>,
    prices: Vec<u64>,
    cases: Vec<Case>,
    masks: Vec<usize>,
    memo: BTreeMap<(usize, Vec<usize>), (u64, usize)>,
}
impl Search {
    fn price(&self, mask: usize) -> u64 {
        self.prices
            .iter()
            .enumerate()
            .filter(|(i, _)| mask & (1 << i) != 0)
            .map(|(_, v)| v)
            .sum()
    }
    fn partition(&self, rows: &[usize], mask: usize) -> BTreeMap<usize, Vec<usize>> {
        let mut groups = BTreeMap::<usize, Vec<usize>>::new();
        for &i in rows {
            groups.entry(self.masks[i] & mask).or_default().push(i)
        }
        groups
    }
    fn solve(&mut self, rows: &[usize], depth: usize) -> u64 {
        let key = (depth, rows.to_vec());
        if let Some(&(cost, _)) = self.memo.get(&key) {
            return cost;
        }
        let first = &self.cases[rows[0]].value;
        if rows.iter().all(|&i| &self.cases[i].value == first) {
            self.memo.insert(key, (0, 0));
            return 0;
        }
        if depth == 0 {
            return u64::MAX;
        }
        let total = rows.iter().map(|&i| self.cases[i].weight).sum::<u64>();
        let varying = rows
            .iter()
            .fold(0, |m, &i| m | (self.masks[i] ^ self.masks[rows[0]]));
        let mut best = (u64::MAX, 0);
        let mut mask = varying;
        while mask != 0 {
            let mut cost = self.price(mask) * total;
            if cost < best.0 {
                for child in self.partition(rows, mask).into_values() {
                    cost = cost.saturating_add(self.solve(&child, depth - 1));
                    if cost >= best.0 {
                        break;
                    }
                }
                if cost < best.0 {
                    best = (cost, mask)
                }
            }
            mask = (mask - 1) & varying;
        }
        self.memo.insert(key, best);
        best.0
    }
    fn tree(&self, rows: &[usize], depth: usize) -> Value {
        let mask = self.memo[&(depth, rows.to_vec())].1;
        if mask == 0 {
            return json!({"answer":self.cases[rows[0]].value});
        }
        let questions = self
            .keys
            .iter()
            .enumerate()
            .filter_map(|(i, k)| (mask & (1 << i) != 0).then_some(k))
            .collect::<Vec<_>>();
        let children = self
            .partition(rows, mask)
            .iter()
            .map(|(value, child)| (value.to_string(), self.tree(child, depth - 1)))
            .collect::<BTreeMap<_, _>>();
        json!({"mask":mask,"questions":questions,"branches":children})
    }
    fn verify(&self, tree: &Value, depth: usize) -> Result<u64> {
        let mut cost = 0;
        for (i, case) in self.cases.iter().enumerate() {
            let mut node = tree;
            for _ in 0..depth {
                let Some(q) = node["questions"].as_array() else {
                    break;
                };
                let mut reply = 0usize;
                for name in q {
                    let j = self
                        .keys
                        .iter()
                        .position(|k| name == k)
                        .ok_or("unbound question")?;
                    if case.answers[j] {
                        reply |= 1 << j
                    }
                    cost += case.weight * self.prices[j];
                }
                node = &node["branches"][reply.to_string()];
            }
            if node.get("answer") != Some(&case.value) {
                return Err(format!("plan counterexample at case {i}"));
            }
        }
        Ok(cost)
    }
}
pub fn run(
    p: &Program,
    keys: Vec<String>,
    target: &str,
    depth: &str,
    custom: bool,
) -> Result<bool> {
    let n = keys.len();
    let depth = depth
        .parse::<usize>()
        .map_err(|_| "expected positive rounds")?;
    if !(1..=n).contains(&depth) {
        return Err("round limit must be between one and question count".into());
    }
    let mut cases: Vec<Case> = vec![];
    let mut prices = vec![1; n];
    if custom {
        prices = serde_json::from_value(call(p, "costs", vec![])?).map_err(|e| e.to_string())?;
        cases = serde_json::from_value(call(p, "cases", vec![])?).map_err(|e| e.to_string())?;
    } else {
        for x in 0..1usize << n {
            let answers = (0..n).map(|i| x & (1 << i) != 0).collect::<Vec<_>>();
            let value = call(p, "goal", vec![json!(answers)])?;
            cases.push(Case {
                answers,
                value,
                weight: 1,
            })
        }
    }
    let size = cases.len();
    if prices.len() != n
        || prices.iter().any(|&v| !(1..=1000000).contains(&v))
        || !(1..=256).contains(&size)
        || cases
            .iter()
            .any(|c| c.answers.len() != n || !(1..=1000000).contains(&c.weight))
    {
        return Err("invalid costs, cases or axes".into());
    }
    let masks = cases
        .iter()
        .map(|c| {
            c.answers
                .iter()
                .enumerate()
                .fold(0usize, |x, (i, &b)| x | ((b as usize) << i))
        })
        .collect::<Vec<_>>();
    let left = cases
        .iter()
        .flat_map(|c| c.answers.iter().copied().map(u32::from))
        .collect::<Vec<_>>();
    let right = (0..n)
        .flat_map(|i| cases.iter().map(move |c| u32::from(c.answers[i])))
        .collect::<Vec<_>>();
    let gram = crate::accelerate::checked_counts(target, &left, &right, n)?;
    for i in 0..size {
        for j in 0..i {
            if gram[i * size + i] + gram[j * size + j] == 2 * gram[i * size + j]
                && cases[i].value != cases[j].value
            {
                println!(
                    "{}",
                    json!({"status":"indistinguishable","cases":[j,i],"answers":cases[i].answers,"outputs":[cases[j].value,cases[i].value]})
                );
                return Ok(true);
            }
        }
    }
    let mass = cases.iter().map(|c| c.weight).sum::<u64>();
    let mut s = Search {
        keys,
        prices,
        cases,
        masks,
        memo: BTreeMap::new(),
    };
    let rows = (0..size).collect::<Vec<_>>();
    let cost = s.solve(&rows, depth);
    let tree = s.tree(&rows, depth);
    if s.verify(&tree, depth)? != cost {
        return Err("replay cost mismatch".into());
    }
    println!(
        "{}",
        json!({"status":"verified","rounds":depth,"cases":size,"device":target,"questions":s.keys,"costs":s.prices,"weightedCost":cost,"mass":mass,"expectedCost":cost as f64/mass as f64,"tree":tree})
    );
    Ok(true)
}
