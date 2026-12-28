//! Exact open retrieval over a single snapshot and its aligned graph embeddings.

use std::{cmp::Reverse, collections::BTreeMap};

#[derive(Clone, Debug, PartialEq)]
pub struct Candidate {
    pub target: u32,
    pub score: f64,
    pub cosine: Option<f64>,
    pub overlap: f64,
    pub common_neighbors: Vec<u32>,
}

fn cosine(a: &[f32], b: &[f32]) -> Option<f64> {
    let (mut dot, mut aa, mut bb) = (0., 0., 0.);
    for (&x, &y) in a.iter().zip(b) {
        let (x, y) = (f64::from(x), f64::from(y));
        dot += x * y;
        aa += x * x;
        bb += y * y;
    }
    (aa > 0. && bb > 0.).then(|| (dot / (aa * bb).sqrt()).clamp(-1., 1.))
}

/// Rank nonadjacent nodes by the mean of positive cosine and outgoing
/// overlap coefficient. Missing channels contribute zero. Require positive
/// evidence and exclude graph isolates, whose initial vectors may be random.
/// Equal scores prefer smaller IDs. No labels or pair lists enter retrieval.
///
/// Budget one unit per embedding coordinate and edge, plus one per node
/// and per possible tree level per node. Reject before scanning on overrun.
/// Scratch space is O(nodes + min(k, nodes)), plus returned witnesses.
pub fn retrieve(
    [graph_weight, semantic_weight]: [f64; 2],
    offsets: &[u64],
    targets: &[u32],
    embeddings: &[f32],
    width: usize,
    source: u32,
    k: usize,
    max_work: usize,
) -> Result<Vec<Candidate>, String> {
    let n = offsets.len().saturating_sub(1);
    if n > u32::MAX as usize
        || source as usize >= n
        || width == 0
        || k == 0
        || n.checked_mul(width) != Some(embeddings.len())
    {
        return Err("invalid retrieval dimensions, source or k".into());
    }
    let k = k.min(n);
    let levels = usize::BITS - k.leading_zeros();
    let work = n
        .checked_mul(1 + levels as usize)
        .and_then(|w| w.checked_add(targets.len()))
        .and_then(|w| w.checked_add(embeddings.len()))
        .ok_or("retrieval work overflow")?;
    if work > max_work {
        return Err("retrieval work limit exceeded".into());
    }
    if offsets[0] != 0
        || offsets[n] != targets.len() as u64
        || offsets.windows(2).any(|p| p[0] > p[1])
        || embeddings.iter().any(|x| !x.is_finite())
    {
        return Err("invalid CSR offsets or nonfinite embedding".into());
    }
    let row = |i: usize| &targets[offsets[i] as usize..offsets[i + 1] as usize];
    let mut active = vec![false; n];
    for i in 0..n {
        let mut previous = None;
        for &id in row(i) {
            if id as usize >= n || previous.is_some_and(|p| p >= id) {
                return Err("CSR requires sorted unique in-range targets".into());
            }
            previous = Some(id);
            if id as usize != i {
                active[i] = true;
                active[id as usize] = true;
            }
        }
    }
    let s = source as usize;
    if !active[s] {
        return Ok(Vec::new());
    }
    let mut adjacent = vec![false; n];
    for &id in row(s) {
        adjacent[id as usize] = true;
    }
    let vector = |i: usize| &embeddings[i * width..(i + 1) * width];
    let shared = |i: usize| {
        let mask = &adjacent;
        row(i).iter().copied().filter(move |&id| mask[id as usize])
    };
    if ![graph_weight, semantic_weight]
        .iter()
        .all(|v| v.is_finite() && *v >= 0.)
        || !(graph_weight + semantic_weight).is_finite()
    {
        return Err("invalid similarity weights".into());
    }
    let mut best = BTreeMap::new();
    for i in 0..n {
        if i == s || !active[i] || adjacent[i] || row(i).contains(&source) {
            continue;
        }
        let degree = row(s).len().min(row(i).len());
        let overlap = shared(i).count() as f64 / degree.max(1) as f64;
        let cosine = cosine(vector(s), vector(i));
        let score = graph_weight * overlap + semantic_weight * cosine.unwrap_or_default().max(0.);
        if score == 0. {
            continue;
        }
        // Positive finite IEEE values sort in the same order as their bits.
        let target = i as u32;
        best.insert(
            (score.to_bits(), Reverse(target)),
            Candidate {
                target,
                score,
                cosine,
                overlap,
                common_neighbors: Vec::new(),
            },
        );
        if best.len() > k {
            best.pop_first();
        }
    }
    Ok(best
        .into_values()
        .rev()
        .map(|mut hit| {
            hit.common_neighbors = shared(hit.target as usize).collect();
            hit
        })
        .collect())
}

use std::collections::{BTreeMap as Map, BTreeSet as Set, VecDeque};
pub type Links = Map<String, Set<String>>;
pub fn link(m: &mut Links, a: &str, b: &str) {
    m.entry(a.into()).or_default().insert(b.into());
    m.entry(b.into()).or_default().insert(a.into());
}
pub fn components<T: Ord + Clone>(nodes: &Set<T>, edges: &Map<T, Set<T>>) -> Vec<Set<T>> {
    let mut unseen = nodes.clone();
    let mut groups = Vec::new();
    while let Some(first) = unseen.pop_first() {
        let mut todo = vec![first];
        let mut group = Set::new();
        while let Some(n) = todo.pop() {
            for other in edges.get(&n).into_iter().flatten() {
                if let Some(v) = unseen.take(other) {
                    todo.push(v)
                }
            }
            group.insert(n);
        }
        groups.push(group);
    }
    groups
}

/// Greedy coloring in caller-supplied order. Missing neighbors do not constrain a vertex.
pub fn colors<'a>(
    nodes: impl IntoIterator<Item = &'a String>,
    conflicts: &Links,
) -> Map<String, usize> {
    let mut colors = Map::new();
    for n in nodes {
        let blocked: Set<usize> = conflicts
            .get(n)
            .into_iter()
            .flatten()
            .filter_map(|v| colors.get(v).copied())
            .collect();
        let c = (0..).find(|c| !blocked.contains(c)).unwrap();
        colors.insert(n.clone(), c);
    }
    colors
}
pub fn distances(
    neighbors: &[Vec<u32>],
    seeds: &[u32],
    radius: u8,
) -> Result<Vec<Option<u8>>, String> {
    let mut depth = vec![None; neighbors.len()];
    let mut queue = VecDeque::new();
    for &s in seeds {
        *depth.get_mut(s as usize).ok_or("invalid seed")? = Some(0);
        queue.push_back((s, 0u8));
    }
    while let Some((a, d)) = queue.pop_front() {
        if d == radius {
            continue;
        }
        for &b in &neighbors[a as usize] {
            let entry = depth.get_mut(b as usize).ok_or("invalid edge")?;
            if entry.is_none() {
                *entry = Some(d + 1);
                queue.push_back((b, d + 1));
            }
        }
    }
    Ok(depth)
}
