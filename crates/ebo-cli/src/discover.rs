//! Exact uniform-cost observation planning over a finite Ebo Boolean relation.
use crate::app::{Result, call, link};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::BufRead,
};
#[derive(Clone, Copy)]
enum Choice {
    Answer(bool),
    Ask(usize),
}
struct Plan {
    keys: Vec<String>,
    truth: Vec<bool>,
    relevant: usize,
    memo: BTreeMap<(usize, usize), (usize, Choice)>,
}
impl Plan {
    fn solve(&mut self, known: usize, bits: usize) -> usize {
        if let Some(&(cost, _)) = self.memo.get(&(known, bits)) {
            return cost;
        }
        let rows = (0..self.truth.len()).filter(|&x| x & known == bits);
        let first = self.truth[bits];
        let answer = if rows.clone().all(|x| self.truth[x] == first) {
            (0, Choice::Answer(first))
        } else {
            let n = rows.count();
            (0..self.keys.len())
                .filter(|i| known & (1 << i) == 0)
                .map(|i| {
                    let bit = 1 << i;
                    let cost =
                        n + self.solve(known | bit, bits) + self.solve(known | bit, bits | bit);
                    (cost, Choice::Ask(i))
                })
                .min_by_key(|x| x.0)
                .unwrap()
        };
        self.memo.insert((known, bits), answer);
        answer.0
    }
    fn trace(&self, values: &[Option<bool>]) -> (Value, usize) {
        let (mut known, mut bits) = (self.truth.len() - 1 - self.relevant, 0);
        let mut used = 0;
        loop {
            match self.memo[&(known, bits)].1 {
                Choice::Answer(v) => return (json!({"answer":v}), used),
                Choice::Ask(i) => {
                    let Some(v) = values[i] else {
                        return (json!({"ask":self.keys[i]}), used);
                    };
                    known |= 1 << i;
                    used |= 1 << i;
                    if v {
                        bits |= 1 << i
                    }
                }
            }
        }
    }
    fn tree(&self, known: usize, bits: usize) -> Value {
        match self.memo[&(known, bits)].1 {
            Choice::Answer(v) => json!(v),
            Choice::Ask(i) => {
                json!({"ask":self.keys[i],"no":self.tree(known|(1<<i),bits),"yes":self.tree(known|(1<<i),bits|(1<<i))})
            }
        }
    }
}
pub fn run(args: Vec<String>) -> Result<bool> {
    let [file, target, rest @ ..] = args.as_slice() else {
        return Err("discover FILE DEVICE [--edits]".into());
    };

    let p = link(file)?;
    let keys: Vec<String> =
        serde_json::from_value(call(&p, "questions", vec![])?).map_err(|e| e.to_string())?;
    let n = keys.len();
    if !(1..=8).contains(&n)
        || keys.iter().collect::<BTreeSet<_>>().len() != n
        || keys
            .iter()
            .any(|k| oxrdf::NamedNode::new(k.as_str()).is_err())
    {
        return Err("expected one to eight distinct question IRIs".into());
    }
    if let [mode, rounds] = rest
        && matches!(mode.as_str(), "--rounds" | "--policy")
    {
        return crate::batches::run(&p, keys, target, rounds, mode == "--policy");
    }
    if !rest.is_empty() && rest != ["--edits"] {
        return Err("unknown discovery option".into());
    }
    let size = 1usize << n;
    let inputs = |mask: usize| (0..n).map(|i| mask & (1 << i) != 0).collect::<Vec<_>>();
    let mut truth = Vec::new();
    for x in 0..size {
        truth.push(
            call(&p, "goal", vec![json!(inputs(x))])?
                .as_bool()
                .ok_or("expected Boolean goal")?,
        )
    }
    let mut changes = vec![];
    for i in 0..n {
        for x in 0..size {
            changes.push(u32::from(truth[x] != truth[x ^ (1 << i)]))
        }
    }
    let classes = truth
        .iter()
        .flat_map(|&v| [u32::from(!v), u32::from(v)])
        .collect::<Vec<_>>();
    let counts = crate::accelerate::checked_counts(target, &changes, &classes, size)?;
    let relevant = counts
        .chunks(2)
        .enumerate()
        .fold(0, |m, (i, c)| m | ((c[0] > 0) as usize) << i);
    let mut plan = Plan {
        keys,
        truth,
        relevant,
        memo: BTreeMap::new(),
    };
    let skip = size - 1 - relevant;
    let cost = plan.solve(skip, 0) << skip.count_ones();
    let mut total = 0;
    for x in 0..size {
        let (answer, used) = plan.trace(&inputs(x).into_iter().map(Some).collect::<Vec<_>>());
        if answer["answer"] != plan.truth[x] {
            return Err(format!("counterexample {x}"));
        }
        total += used.count_ones() as usize;
    }
    if total != cost {
        return Err("cost check failed".into());
    }
    println!(
        "{}",
        json!({"device":target,"worlds":size,"positive":plan.truth.iter().filter(|&&b|b).count(),"oneRound":relevant.count_ones(),"totalReads":cost,"expectedReads":cost as f64/size as f64,"axes":plan.keys,"flipCounts":counts.chunks(2).collect::<Vec<_>>(),"plan":plan.tree(skip,0)})
    );
    if !rest.is_empty() {
        let mut values = vec![None; n];
        let mut cache: Option<(Value, usize)> = None;
        for line in std::io::stdin().lock().lines() {
            let edits: BTreeMap<String, Option<bool>> =
                serde_json::from_str(&line.map_err(|e| e.to_string())?)
                    .map_err(|e| e.to_string())?;
            let mut changed = 0;
            for (k, v) in edits {
                let i = plan
                    .keys
                    .iter()
                    .position(|key| *key == k)
                    .ok_or("unknown question")?;
                if values[i] != v {
                    changed |= 1 << i;
                    values[i] = v
                }
            }
            let reuse = cache.as_ref().is_some_and(|(_, used)| changed & used == 0);
            if !reuse {
                let mut known = skip;
                let mut bits = 0;
                for (i, v) in values.iter().enumerate() {
                    if let Some(v) = v
                        && relevant & (1 << i) != 0
                    {
                        known |= 1 << i;
                        if *v {
                            bits |= 1 << i
                        }
                    }
                }
                plan.solve(known, bits);
                cache = Some(match plan.memo[&(known, bits)].1 {
                    Choice::Ask(i) => (json!({"ask":plan.keys[i]}), relevant),
                    Choice::Answer(answer) => {
                        // Drop a dependency only when all remaining completions agree.
                        for i in 0..n {
                            let bit = 1 << i;
                            if known & relevant & bit != 0
                                && plan.solve(known ^ bit, bits & !bit) == 0
                            {
                                known ^= bit;
                                bits &= !bit
                            }
                        }
                        (json!({"answer":answer}), known & relevant)
                    }
                });
            }
            let (result, mask) = cache.as_ref().unwrap();
            println!(
                "{}",
                json!({"result":result,"dependencies":plan.keys.iter().enumerate().filter(|(i,_)|mask&(1<<i)!=0).map(|(_,k)|k).collect::<Vec<_>>(),"reused":reuse})
            );
        }
    }
    Ok(true)
}
