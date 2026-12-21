//! Search layouts for two winners under an exact, stable total order.
//! Equal scores retain the original global input ordinal, independent of
//! partitioning and merge order. Entries of the same score are not a set.
use super::{Result, residual};
use crate::exact::{Number, integer};
use serde_json::{Value as Json, json};
use std::collections::BTreeMap;

const ID: u8 = 1;
const SCORE: u8 = 2;
const VALUE: u8 = 4;
const ALL: u8 = ID | SCORE | VALUE;
type Item = [i64; 3]; // original ordinal, score, value
type Packet = Vec<Item>;

fn best(mut items: Packet, k: usize) -> Packet {
    items.sort_unstable_by(|a, b| b[1].cmp(&a[1]).then(a[0].cmp(&b[0])));
    items.truncate(k);
    items
}
fn project(entries: &[Item], k: usize, fields: u8) -> Packet {
    let mut rows = best(entries.to_vec(), k);
    for item in &mut rows {
        for (j, x) in item.iter_mut().enumerate() {
            if fields & (1 << j) == 0 {
                *x = 0;
            }
        }
    }
    rows
}
fn merge(a: &[Item], b: &[Item]) -> Packet {
    best(a.iter().chain(b).copied().collect(), 2)
}

fn fixtures(parity: i64) -> Vec<Packet> {
    let mut result = vec![vec![]];
    for i in 0..3 {
        let mut next = result.clone();
        for p in result {
            for score in [1, 3] {
                for value in [0, 1] {
                    let mut copy = p.clone();
                    copy.push([i * 2 + parity, score, value]);
                    next.push(copy);
                }
            }
        }
        result = next;
    }
    result
}

#[derive(Clone, Copy)]
struct Layout {
    k: usize,
    fields: u8,
    fetch: bool,
}
impl Layout {
    fn description(self) -> Json {
        let names: Vec<_> = ["ordinal", "score", "value"]
            .iter()
            .enumerate()
            .filter_map(|(i, name)| (self.fields & (1 << i) != 0).then_some(*name))
            .collect();
        json!({"capacity":self.k,"fields":names,"fetchValues":self.fetch})
    }
}

// Ask whether identical messages ever require different output values
// (or different requests in the second-round grammar).
fn collision(layout: Layout, left: &[Packet], right: &[Packet]) -> Option<Json> {
    let mut seen = BTreeMap::new();
    for a in left {
        let wire = project(a, layout.k, layout.fields);
        if let Some(b) = seen.insert(wire.clone(), a) {
            for other in right {
                let observe = |items: &[Item]| {
                    let pair = merge(items, other);
                    if layout.fetch {
                        vec![pair[0][0], pair[1][0]]
                    } else {
                        vec![pair[0][2] + pair[1][2]]
                    }
                };
                if observe(a) != observe(b) {
                    return Some(json!({"left":a,"alternative":b,"right":other,"wire":wire,
                        "observations":[observe(a),observe(b)]}));
                }
            }
        }
    }
    None
}

fn search(
    fetch: bool,
    left: &[Packet],
    right: &[Packet],
    remaining: &mut usize,
) -> Result<Option<(Layout, Vec<Json>)>> {
    let mut layouts: Vec<_> = (0..=2)
        .flat_map(|k| {
            (0..=ALL)
                .filter(move |f| !fetch || f & VALUE == 0)
                .map(move |fields| Layout { k, fields, fetch })
        })
        .collect();
    layouts.sort_by_key(|l| l.k * l.fields.count_ones() as usize);
    let mut failures = vec![];
    for layout in layouts {
        if *remaining == 0 {
            return Ok(None);
        }
        *remaining -= 1;
        if let Some(pair) = collision(layout, left, right) {
            failures.push(json!({"layout":layout.description(),"counterexample":pair}));
            continue;
        }
        // Independent structural obligation. Every locally discarded item
        // must have two better local items under the same total order.
        if layout.k != 2 || layout.fields != if fetch { ID | SCORE } else { ALL } {
            return Err("training alphabet did not separate uncertified top-two layouts".into());
        }
        return Ok(Some((layout, failures)));
    }
    Err("no top-two layout in grammar".into())
}

