//! Exact CPU kernels over a borrowed CSR projection. The projection owner defines
//! graph scope, orientation, and stable local IDs. Neighbor scores use outgoing
//! rows as sets; an undirected projection must supply symmetric rows.

use crate::tensor::sparse_graph::{Csr, Weights};

use std::cmp::{Ordering, Reverse};
use std::collections::BinaryHeap;
use std::mem::size_of;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KernelError {
    NonSquare,
    InvalidNode(u32),
    InvalidOptions,
    AllocationLimit,
    WorkLimit,
    NumericOverflow,
    NegativeCycle,
}

/// Square view of the shared, validated CSR. Self-loops count as neighbors.
#[derive(Debug, Clone, Copy)]
pub struct SquareGraph<'a>(Csr<'a>);

impl<'a> SquareGraph<'a> {
    pub fn new(csr: Csr<'a>) -> Result<Self, KernelError> {
        if csr.rows() != csr.columns() {
            return Err(KernelError::NonSquare);
        }
        Ok(Self(csr))
    }

    pub fn node_count(self) -> usize {
        self.0.rows()
    }

    pub fn neighbors(self, node: u32) -> Result<&'a [u32], KernelError> {
        Ok(self
            .0
            .row(node)
            .map_err(|_| KernelError::InvalidNode(node))?
            .destinations)
    }

    pub fn similarity(
        self,
        left: u32,
        right: u32,
        metric: NeighborMetric,
    ) -> Result<f64, KernelError> {
        let left = self.neighbors(left)?;
        let right = self.neighbors(right)?;
        Ok(metric.score(left.len(), right.len(), intersection(left, right)))
    }

    /// Exact scan using O(k) scratch, including for high-degree hubs. The
    /// source must meet the minimum degree and is excluded from results.
    /// Both degree bounds apply to candidates. Bounds and cutoff are inclusive. Eligible
    /// zero-score nodes participate when the cutoff is zero.
    ///
    /// Work charges one unit per visited node and one per merge comparison.
    /// If a bound is reached, returns an error without partial results.
    pub fn top_k(
        self,
        source: u32,
        options: TopKOptions,
        mut eligible: impl FnMut(u32) -> bool,
    ) -> Result<Vec<NeighborScore>, KernelError> {
        let source_row = self.neighbors(source)?;
        if !options.cutoff.is_finite()
            || !(0.0..=1.0).contains(&options.cutoff)
            || options.min_degree > options.max_degree
        {
            return Err(KernelError::InvalidOptions);
        }
        if source_row.len() < options.min_degree {
            return Ok(Vec::new());
        }
        let capacity = options.k.min(self.node_count() - 1);
        if capacity == 0 {
            return Ok(Vec::new());
        }
        check_allocation::<Ranked>(capacity, 1, options.limits.max_bytes)?;
        let mut best = BinaryHeap::new();
        best.try_reserve_exact(capacity)
            .map_err(|_| KernelError::AllocationLimit)?;
        let mut remaining = options.limits.max_work;
        for index in 0..self.node_count() {
            charge(&mut remaining)?;
            let node = index as u32;
            let row = self.neighbors(node)?;
            if node == source
                || row.len() < options.min_degree
                || row.len() > options.max_degree
                || !eligible(node)
            {
                continue;
            }
            let mut pair_remaining = options.max_pair_comparisons;
            let overlap = merge_intersection(source_row, row, || {
                charge(&mut pair_remaining)?;
                charge(&mut remaining)
            })?;
            let score = options.metric.score(source_row.len(), row.len(), overlap);
            if score < options.cutoff {
                continue;
            }
            let entry = Reverse(Ranked(NeighborScore { node, score }));
            if best.len() < capacity {
                best.push(entry);
            } else if let Some(mut worst) = best.peek_mut() {
                if entry < *worst {
                    *worst = entry;
                }
            }
        }
        let ranked = best.into_sorted_vec();
        let mut result = Vec::new();
        let rank_bytes = ranked
            .capacity()
            .checked_mul(size_of::<Ranked>())
            .ok_or(KernelError::AllocationLimit)?;
        check_allocation::<NeighborScore>(
            ranked.len(),
            1,
            options
                .limits
                .max_bytes
                .checked_sub(rank_bytes)
                .ok_or(KernelError::AllocationLimit)?,
        )?;
        result
            .try_reserve_exact(ranked.len())
            .map_err(|_| KernelError::AllocationLimit)?;
        result.extend(ranked.into_iter().map(|Reverse(Ranked(entry))| entry));
        Ok(result)
    }

    /// Multi-source Bellman–Ford over the shared CSR weights. Sources
    /// start at zero and may subsequently improve via another source.
    /// Unreachable nodes are None. Equal costs prefer fewer hops, then the
    /// smallest immediate predecessor ID. A reachable negative cycle fails
    /// the whole query with `NegativeCycle`. Affected descendants are
    /// unspecified because this interface returns no paths on that error.
    /// Work charges row visits, edge relaxations (including the cycle check),
    /// source entries, and copied path entries.
    pub fn bellman_ford(
        self,
        sources: &[u32],
        limits: KernelLimits,
    ) -> Result<Vec<Option<PathCost>>, KernelError> {
        let nodes = self.node_count();
        let mut remaining = limits.max_work;
        check_allocation::<Option<PathCost>>(nodes, 2, limits.max_bytes)?;
        let mut paths = path_buffer(nodes)?;
        let mut next = path_buffer(nodes)?;
        for &source in sources {
            charge(&mut remaining)?;
            self.neighbors(source)?;
            paths[source as usize] = Some(PathCost {
                cost: 0.0,
                hops: 0,
                predecessor: None,
            });
        }
        if sources.is_empty() {
            return Ok(paths);
        }

        // Synchronous passes make the hop bound independent of row ordering.
        for _ in 1..nodes {
            spend(&mut remaining, nodes as u64)?;
            next.copy_from_slice(&paths);
            let mut changed = false;
            self.visit_reachable(&paths, &mut remaining, |from, to, path, cost| {
                let candidate = PathCost {
                    cost,
                    hops: path
                        .hops
                        .checked_add(1)
                        .ok_or(KernelError::NumericOverflow)?,
                    predecessor: Some(from),
                };
                if next[to].is_none_or(|previous| candidate.precedes(previous)) {
                    next[to] = Some(candidate);
                    changed = true;
                }
                Ok(())
            })?;
            if !changed {
                return Ok(paths);
            }
            std::mem::swap(&mut paths, &mut next);
        }

        self.visit_reachable(&paths, &mut remaining, |_, to, _, cost| {
            if paths[to].is_some_and(|path| cost < path.cost) {
                return Err(KernelError::NegativeCycle);
            }
            Ok(())
        })?;
        Ok(paths)
    }

    fn visit_reachable(
        self,
        paths: &[Option<PathCost>],
        remaining: &mut u64,
        mut visit: impl FnMut(u32, usize, PathCost, f64) -> Result<(), KernelError>,
    ) -> Result<(), KernelError> {
        for (from, path) in paths.iter().enumerate() {
            charge(remaining)?;
            let Some(path) = *path else { continue };
            let row = self
                .0
                .row(from as u32)
                .map_err(|_| KernelError::InvalidNode(from as u32))?;
            for (edge, &destination) in row.destinations.iter().enumerate() {
                charge(remaining)?;
                let weight = match row.weights {
                    Weights::Unit => 1.0,
                    Weights::Dense(weights) => weights[edge],
                };
                let cost = path.cost + weight;
                if !cost.is_finite() {
                    return Err(KernelError::NumericOverflow);
                }
                visit(from as u32, destination as usize, path, cost)?;
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy)]
pub enum NeighborMetric {
    Overlap,
    Jaccard,
    Cosine,
}

impl NeighborMetric {
    fn score(self, left: usize, right: usize, common: usize) -> f64 {
        if common == 0 {
            return 0.0;
        }
        let left = left as f64;
        let right = right as f64;
        let common = common as f64;
        let denominator = match self {
            Self::Overlap => left.min(right),
            Self::Jaccard => left + right - common,
            Self::Cosine => (left * right).sqrt(),
        };
        common / denominator
    }
}

fn intersection(left: &[u32], right: &[u32]) -> usize {
    let count: Result<_, std::convert::Infallible> = merge_intersection(left, right, || Ok(()));
    match count {
        Ok(count) => count,
        Err(never) => match never {},
    }
}

fn merge_intersection<E>(
    mut left: &[u32],
    mut right: &[u32],
    mut comparison: impl FnMut() -> Result<(), E>,
) -> Result<usize, E> {
    let mut common = 0;
    while let (Some((&a, rest_left)), Some((&b, rest_right))) =
        (left.split_first(), right.split_first())
    {
        comparison()?;
        match a.cmp(&b) {
            Ordering::Less => left = rest_left,
            Ordering::Greater => right = rest_right,
            Ordering::Equal => {
                common += 1;
                left = rest_left;
                right = rest_right;
            }
        }
    }
    Ok(common)
}

#[derive(Debug, Clone, Copy)]
pub struct KernelLimits {
    /// Maximum requested bytes for kernel-owned buffers, including results.
    pub max_bytes: usize,
    pub max_work: u64,
}

#[derive(Debug, Clone, Copy)]
pub struct TopKOptions {
    pub metric: NeighborMetric,
    pub k: usize,
    pub min_degree: usize,
    pub max_degree: usize,
    pub cutoff: f64,
    /// Per-pair work ceiling, including pairs with high-degree hubs.
    pub max_pair_comparisons: u64,
    pub limits: KernelLimits,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NeighborScore {
    pub node: u32,
    pub score: f64,
}

#[derive(PartialEq)]
struct Ranked(NeighborScore);

impl Eq for Ranked {}

impl Ord for Ranked {
    fn cmp(&self, other: &Self) -> Ordering {
        self.0
            .score
            .total_cmp(&other.0.score)
            .then_with(|| other.0.node.cmp(&self.0.node))
    }
}

impl PartialOrd for Ranked {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PathCost {
    pub cost: f64,
    pub hops: u32,
    pub predecessor: Option<u32>,
}

impl PathCost {
    fn precedes(self, other: Self) -> bool {
        self.cost < other.cost
            || (self.cost == other.cost
                && (self.hops, self.predecessor) < (other.hops, other.predecessor))
    }
}

fn check_allocation<T>(count: usize, buffers: usize, max_bytes: usize) -> Result<(), KernelError> {
    let bytes = count
        .checked_mul(size_of::<T>())
        .and_then(|bytes| bytes.checked_mul(buffers));
    if bytes.is_none_or(|bytes| bytes > max_bytes) {
        return Err(KernelError::AllocationLimit);
    }
    Ok(())
}

fn path_buffer(nodes: usize) -> Result<Vec<Option<PathCost>>, KernelError> {
    let mut paths = Vec::new();
    paths
        .try_reserve_exact(nodes)
        .map_err(|_| KernelError::AllocationLimit)?;
    paths.resize(nodes, None);
    Ok(paths)
}

fn charge(remaining: &mut u64) -> Result<(), KernelError> {
    spend(remaining, 1)
}

fn spend(remaining: &mut u64, units: u64) -> Result<(), KernelError> {
    *remaining = remaining.checked_sub(units).ok_or(KernelError::WorkLimit)?;
    Ok(())
}
