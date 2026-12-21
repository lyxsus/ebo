//! Infer exact input dependencies by varying one coordinate at a time on a
//! complete Cartesian domain. Search partitions of output fields by payload
//! bytes, then record accesses. Every winning decoder is independently checked.
use ebo_binary::Bytes;
use ebo_skill::{Block, CheckedLayout};
use serde_json::{Value as Json, json};
use std::collections::BTreeMap;

type Result<T> = std::result::Result<T, String>;

pub(super) fn width(cardinality: usize) -> usize {
    (usize::BITS - (cardinality - 1).leading_zeros()) as usize
}

#[derive(Default)]
pub(super) struct Writer {
    data: Vec<u8>,
    pending: u32,
    used: usize,
}
impl Writer {
    pub(super) fn push(&mut self, n: usize, width: usize) {
        debug_assert!(width <= 16 && n < (1 << width));
        self.pending |= (n as u32) << self.used;
        self.used += width;
        while self.used >= 8 {
            self.data.push(self.pending as u8);
            self.pending >>= 8;
            self.used -= 8;
        }
    }
    pub(super) fn finish(mut self) -> Bytes {
        if self.used > 0 {
            self.data.push(self.pending as u8)
        }
        self.data.into()
    }
}

pub struct Packing {
    pub blocks: Vec<Block>,
    pub summary: Json,
    pub checked: CheckedLayout,
}

fn product(dims: &[usize]) -> Result<usize> {
    if dims.is_empty() || dims.len() > 17 || dims.contains(&0) {
        return Err("expected 1 to 17 nonempty input axes".into());
    }
    dims.iter().try_fold(1usize, |acc, &n| {
        acc.checked_mul(n)
            .filter(|&v| v <= 65536)
            .ok_or_else(|| "finite table exceeds 65536 inputs".to_string())
    })
}
pub(crate) fn coordinates(mut row: usize, dims: &[usize]) -> Vec<usize> {
    let mut result = vec![0; dims.len()];
    for (v, &n) in result.iter_mut().zip(dims).rev() {
        *v = row % n;
        row /= n
    }
    result
}

struct Columns<'a> {
    dims: &'a [usize],
    rows: &'a [Vec<usize>],
    widths: Vec<usize>,
    needed: Vec<usize>,
}
impl Columns<'_> {
    fn analyze(&mut self) {
        let mut stride = 1;
        for (axis, &n) in self.dims.iter().enumerate().rev() {
            for i in 0..self.rows.len() {
                let delta = (i / stride % n) * stride;
                if delta == 0 {
                    continue;
                }
                for (k, (&x, &y)) in self.rows[i].iter().zip(&self.rows[i - delta]).enumerate() {
                    if x != y {
                        self.needed[k] |= 1 << axis
                    }
                }
            }
            stride *= n;
        }
    }
    fn axes(&self, fields: &[usize]) -> Vec<usize> {
        let mask = fields.iter().fold(0, |mask, &i| mask | self.needed[i]);
        (0..self.dims.len())
            .filter(|&i| mask & (1 << i) != 0)
            .collect()
    }
    fn cost(&self, fields: &[usize]) -> usize {
        let records: usize = self.axes(fields).iter().map(|&i| self.dims[i]).product();
        let stride: usize = fields.iter().map(|&i| self.widths[i]).sum();
        (records * stride).div_ceil(8)
    }
    fn block(&self, fields: Vec<usize>) -> Block {
        let axes = self.axes(&fields);
        let widths: Vec<_> = fields.iter().map(|&i| self.widths[i]).collect();
        let mut writer = Writer::default();
        // Emit one representative per projected key in row-major order.
        let mut strides = vec![1; self.dims.len()];
        for i in (1..self.dims.len()).rev() {
            strides[i - 1] = self.dims[i] * strides[i]
        }
        let records: usize = axes.iter().map(|&i| self.dims[i]).product();
        for mut row in 0..records {
            let mut id = 0;
            for &axis in axes.iter().rev() {
                id += (row % self.dims[axis]) * strides[axis];
                row /= self.dims[axis];
            }
            for (&field, &w) in fields.iter().zip(&widths) {
                writer.push(self.rows[id][field], w)
            }
        }
        Block {
            axes,
            fields,
            widths,
            hex: writer.finish().hex(),
        }
    }

    fn groups(&self) -> (Vec<Vec<usize>>, usize, bool) {
        let n = self.widths.len();
        if n > 10 {
            let mut buckets: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
            for (i, &mask) in self.needed.iter().enumerate() {
                buckets.entry(mask).or_default().push(i)
            }
            // Bounded search for larger output arities. Compare the single
            // joint record with grouping columns of identical support.
            let grouped = buckets.into_values().collect::<Vec<_>>();
            let full = (0..n).collect::<Vec<_>>();
            if self.cost(&full) <= grouped.iter().map(|g| self.cost(g)).sum() {
                return (vec![full], 2, false);
            }
            return (grouped, 2, false);
        }
        let fields = |mask: usize| (0..n).filter(|&i| mask & (1 << i) != 0).collect::<Vec<_>>();
        let bytes = (0..1 << n)
            .map(|m| self.cost(&fields(m)))
            .collect::<Vec<_>>();
        // Include the first remaining field to break partition symmetries.
        let mut dp = vec![(usize::MAX, usize::MAX, 0); 1 << n];
        let mut tried = 0;
        dp[0] = (0, 0, 0);
        for mask in 1usize..1 << n {
            let mut group = mask;
            while group != 0 {
                if group & (1 << mask.trailing_zeros()) != 0 {
                    let (b, k, _) = dp[mask ^ group];
                    let candidate = (bytes[group] + b, k + 1, group);
                    dp[mask] = dp[mask].min(candidate);
                    tried += 1;
                }
                group = (group - 1) & mask;
            }
        }
        let mut mask = (1 << n) - 1;
        let mut groups = Vec::new();
        while mask != 0 {
            let group = dp[mask].2;
            groups.push(fields(group));
            mask ^= group
        }
        (groups, tried, true)
    }
}