// Fresh held inputs, all assignments to three shards. Compare with one
// flat stable sort, including cases where fewer than two winners exist.
fn audit(direct: Layout, request: Layout) -> Result<Json> {
    let mut cases = 0;
    let mut underfilled = 0;
    let mut bytes = [0usize; 3];
    let mut ties = 0;
    for n in 0..=6 {
        let mut flat: Packet = (0..n).map(|i| [i, (i * 7 + 3) % 3, 4 - i * 3]).collect();
        let original = flat.clone();
        flat.sort_by(|a, b| b[1].cmp(&a[1]));
        flat.truncate(2);
        for mut assignment in 0..3usize.pow(n as u32) {
            let mut parts: [Packet; 3] = Default::default();
            for item in &original {
                parts[assignment % 3].push(*item);
                assignment /= 3;
            }
            let packets = parts
                .each_ref()
                .map(|s| project(s, direct.k, direct.fields));
            let keys = parts
                .each_ref()
                .map(|s| project(s, request.k, request.fields));
            let sent: usize = packets.iter().map(Vec::len).sum();
            let one = merge(&merge(&packets[0], &packets[1]), &packets[2]);
            let other = merge(&packets[1], &merge(&packets[2], &packets[0]));
            let mut two = merge(&keys[2], &merge(&keys[0], &keys[1]));
            for item in &mut two {
                item[2] = original[item[0] as usize][2];
            }
            if one != flat || two != flat || other != flat {
                return Err("frozen layout failed held partition".into());
            }
            if n < 2 {
                underfilled += 1;
            }
            if n >= 2 && flat[0][1] == flat[1][1] {
                ties += 1;
            }
            bytes[0] += original.len() * 24;
            bytes[1] += sent * 24;
            // One ordinal per requested winner and one value per response.
            bytes[2] += sent * 16 + two.len() * 16;
            cases += 1;
        }
    }
    Ok(
        json!({"partitions":cases,"underfilled":underfilled,"ties":ties,"orderings":2,
        "payloadBytes":{"all":bytes[0],"oneRound":bytes[1],"twoRounds":bytes[2]},
        "model":"8 bytes each for ordinal, integral score and value. Fetch sends winner ordinals and receives values in request order. Routing and framing excluded."}),
    )
}

type Shard = [(Number, Number)];
fn mean(a: &Shard, b: &Shard) -> Number {
    let mut s: Vec<_> = a.iter().chain(b).collect();
    s.sort_by(|a, b| b.0.cmp(&a.0));
    (&s[0].1 + &s[1].1) / integer(2)
}

pub fn top(a: &Shard, b: &Shard, partner: &Shard, budget: usize) -> Result<Json> {
    if a.len() < 2 || b.len() < 2 || a.len() + b.len() + partner.len() > 4096 {
        return Err(
            "expected two local winners per alternative and at most 4096 input items".into(),
        );
    }
    let scores_equal = a.iter().map(|t| &t.0).eq(b.iter().map(|t| &t.0));
    let local = [mean(a, &[]), mean(b, &[])];
    let global = [mean(a, partner), mean(b, partner)];
    let shortcut = json!({"status":if scores_equal&&local[0]==local[1]&&global[0]!=global[1] {"refuted"}else{"inconclusive"},
        "sameScores":scores_equal,"local":local.map(|x|x.to_string()),"merged":global.map(|x|x.to_string())});
    let left = fixtures(0);
    let right: Vec<_> = fixtures(1).into_iter().filter(|p| p.len() >= 2).collect();
    let mut remaining = budget;
    let mut out = if let (Some((direct, a)), Some((request, b))) = (
        search(false, &left, &right, &mut remaining)?,
        search(true, &left, &right, &mut remaining)?,
    ) {
        // Both layouts are fixed before the held audit starts.
        json!({"domain":"top two","status":"verified","realization":"local layout replay, no transport","oneRound":direct.description(),"twoRounds":request.description(),
            "rejections":[a,b],"audit":audit(direct,request)?,
            "check":"a locally discarded item has two strictly earlier local items under (-score, ordinal), so it cannot enter the global top two"})
    } else {
        residual("top two", budget, "layouts")
    };
    out["shortcut"] = shortcut;
    out["scope"] = json!(
        "disjoint shards, global ordinals, at least two total items, exact scores, stable value source for round two"
    );
    out["authority"] = json!("none");
    out["fallback"] = json!("flat stable topByScore, error if underfilled");
    out["search"] = json!({"budget":budget,"layouts":budget-remaining,"grammar":"retain 0..2 leading items, subsets of ordinal/score/value, optional second request by winner ordinal",
        "objective":"minimize worst-case retained fields in each grammar","left":left.len(),"right":right.len()});
    Ok(out)
}
