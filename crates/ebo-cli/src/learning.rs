use crate::app::{Result, call};
use serde_json::{Value, json};
use std::collections::BTreeMap;

type Word = Vec<usize>;
type Model = (Vec<String>, Vec<bool>, Vec<Word>, Value);
pub fn learn(p: &ebo_modules::Program, m: usize, bound: usize) -> Result<Model> {
    if !(1..=16).contains(&bound) {
        return Err("expected state bound 1..16".into());
    }
    let mut suffix = vec![Word::new()];
    let mut i = 0;
    while i < suffix.len() && suffix[i].len() + 1 < bound {
        for a in 0..m {
            if suffix.len() >= 65536 {
                return Err("suffix budget exhausted".into());
            }
            let mut w = suffix[i].clone();
            w.push(a);
            suffix.push(w);
        }
        i += 1;
    }
    let mut cache = BTreeMap::new();
    let mut signatures = Vec::<Vec<bool>>::new();
    let mut access = vec![];
    let mut rows = vec![vec![]; m];
    let mut pending = std::collections::VecDeque::from([vec![]]);
    while let Some(prefix) = pending.pop_front() {
        let mut sig = vec![];
        for tail in &suffix {
            let word = [prefix.as_slice(), tail].concat();
            let value = if let Some(&v) = cache.get(&word) {
                v
            } else {
                if cache.len() >= 65536 {
                    return Err("probe budget exhausted".into());
                }
                let v = call(p, "probe", vec![json!(word)])?
                    .as_bool()
                    .ok_or("probe must return Boolean")?;
                cache.insert(word, v);
                v
            };
            sig.push(value);
        }
        let id = signatures
            .iter()
            .position(|x| *x == sig)
            .unwrap_or(signatures.len());
        if id == signatures.len() {
            if id >= bound {
                return Err(format!("state bound contradicted at {prefix:?}"));
            }
            signatures.push(sig);
            access.push(prefix.clone());
            for a in 0..m {
                let mut next = prefix.clone();
                next.push(a);
                pending.push_back(next)
            }
        }
        if let Some(&a) = prefix.last() {
            rows[a].push(id)
        }
    }
    let y: Vec<_> = signatures.iter().map(|s| s[0]).collect();
    for (word, &expected) in &cache {
        if y[word.iter().fold(0, |s, &a| rows[a][s])] != expected {
            return Err(format!("probe replay failed at {word:?}"));
        }
    }
    let mut witnesses = vec![];
    for (i, x) in signatures.iter().enumerate() {
        for (j, z) in signatures[..i].iter().enumerate() {
            let k = x.iter().zip(z).position(|(a, b)| a != b).unwrap();
            witnesses.push(json!([j, i, suffix[k]]));
        }
    }
    Ok((
        (0..y.len())
            .map(|s| format!("urn:ebo:learned:{s}"))
            .collect(),
        y,
        rows,
        json!({"stateBound":bound,"probes":cache.len(),"access":access,"distinguish":witnesses}),
    ))
}