pub fn derive(shape: &[usize], ranges: &[usize], rows: &[Vec<usize>]) -> Result<Packing> {
    let cases = product(shape)?;
    if ranges.is_empty() || ranges.len() > 80 || ranges.iter().any(|&n| !(1..=65536).contains(&n)) {
        return Err("expected 1 to 80 outputs with 1 to 65536 values each".into());
    }
    if cases != rows.len() {
        return Err("incomplete input domain".into());
    }
    for (i, row) in rows.iter().enumerate() {
        if row.len() != ranges.len() || row.iter().zip(ranges).any(|(x, n)| x >= n) {
            return Err(format!("invalid output at {:?}", coordinates(i, shape)));
        }
    }
    let mut columns = Columns {
        dims: shape,
        rows,
        widths: ranges.iter().copied().map(width).collect(),
        needed: vec![0; ranges.len()],
    };
    columns.analyze();
    let (groups, tried, exhaustive) = columns.groups();
    let blocks = groups
        .into_iter()
        .map(|g| columns.block(g))
        .collect::<Vec<_>>();
    let checked = CheckedLayout::verify(shape, ranges, rows, &blocks)?;
    let dependencies: Vec<_> = (0..ranges.len()).map(|i| columns.axes(&[i])).collect();
    let aligned = cases * columns.widths.iter().map(|b| b.div_ceil(8)).sum::<usize>();
    let joint = (cases * columns.widths.iter().sum::<usize>()).div_ceil(8);
    let separate: usize = (0..ranges.len()).map(|i| columns.cost(&[i])).sum();
    let records: Vec<_> = blocks
        .iter()
        .map(|b| json!({"axes":b.axes,"fields":b.fields,"widths":b.widths,"bytes":b.hex.len()/2}))
        .collect();
    let summary = json!({"inputCardinalities":shape,"outputCardinalities":ranges,"widths":columns.widths,"dependsOn":dependencies,
        "cases":cases,"alignedJointBytes":aligned,"packedJointBytes":joint,"separateProjectedBytes":separate,
        "recordBytes":checked.byte_len(),"records":records,"partitionChoices":tried,"allPartitions":exhaustive});
    Ok(Packing {
        blocks,
        summary,
        checked,
    })
}
