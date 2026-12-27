//! Whole-column operations on Int64 and Float64 vectors. A program that keeps
//! a table as columns pays for one evaluation step per operation, not per row.
//! A Float64 column may hold NaN for a missing number, which no test accepts.
use super::packed::{self, Packed};
use super::texts::{Stores, Test, pack_texts, value_texts};
use super::{Value, binary::integer, binary::scalar};
use crate::memory;
use ebo_binary::{Bytes, DType, Scalar, Tensor};
use rayon::prelude::*;
use std::{cmp::Ordering, mem::size_of};

mod join;

type Checked<T> = std::result::Result<T, String>;
/// Below this many rows a second thread costs more than it saves.
const PARALLEL: usize = 1 << 15;
/// Limit how much work runs before returning to the evaluator's allowance.
const BLOCKS: usize = 16;

pub(super) fn signature(name: &str) -> Option<(usize, &'static [&'static str])> {
    Some(match name {
        "series" | "whereTrue" | "sortIndex" | "runningSum" | "columnSum" => (1, &[]),
        "repeated" | "expandRanges" | "rangeSums" | "joinPairs" => (2, &[]),
        "packColumn" | "columnValues" => (1, &[]),
        "readColumn" | "columnAt" => (3, &[]),
        "packTexts" | "textIndex" => (1, &[]),
        "combine" | "choose" => (3, &[]),
        "findText" | "textsAt" | "rankTexts" | "valueTexts" => (2, &[]),
        "equalRange" => (4, &[]),
        "matchTexts" => (4, &[]),
        "searchTexts" => (3, &[]),
        _ => return None,
    })
}

/// An unaligned view of eight-byte cells, so mapped files need no copy.
struct Cells(Bytes);
impl Cells {
    fn raw(&self) -> &[[u8; 8]] {
        self.0.as_slice().as_chunks().0
    }
}
enum Column {
    Ints(Cells),
    Floats(Cells),
}

fn int(cell: &[u8; 8]) -> i64 {
    i64::from_le_bytes(*cell)
}
fn float(cell: &[u8; 8]) -> f64 {
    f64::from_le_bytes(*cell)
}
fn is(dtype: DType, name: &str) -> bool {
    name.parse() == Ok(dtype)
}

fn column(v: &Value) -> Checked<Column> {
    match v {
        Value::Dense(t) if t.shape().len() == 1 && is(t.dtype(), "Int64") => {
            Ok(Column::Ints(Cells(t.bytes())))
        }
        Value::Dense(t) if t.shape().len() == 1 && is(t.dtype(), "Float64") => {
            Ok(Column::Floats(Cells(t.bytes())))
        }
        _ => Err("expected an Int64 or Float64 vector".into()),
    }
}
fn ints(v: &Value) -> Checked<Cells> {
    match column(v)? {
        Column::Ints(c) => Ok(c),
        Column::Floats(_) => Err("expected an Int64 vector".into()),
    }
}
fn room(rows: usize) -> Checked<()> {
    memory::lacks(rows.saturating_mul(8)).map_or(Ok(()), Err)
}
fn pack(dtype: &str, cells: Vec<[u8; 8]>) -> Checked<Value> {
    let n = cells.len();
    Tensor::new(dtype.parse()?, vec![n], cells.into_flattened().into())
        .map(|v| Value::Dense(Box::new(v)))
}

/// Compute one cell per row, on several cores when there are many.
fn fill(n: usize, f: impl Fn(usize) -> [u8; 8] + Sync + Send) -> Checked<Vec<[u8; 8]>> {
    room(n)?;
    Ok(if n < PARALLEL {
        (0..n).map(f).collect()
    } else {
        (0..n).into_par_iter().map(f).collect()
    })
}

/// Rows of a vector with eight-byte cells, or None for any other gather.
pub(super) fn gather(value: &Value, route: &Value) -> Option<Checked<Value>> {
    let (Value::Dense(t), Ok(at)) = (value, ints(route)) else {
        return None;
    };
    let cells = match column(value).ok()? {
        Column::Ints(c) | Column::Floats(c) => c,
    };
    let (cells, at) = (cells.raw(), at.raw());
    let bad = |c: &[u8; 8]| usize::try_from(int(c)).map_or(true, |i| i >= cells.len());
    let failed = if at.len() < PARALLEL {
        at.iter().find(|c| bad(c))
    } else {
        at.par_iter().find_any(|c| bad(c))
    };
    if let Some(c) = failed {
        return Some(Err(format!(
            "gather index {} out of bounds for axis 0 of size {}",
            int(c),
            cells.len()
        )));
    }
    let out = fill(at.len(), |i| cells[int(&at[i]) as usize]);
    Some(out.and_then(|out| pack(&t.dtype().to_string(), out)))
}

/// One side of an elementwise operation. A number stands for every row.
enum Side {
    Int(i64),
    Float(f64),
    Ints(Cells),
    Floats(Cells),
}
impl Side {
    fn new(v: &Value) -> Checked<Self> {
        if let Value::Dense(_) = v {
            return Ok(match column(v)? {
                Column::Ints(c) => Self::Ints(c),
                Column::Floats(c) => Self::Floats(c),
            });
        }
        match scalar(v)? {
            Scalar::Bool(b) => Ok(Self::Int(b.into())),
            Scalar::Int(n) => i64::try_from(n)
                .map(Self::Int)
                .map_err(|_| "number outside Int64".into()),
            Scalar::Float(x) => Ok(Self::Float(x)),
        }
    }
    fn len(&self) -> Option<usize> {
        match self {
            Self::Ints(c) | Self::Floats(c) => Some(c.raw().len()),
            _ => None,
        }
    }
    fn integral(&self) -> bool {
        matches!(self, Self::Int(_) | Self::Ints(_))
    }
    fn int(&self, i: usize) -> i64 {
        match self {
            Self::Int(n) => *n,
            Self::Ints(c) => int(&c.raw()[i]),
            _ => unreachable!("checked integral"),
        }
    }
    fn float(&self, i: usize) -> f64 {
        match self {
            Self::Int(n) => *n as f64,
            Self::Float(x) => *x,
            Self::Ints(c) => int(&c.raw()[i]) as f64,
            Self::Floats(c) => float(&c.raw()[i]),
        }
    }
}
/// The shared length, or one row for two numbers.
fn length(sides: &[&Side]) -> Checked<usize> {
    let mut known = sides.iter().filter_map(|s| s.len());
    let n = known.next().ok_or("expected at least one column")?;
    if known.any(|m| m != n) {
        return Err("columns differ in length".into());
    }
    Ok(n)
}

fn combine(op: &str, a: &Side, b: &Side) -> Checked<Value> {
    let n = length(&[a, b])?;
    let whole = a.integral() && b.integral();
    let test = |f: fn(Ordering) -> bool| {
        let bit = |yes: bool| i64::from(yes).to_le_bytes();
        let out = if whole {
            fill(n, |i| bit(f(a.int(i).cmp(&b.int(i)))))
        } else {
            fill(n, |i| {
                bit(a.float(i).partial_cmp(&b.float(i)).is_some_and(f))
            })
        };
        pack("Int64", out?)
    };
    let arithmetic = |exact: fn(i64, i64) -> Option<i64>, real: fn(f64, f64) -> f64| {
        if !whole {
            return pack(
                "Float64",
                fill(n, |i| real(a.float(i), b.float(i)).to_le_bytes())?,
            );
        }
        room(n)?;
        let cell = |i| exact(a.int(i), b.int(i)).map(i64::to_le_bytes);
        let out: Option<Vec<_>> = if n < PARALLEL {
            (0..n).map(cell).collect()
        } else {
            (0..n).into_par_iter().map(cell).collect()
        };
        pack("Int64", out.ok_or("integer column overflow")?)
    };
    match op {
        "==" => test(Ordering::is_eq),
        "!=" => test(Ordering::is_ne),
        "<" => test(Ordering::is_lt),
        "<=" => test(Ordering::is_le),
        ">" => test(Ordering::is_gt),
        ">=" => test(Ordering::is_ge),
        "+" => arithmetic(i64::checked_add, |x, y| x + y),
        "-" => arithmetic(i64::checked_sub, |x, y| x - y),
        "*" => arithmetic(i64::checked_mul, |x, y| x * y),
        "min" => arithmetic(|x, y| Some(x.min(y)), f64::min),
        "max" => arithmetic(|x, y| Some(x.max(y)), f64::max),
        "/" => pack(
            "Float64",
            fill(n, |i| (a.float(i) / b.float(i)).to_le_bytes())?,
        ),
        _ => Err("expected one of + - * / min max == != < <= > >=".into()),
    }
}

fn choose(mask: &Value, a: &Side, b: &Side) -> Checked<Value> {
    let mask = ints(mask)?;
    let mask = mask.raw();
    if [a, b]
        .iter()
        .any(|s| s.len().is_some_and(|n| n != mask.len()))
    {
        return Err("columns differ in length".into());
    }
    let first = |i: usize| int(&mask[i]) != 0;
    if a.integral() && b.integral() {
        let cell = |i| if first(i) { a.int(i) } else { b.int(i) }.to_le_bytes();
        return pack("Int64", fill(mask.len(), cell)?);
    }
    let cell = |i| if first(i) { a.float(i) } else { b.float(i) }.to_le_bytes();
    pack("Float64", fill(mask.len(), cell)?)
}

fn positions<K: Ord + Copy + Send + Sync>(
    n: usize,
    key: impl Fn(usize) -> K + Sync + Send,
) -> Vec<[u8; 8]> {
    let mut rows: Vec<(K, u32)> = (0..n).into_par_iter().map(|i| (key(i), i as u32)).collect();
    // The position breaks ties, which makes the order stable.
    if n < PARALLEL {
        rows.sort_unstable();
    } else {
        rows.par_sort_unstable();
    }
    rows.into_iter()
        .map(|(_, i)| i64::from(i).to_le_bytes())
        .collect()
}

/// Sort rows by the first column, then the second and so on. Each column is
/// reduced to the bits its range needs, so several usually fit in one word.
fn sort_index(columns: &[Value]) -> Checked<Value> {
    let columns = columns.iter().map(column).collect::<Checked<Vec<_>>>()?;
    let mut lengths = columns.iter().map(|c| match c {
        Column::Ints(c) | Column::Floats(c) => c.raw().len(),
    });
    let n = lengths.next().ok_or("expected at least one column")?;
    if lengths.any(|m| m != n) {
        return Err("columns differ in length".into());
    }
    if u32::try_from(n).is_err() {
        return Err("too many rows to sort".into());
    }
    memory::lacks(n.saturating_mul(32)).map_or(Ok(()), Err)?;
    if n == 0 {
        return pack("Int64", vec![]);
    }
    // An unsigned number that sorts like the cell. NaN comes last.
    let bits = |c: &Column, i: usize| match c {
        Column::Ints(c) => int(&c.raw()[i]) as u64 ^ (1 << 63),
        Column::Floats(c) => {
            let x = float(&c.raw()[i]);
            if x.is_nan() {
                return u64::MAX;
            }
            let raw = (x + 0.0).to_bits();
            if raw >> 63 == 0 { raw | 1 << 63 } else { !raw }
        }
    };
    let plan: Vec<(&Column, u64, u32)> = columns
        .iter()
        .map(|c| {
            let (low, high) = (0..n)
                .into_par_iter()
                .map(|i| (bits(c, i), bits(c, i)))
                .reduce(|| (u64::MAX, 0), |a, b| (a.0.min(b.0), a.1.max(b.1)));
            (c, low, u64::BITS - (high - low).leading_zeros())
        })
        .filter(|(_, _, width)| *width > 0)
        .collect();
    let total: u32 = plan.iter().map(|p| p.2).sum();
    let rows = if total <= 64 {
        positions(n, |i| {
            plan.iter().fold(0u64, |key, (c, low, width)| {
                key.checked_shl(*width).unwrap_or(0) | (bits(c, i) - low)
            })
        })
    } else if total <= 128 {
        positions(n, |i| {
            plan.iter().fold(0u128, |key, (c, low, width)| {
                key << width | u128::from(bits(c, i) - low)
            })
        })
    } else {
        let mut rows: Vec<u32> = (0..n as u32).collect();
        rows.par_sort_by(|&a, &b| {
            plan.iter()
                .map(|(c, ..)| bits(c, a as usize).cmp(&bits(c, b as usize)))
                .find(|o| o.is_ne())
                .unwrap_or(Ordering::Equal)
        });
        rows.into_iter()
            .map(|i| i64::from(i).to_le_bytes())
            .collect()
    };
    pack("Int64", rows)
}

pub(super) fn record<'a>(fields: impl IntoIterator<Item = (&'a str, Value)>) -> Value {
    Value::Record(fields.into_iter().map(|(k, v)| (k.to_owned(), v)).collect())
}

/// Where each wanted value sits in its own ascending part of a column.
fn equal_range(sorted: &Value, wanted: &Side, from: &Side, to: &Side) -> Checked<Value> {
    let packed = matches!(sorted, Value::Record(_))
        .then(|| Packed::read(sorted))
        .transpose()?;
    let plain = packed.is_none().then(|| ints(sorted)).transpose()?;
    let sorted = plain.as_ref().map_or(&[][..], Cells::raw);
    if ![wanted, from, to].iter().all(|s| s.integral()) {
        return Err("expected Int64 columns".into());
    }
    // A column of one cell stands beside longer ones like a number.
    let ranges = [wanted, from, to]
        .into_iter()
        .filter(|s| s.len() != Some(1));
    let mut lengths = ranges.filter_map(Side::len);
    let n = lengths.next().unwrap_or(1);
    if lengths.any(|m| m != n) {
        return Err("columns differ in length".into());
    }
    let at = |s: &Side, i: usize| s.int(if s.len() == Some(1) { 0 } else { i });
    room(2 * n)?;
    let find = |i: usize| -> Checked<[[u8; 8]; 2]> {
        let x = at(wanted, i);
        let (a, b) = (
            usize::try_from(at(from, i)).map_err(|_| "range outside the column")?,
            usize::try_from(at(to, i)).map_err(|_| "range outside the column")?,
        );
        if let Some(packed) = &packed {
            let (low, high) = packed.find_checked(x, a, b)?;
            return Ok([low as i64, high as i64].map(i64::to_le_bytes));
        }
        let part = sorted.get(a..b).ok_or("range outside the column")?;
        let low = part.partition_point(|c| int(c) < x);
        // Most ranges are short, so look nearby before halving the rest.
        let rest = &part[low..];
        let mut reach = 1;
        while reach < rest.len() && int(&rest[reach]) == x {
            reach *= 2;
        }
        let end = low + rest[..reach.min(rest.len())].partition_point(|c| int(c) <= x);
        Ok([(a + low) as i64, (a + end) as i64].map(i64::to_le_bytes))
    };
    let pairs: Checked<Vec<_>> = if n < PARALLEL / 8 {
        (0..n).map(find).collect()
    } else {
        (0..n).into_par_iter().map(find).collect()
    };
    let pairs = pairs?;
    Ok(record([
        ("low", pack("Int64", pairs.iter().map(|p| p[0]).collect())?),
        ("high", pack("Int64", pairs.iter().map(|p| p[1]).collect())?),
    ]))
}

/// List every position of every range, with the row its range came from.
fn expand_ranges(from: &Value, to: &Value) -> Checked<Value> {
    let (from, to) = (ints(from)?, ints(to)?);
    let (from, to) = (from.raw(), to.raw());
    if from.len() != to.len() {
        return Err("columns differ in length".into());
    }
    let mut total = 0usize;
    for (a, b) in from.iter().zip(to) {
        let size = int(b)
            .checked_sub(int(a))
            .and_then(|n| usize::try_from(n).ok())
            .ok_or("a range ends before it starts")?;
        total = total.checked_add(size).ok_or("too many positions")?;
    }
    // Apart from the two outputs, keep one starting position per output
    // block, not a prefix vector proportional to the number of input ranges.
    // A single very long range can use every worker too.
    let parallel = total >= PARALLEL;
    let blocks = if parallel {
        total.div_ceil(PARALLEL)
    } else {
        0
    };
    let bytes = total
        .checked_mul(2 * size_of::<[u8; 8]>())
        .and_then(|bytes| bytes.checked_add(blocks.checked_mul(size_of::<(usize, usize)>())?))
        .filter(|&bytes| bytes <= isize::MAX as usize)
        .ok_or("too many positions")?;
    memory::lacks(bytes).map_or(Ok(()), Err)?;
    let mut parent = Vec::new();
    let mut at = Vec::new();
    parent
        .try_reserve_exact(total)
        .map_err(|_| "too many positions")?;
    at.try_reserve_exact(total)
        .map_err(|_| "too many positions")?;
    if parallel {
        let mut starts = Vec::new();
        starts
            .try_reserve_exact(blocks)
            .map_err(|_| "too many positions")?;
        let (mut written, mut next) = (0usize, 0usize);
        for (row, (a, b)) in from.iter().zip(to).enumerate() {
            let end = written + (int(b) - int(a)) as usize;
            while next < end {
                starts.push((row, next - written));
                next += PARALLEL;
            }
            written = end;
        }
        parent.resize(total, [0; 8]);
        at.resize(total, [0; 8]);
        // The outputs are disjoint slices of the same allocation. Join
        // each wave before checking the caller's memory/deadline again.
        for (wave, (parents, positions)) in parent
            .chunks_mut(PARALLEL * BLOCKS)
            .zip(at.chunks_mut(PARALLEL * BLOCKS))
            .enumerate()
        {
            room(0)?;
            let begin = wave * BLOCKS;
            let end = (begin + BLOCKS).min(starts.len());
            parents
                .par_chunks_mut(PARALLEL)
                .zip(positions.par_chunks_mut(PARALLEL))
                .zip(starts[begin..end].par_iter())
                .for_each(|((parent, at), &start)| expand_block(from, to, start, parent, at));
        }
    } else {
        for (row, (a, b)) in from.iter().zip(to).enumerate() {
            let (a, b) = (int(a), int(b));
            parent.extend(std::iter::repeat_n(
                (row as i64).to_le_bytes(),
                (b - a) as usize,
            ));
            at.extend((a..b).map(i64::to_le_bytes));
        }
    }
    room(0)?;
    Ok(record([
        ("parent", pack("Int64", parent)?),
        ("at", pack("Int64", at)?),
    ]))
}

/// Fill a contiguous output block using a verified input row and offset.
fn expand_block(
    from: &[[u8; 8]],
    to: &[[u8; 8]],
    (mut row, mut offset): (usize, usize),
    parent: &mut [[u8; 8]],
    at: &mut [[u8; 8]],
) {
    let mut written = 0;
    while written < parent.len() {
        let first = int(&from[row]);
        let length = (int(&to[row]) - first) as usize;
        let take = (length - offset).min(parent.len() - written);
        let end = written + take;
        parent[written..end].fill((row as i64).to_le_bytes());
        let start = first + offset as i64;
        for (i, position) in at[written..end].iter_mut().enumerate() {
            *position = (start + i as i64).to_le_bytes();
        }
        written = end;
        row += 1;
        offset = 0;
    }
}

/// The scalar equivalent of the last running sum, without an output prefix
/// vector. Intermediate overflow is still an error, even when later cells
/// would bring the total back into range.
fn column_sum(v: &Value) -> Checked<Value> {
    match column(v)? {
        Column::Ints(c) => {
            let cells = c.raw();
            if cells.len() < PARALLEL {
                room(0)?;
                let total = cells
                    .iter()
                    .try_fold(0i64, |sum, cell| sum.checked_add(int(cell)))
                    .ok_or("integer column overflow")?;
                return Ok(Value::Integer(total));
            }
            memory::lacks(BLOCKS * size_of::<(i128, i128, i128)>()).map_or(Ok(()), Err)?;
            let mut total = 0i128;
            // Each block records its exact total and extrema of all its
            // prefixes. Offsetting these extrema by the preceding total
            // detects precisely the overflow of the ordered Int64 fold.
            let summarize = |cells: &[[u8; 8]]| {
                let (mut sum, mut low, mut high) = (0i128, 0i128, 0i128);
                for cell in cells {
                    sum += i128::from(int(cell));
                    low = low.min(sum);
                    high = high.max(sum);
                }
                (sum, low, high)
            };
            let mut add = |(sum, low, high): (i128, i128, i128)| -> Checked<()> {
                if total + low < i128::from(i64::MIN) || total + high > i128::from(i64::MAX) {
                    return Err("integer column overflow".into());
                }
                total += sum;
                Ok(())
            };
            for wave in cells.chunks(PARALLEL * BLOCKS) {
                room(0)?;
                if wave.len() < PARALLEL {
                    add(summarize(wave))?;
                } else {
                    let parts: Vec<_> = wave.par_chunks(PARALLEL).map(summarize).collect();
                    for part in parts {
                        add(part)?;
                    }
                }
            }
            room(0)?;
            Ok(Value::Integer(total as i64))
        }
        Column::Floats(c) => {
            // Never reassociate floating addition; agree with runningSum.
            let mut total = 0.0;
            for block in c.raw().chunks(PARALLEL) {
                room(0)?;
                for cell in block {
                    total += float(cell);
                }
            }
            room(0)?;
            super::binary::scalar_value("Float64".parse()?, Scalar::Float(total))
        }
    }
}

fn running_sum(v: &Value) -> Checked<Value> {
    match column(v)? {
        Column::Ints(c) => {
            room(c.raw().len())?;
            let mut total = 0i64;
            let mut out = vec![total.to_le_bytes()];
            for cell in c.raw() {
                total = total
                    .checked_add(int(cell))
                    .ok_or("integer column overflow")?;
                out.push(total.to_le_bytes());
            }
            pack("Int64", out)
        }
        Column::Floats(c) => {
            room(c.raw().len())?;
            let mut total = 0f64;
            let mut out = vec![total.to_le_bytes()];
            for cell in c.raw() {
                total += float(cell);
                out.push(total.to_le_bytes());
            }
            pack("Float64", out)
        }
    }
}

/// Add up each stretch of rows between two neighbouring bounds.
fn range_sums(v: &Value, bounds: &Value) -> Checked<Value> {
    let bounds = ints(bounds)?;
    type CellResult = Result<[u8; 8], &'static str>;
    fn part(cells: &[[u8; 8]], (a, b): (i64, i64)) -> Result<&[[u8; 8]], &'static str> {
        usize::try_from(a)
            .ok()
            .zip(usize::try_from(b).ok())
            .and_then(|(a, b)| cells.get(a..b))
            .ok_or("range outside the column")
    }
    fn groups(
        bounds: &[[u8; 8]],
        values: usize,
        add: impl Fn((i64, i64)) -> CellResult + Sync + Send,
    ) -> Checked<Vec<[u8; 8]>> {
        let n = bounds.len().saturating_sub(1);
        let parallel = n >= PARALLEL / 8 || (n >= 64 && values >= PARALLEL);
        // Preserve the first error in logical group order. An ordered batch
        // of small results avoids nondeterministic parallel error selection.
        let batch = PARALLEL / 4;
        let scratch = if parallel {
            n.min(batch) * size_of::<CellResult>()
        } else {
            0
        };
        memory::lacks(n.saturating_mul(8).saturating_add(scratch)).map_or(Ok(()), Err)?;
        let mut out = Vec::with_capacity(n);
        let one = |i: usize| add((int(&bounds[i]), int(&bounds[i + 1])));
        for start in (0..n).step_by(batch) {
            room(0)?;
            let end = (start + batch).min(n);
            if parallel {
                let results: Vec<_> = (start..end).into_par_iter().map(one).collect();
                for result in results {
                    out.push(result?);
                }
            } else {
                for i in start..end {
                    out.push(one(i)?);
                }
            }
        }
        room(0)?;
        Ok(out)
    }
    match column(v)? {
        Column::Ints(c) => {
            let add = |p| {
                part(c.raw(), p)?
                    .iter()
                    .try_fold(0i64, |n, x| n.checked_add(int(x)))
                    .map(i64::to_le_bytes)
                    .ok_or("integer column overflow")
            };
            pack("Int64", groups(bounds.raw(), c.raw().len(), add)?)
        }
        Column::Floats(c) => {
            let add = |p| {
                Ok(part(c.raw(), p)?
                    .iter()
                    .map(float)
                    .sum::<f64>()
                    .to_le_bytes())
            };
            pack("Float64", groups(bounds.raw(), c.raw().len(), add)?)
        }
    }
}

fn ids(cells: Vec<i64>) -> Checked<Value> {
    pack("Int64", cells.into_iter().map(i64::to_le_bytes).collect())
}

/// Exact identifier-key pairs; query-language treatment of unbound cells
/// and compatible solutions is deliberately outside the numeric primitive.
fn join_pairs(left: &[Value], right: &[Value]) -> Checked<Value> {
    let left = left.iter().map(ints).collect::<Checked<Vec<_>>>()?;
    let right = right.iter().map(ints).collect::<Checked<Vec<_>>>()?;
    let left: Vec<_> = left.iter().map(Cells::raw).collect();
    let right: Vec<_> = right.iter().map(Cells::raw).collect();
    let pairs = join::pairs(&left, &right, |bytes| {
        memory::lacks(bytes).map_or(Ok(()), Err)
    })?;
    Ok(record([
        ("left", pack("Int64", pairs.left)?),
        ("right", pack("Int64", pairs.right)?),
        ("algorithm", Value::String(pairs.algorithm.into())),
    ]))
}

fn strings(list: &[Value]) -> Checked<Vec<&str>> {
    fn read(v: &Value) -> Checked<&str> {
        match v {
            Value::String(s) => Ok(s.as_str()),
            _ => Err("expected a list of strings".to_string()),
        }
    }
    list.iter().map(read).collect()
}

pub(super) fn apply(name: &str, args: &[Value]) -> Checked<Value> {
    match (name, args) {
        ("series", [n]) => pack("Int64", fill(integer(n)?, |i| (i as i64).to_le_bytes())?),
        ("repeated", [value, n]) => match Side::new(value)? {
            Side::Int(x) => pack("Int64", fill(integer(n)?, |_| x.to_le_bytes())?),
            Side::Float(x) => pack("Float64", fill(integer(n)?, |_| x.to_le_bytes())?),
            _ => Err("expected a number to repeat".into()),
        },
        ("combine", [Value::String(op), a, b]) => combine(op, &Side::new(a)?, &Side::new(b)?),
        ("choose", [mask, a, b]) => choose(mask, &Side::new(a)?, &Side::new(b)?),
        ("whereTrue", [mask]) => {
            let mask = ints(mask)?;
            room(mask.raw().len())?;
            let rows = mask.raw().iter().enumerate().filter(|(_, c)| int(c) != 0);
            pack(
                "Int64",
                rows.map(|(i, _)| (i as i64).to_le_bytes()).collect(),
            )
        }
        ("sortIndex", [Value::List(columns)]) => sort_index(columns.as_slice()),
        ("equalRange", [sorted, wanted, from, to]) => equal_range(
            sorted,
            &Side::new(wanted)?,
            &Side::new(from)?,
            &Side::new(to)?,
        ),
        ("expandRanges", [from, to]) => expand_ranges(from, to),
        ("runningSum", [values]) => running_sum(values),
        ("columnSum", [values]) => column_sum(values),
        ("rangeSums", [values, bounds]) => range_sums(values, bounds),
        ("joinPairs", [Value::List(left), Value::List(right)]) => {
            join_pairs(left.as_slice(), right.as_slice())
        }
        ("packColumn", [cells]) => {
            let cells = ints(cells)?;
            room(cells.raw().len())?;
            let cells: Vec<i64> = cells.raw().iter().map(int).collect();
            packed::pack(&cells)
        }
        ("readColumn", [cells, low, high]) => pack("Int64", packed::read_span(cells, low, high)?),
        ("columnValues", [cells]) => pack("Int64", Packed::read(cells)?.keys()?),
        ("columnAt", [Value::List(parts), rows, other]) => {
            let rows = ints(rows)?;
            room(rows.raw().len())?;
            let Side::Int(other) = Side::new(other)? else {
                return Err("expected a whole number for rows outside the column".into());
            };
            pack(
                "Int64",
                packed::read_at(parts.as_slice(), rows.raw(), other)?,
            )
        }
        ("packTexts", [Value::List(texts)]) => {
            let texts = strings(texts.as_slice())?;
            pack_texts(texts.len(), |i| Ok(texts[i].into())).map(record)
        }
        ("valueTexts", [kinds, numbers]) => {
            let (kinds, numbers) = (ints(kinds)?, ints(numbers)?);
            room(kinds.raw().len().saturating_mul(8))?;
            value_texts(kinds.raw(), numbers.raw())
        }
        ("textIndex", [stores]) => Stores::of(stores)?.join(),
        ("searchTexts", [stores, Value::String(mode), Value::String(p)]) => {
            ids(Stores::of(stores)?.search(&Test::new(mode, p)?)?)
        }
        ("rankTexts", [stores, rows]) => {
            let rows = ints(rows)?;
            room(rows.raw().len().saturating_mul(2))?;
            ids(Stores::of(stores)?.rank(rows.raw())?)
        }
        ("findText", [stores, Value::List(wanted)]) => {
            let stores = Stores::of(stores)?;
            let find = |s: &str| Ok(stores.find(s)?.map_or(-1, |i| i as i64));
            let found: Checked<_> = strings(wanted.as_slice())?.into_iter().map(find).collect();
            ids(found?)
        }
        ("matchTexts", [stores, rows, Value::String(mode), Value::String(p)]) => {
            let rows = ints(rows)?;
            room(rows.raw().len())?;
            ids(Stores::of(stores)?.test(rows.raw(), &Test::new(mode, p)?)?)
        }
        ("textsAt", [stores, rows]) => {
            let (stores, rows) = (Stores::of(stores)?, ints(rows)?);
            room(rows.raw().len().saturating_mul(16))?;
            let read = |c| {
                Ok(Value::String(
                    stores.get(int(c))?.unwrap_or_default().into_owned().into(),
                ))
            };
            rows.raw()
                .iter()
                .map(read)
                .collect::<Checked<_>>()
                .map(Value::List)
        }
        _ => Err(format!("invalid column arguments to {name}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dense(xs: &[i64]) -> Value {
        pack("Int64", xs.iter().map(|x| x.to_le_bytes()).collect()).unwrap()
    }
    fn reals(xs: &[f64]) -> Value {
        pack("Float64", xs.iter().map(|x| x.to_le_bytes()).collect()).unwrap()
    }
    fn read(v: &Value) -> Vec<i64> {
        ints(v).unwrap().raw().iter().map(int).collect()
    }
    fn part(v: &Value, name: &str) -> Vec<i64> {
        let Value::Record(r) = v else { panic!() };
        read(r.get(name).unwrap())
    }
    /// Repeatable scattered numbers from 0 up to `below`.
    fn scattered(n: usize, below: i64) -> Vec<i64> {
        let mut x = 7u64;
        (0..n)
            .map(|_| {
                x = x
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1_442_695);
                (x >> 33) as i64 % below
            })
            .collect()
    }

    #[test]
    fn sorting_is_stable_and_agrees_with_a_plain_sort() {
        // Small enough for one word, then two words, then neither.
        for (n, spread) in [
            (50, 5),
            (40_000, 90),
            (40_000, i64::from(i32::MAX)),
            (500, i64::MAX),
        ] {
            let columns: Vec<Vec<i64>> = (0..3)
                .map(|k| scattered(n + k, spread)[k..].to_vec())
                .collect();
            let columns: Vec<Vec<i64>> = columns
                .into_iter()
                .map(|c| {
                    c.into_iter()
                        .map(|x| x.wrapping_mul(spread / 3 + 1) - 9)
                        .collect()
                })
                .collect();
            let mut expected: Vec<i64> = (0..n as i64).collect();
            expected.sort_by_key(|&i| {
                columns
                    .iter()
                    .map(|c: &Vec<i64>| c[i as usize])
                    .collect::<Vec<_>>()
            });
            let values: Vec<Value> = columns.iter().map(|c| dense(c)).collect();
            assert_eq!(read(&sort_index(&values).unwrap()), expected);
        }
        let mixed = [reals(&[2.0, f64::NAN, -1.5, 0.0, -0.0])];
        assert_eq!(read(&sort_index(&mixed).unwrap()), [2, 3, 4, 0, 1]);
        assert_eq!(read(&sort_index(&[dense(&[])]).unwrap()), [0i64; 0]);
    }

    #[test]
    fn ranges_match_a_linear_scan() {
        let mut sorted = scattered(9000, 700);
        sorted.sort_unstable();
        let wanted = scattered(9000, 720);
        let found = apply(
            "equalRange",
            &[
                dense(&sorted),
                dense(&wanted),
                Value::Integer(0),
                Value::Integer(9000),
            ],
        )
        .unwrap();
        let (from, to) = (part(&found, "low"), part(&found, "high"));
        for (i, x) in wanted.iter().enumerate().step_by(37) {
            assert_eq!(from[i], sorted.iter().filter(|y| *y < x).count() as i64);
            assert_eq!(
                to[i] - from[i],
                sorted.iter().filter(|y| *y == x).count() as i64
            );
        }
        let all = apply("expandRanges", &[dense(&[4, 9, 2]), dense(&[6, 9, 3])]).unwrap();
        assert_eq!(part(&all, "parent"), [0, 0, 2]);
        assert_eq!(part(&all, "at"), [4, 5, 2]);
    }

    #[test]
    fn packed_range_feeds_generic_ordered_reduction() {
        // Model a bounded database range scan and grouped count. Each key has
        // 130 rows, so several groups cross the 64-row span-window boundary.
        let rows: Vec<i64> = (0i64..30)
            .flat_map(|key| std::iter::repeat(key).take(130))
            .collect();
        let source = packed::pack(&rows).unwrap();
        let sorted = Packed::read(&source).unwrap();
        let (from, _) = sorted.find_checked(9, 0, sorted.len()).unwrap();
        let (to, _) = sorted.find_checked(21, from, sorted.len()).unwrap();
        let mut counts = Vec::new();
        let mut pending: Option<(i64, usize)> = None;
        let mut window_from = from;
        while window_from < to {
            let window_to = (window_from + 64).min(to);
            let cells = sorted.span(window_from, window_to).unwrap();
            assert_eq!(cells.len(), window_to - window_from);
            assert!(cells.len() <= 64);
            for cell in cells {
                let value = i64::from_le_bytes(cell);
                match pending {
                    Some((key, count)) if key == value => pending = Some((key, count + 1)),
                    Some(group) => {
                        counts.push(group);
                        pending = Some((value, 1));
                    }
                    None => pending = Some((value, 1)),
                }
            }
            window_from = window_to;
        }
        if let Some(group) = pending {
            counts.push(group);
        }
        let mut expected = std::collections::BTreeMap::new();
        for &value in &rows {
            if (9..21).contains(&value) {
                *expected.entry(value).or_insert(0usize) += 1;
            }
        }
        assert_eq!(counts, expected.into_iter().collect::<Vec<_>>());
        assert_eq!(counts, (9i64..21).map(|key| (key, 130)).collect::<Vec<_>>());
    }

    #[test]
    fn expanded_ranges_keep_order_across_parallel_blocks_and_waves() {
        let cases = [
            vec![(-3, -1), (7, 7), (0, 3)],
            vec![(i64::MIN, i64::MIN + 2), (9, 9), (1, PARALLEL as i64)],
            vec![(0, (PARALLEL * BLOCKS + 17) as i64), (i64::MAX, i64::MAX)],
            (0..(PARALLEL * 2))
                .map(|i| {
                    let left = (i as i64 % 19) - 10;
                    (left, left + (i % 5) as i64)
                })
                .collect(),
        ];
        for ranges in cases {
            let (low, high): (Vec<_>, Vec<_>) = ranges.iter().copied().unzip();
            let actual = expand_ranges(&dense(&low), &dense(&high)).unwrap();
            let expected: Vec<_> = ranges
                .iter()
                .enumerate()
                .flat_map(|(row, &(a, b))| (a..b).map(move |at| (row as i64, at)))
                .collect();
            let (parent, at): (Vec<_>, Vec<_>) = expected.into_iter().unzip();
            assert_eq!(part(&actual, "parent"), parent);
            assert_eq!(part(&actual, "at"), at);
        }
        let empty = expand_ranges(&dense(&[]), &dense(&[])).unwrap();
        assert!(part(&empty, "at").is_empty());
        assert!(part(&empty, "parent").is_empty());
        assert_eq!(
            expand_ranges(&dense(&[1]), &dense(&[])).err().unwrap(),
            "columns differ in length"
        );
        assert_eq!(
            expand_ranges(&dense(&[0, 7]), &dense(&[50_000, 6]))
                .err()
                .unwrap(),
            "a range ends before it starts"
        );
        assert_eq!(
            expand_ranges(&dense(&[i64::MIN]), &dense(&[i64::MAX]))
                .err()
                .unwrap(),
            "a range ends before it starts"
        );
        assert_eq!(
            expand_ranges(&dense(&[0]), &dense(&[i64::MAX]))
                .err()
                .unwrap(),
            "too many positions"
        );
    }

    #[test]
    fn large_expansion_is_refused_before_allocating_outputs() {
        let from = dense(&[0]);
        let to = dense(&[PARALLEL as i64 * 64]);
        let (result, stopped) = memory::within(
            memory::Allowance {
                bytes: Some(1024 * 1024),
                time: None,
            },
            || expand_ranges(&from, &to),
        );
        assert!(result.is_err());
        assert!(stopped.unwrap().contains("memory limit"));
    }

    #[test]
    fn grouped_sums_preserve_exact_serial_fold_and_error_order() {
        let n = PARALLEL * 2 + 47;
        let integers: Vec<_> = (0..n).map(|i| (i as i64 % 23) - 11).collect();
        let floats: Vec<_> = (0..n)
            .map(|i| [1e16, 1.0, -1e16, -0.0, f64::NAN, 3.0][i % 6])
            .collect();
        let mut bounds: Vec<i64> = (0..n).step_by(3).map(|i| i as i64).collect();
        bounds.insert(1, 0); // Empty group.
        bounds.push(n as i64);
        let expected: Vec<_> = bounds
            .windows(2)
            .map(|w| integers[w[0] as usize..w[1] as usize].iter().sum::<i64>())
            .collect();
        assert_eq!(
            read(&range_sums(&dense(&integers), &dense(&bounds)).unwrap()),
            expected
        );
        let expected: Vec<_> = bounds
            .windows(2)
            .map(|w| {
                floats[w[0] as usize..w[1] as usize]
                    .iter()
                    .sum::<f64>()
                    .to_le_bytes()
            })
            .collect();
        let Column::Floats(found) =
            column(&range_sums(&reals(&floats), &dense(&bounds)).unwrap()).unwrap()
        else {
            panic!()
        };
        assert_eq!(found.raw(), expected);

        let mut invalid = vec![2; PARALLEL];
        invalid[0] = 0;
        invalid[2] = 3;
        assert_eq!(
            range_sums(&dense(&[i64::MAX, 1]), &dense(&invalid))
                .err()
                .unwrap(),
            "integer column overflow"
        );
        invalid[1] = 3; // First invalid range now precedes every other error.
        assert_eq!(
            range_sums(&dense(&[i64::MAX, 1]), &dense(&invalid))
                .err()
                .unwrap(),
            "range outside the column"
        );
    }

    #[test]
    fn column_sum_matches_prefix_total_and_prefix_overflow() {
        let values = [
            vec![],
            vec![1, -2, 8],
            (0..PARALLEL * BLOCKS + 11)
                .map(|i| (i % 19) as i64 - 9)
                .collect(),
        ];
        for cells in values {
            let input = dense(&cells);
            let expected = read(&running_sum(&input).unwrap())[cells.len()];
            assert!(matches!(column_sum(&input).unwrap(), Value::Integer(n) if n == expected));
        }
        for limit in [i64::MAX, i64::MIN] {
            let mut input = vec![0; PARALLEL * 2 + 1];
            input[PARALLEL - 1] = limit;
            input[PARALLEL] = if limit == i64::MAX { 1 } else { -1 };
            input[PARALLEL + 1] = -input[PARALLEL];
            assert_eq!(
                column_sum(&dense(&input)).err().unwrap(),
                running_sum(&dense(&input)).err().unwrap()
            );
        }
        // This block exceeds Int64 in isolation, but the preceding prefix
        // offsets it. The ordered fold must remain legal.
        let mut offset = vec![0; PARALLEL * 2];
        offset[PARALLEL - 1] = -1;
        offset[PARALLEL] = i64::MAX;
        offset[PARALLEL + 1] = 1;
        assert!(matches!(
            column_sum(&dense(&offset)).unwrap(),
            Value::Integer(i64::MAX)
        ));
        for values in [
            vec![],
            vec![1e16, 1.0, -1e16, 0.5],
            vec![f64::NAN],
            vec![f64::MAX, f64::MAX],
        ] {
            let input = reals(&values);
            let prefix = running_sum(&input).unwrap();
            let Value::Dense(prefix) = prefix else {
                panic!()
            };
            let last = super::super::binary::extract(&prefix, values.len());
            match (column_sum(&input), last) {
                (Ok(Value::Float(a)), Ok(Value::Float(b))) => {
                    assert_eq!(a.value().to_bits(), b.value().to_bits())
                }
                (Err(a), Err(b)) => assert_eq!(a, b),
                _ => panic!("columnSum disagrees with the last prefix"),
            }
        }
    }

    #[test]
    fn column_kernels_through_public_standard_module() {
        use crate::program::Engine;
        use ebo_modules::{Program, Source};
        let source = r#"
            ...std::columns.
            ...std::binary::prelude.
            expanded = expandRanges(tensor("Int64", [0, 7]), tensor("Int64", [70000, 7])).
            total = columnSum(expanded::at).
            groups = rangeSums(expanded::at, tensor("Int64", [0, 3, 70000])).
            pairs = joinPairs([tensor("Int64", [2, 1, 2])], [tensor("Int64", [1, 2, 2])]).
        "#;
        let mut read = |_: &str, _: &str| Err("unexpected resource".into());
        let program = Program::link(Source::new("columns-test.ebo", source), &mut read).unwrap();
        let report = Engine::new(&program, &mut read).run(None).unwrap();
        let value = |name| &report.values.iter().find(|(n, _)| n == name).unwrap().1;
        assert!(matches!(value("total"), Value::Integer(2_449_965_000)));
        assert_eq!(self::read(value("groups")), [3, 2_449_964_997]);
        assert_eq!(part(value("pairs"), "left"), [0, 0, 1, 2, 2]);
        assert_eq!(part(value("pairs"), "right"), [1, 2, 0, 1, 2]);
    }

    #[test]
    fn columns_and_numbers_combine() {
        let op = |op: &str, a: Value, b: Value| apply("combine", &[Value::String(op.into()), a, b]);
        assert_eq!(
            read(&op("+", dense(&[1, 2]), Value::Integer(3)).unwrap()),
            [4, 5]
        );
        assert_eq!(
            read(&op("<", dense(&[1, 2]), reals(&[1.5, f64::NAN])).unwrap()),
            [1, 0]
        );
        assert!(op("*", dense(&[i64::MAX]), Value::Integer(2)).is_err());
        assert!(op("+", dense(&[1]), dense(&[1, 2])).is_err());
        assert!(op("+", Value::Integer(1), Value::Integer(2)).is_err());
        let picked = apply(
            "choose",
            &[dense(&[1, 0]), Value::Integer(7), dense(&[1, 2])],
        );
        assert_eq!(read(&picked.unwrap()), [7, 2]);
        assert_eq!(
            read(&apply("whereTrue", &[dense(&[0, 1, 1])]).unwrap()),
            [1, 2]
        );
        assert_eq!(
            read(&apply("runningSum", &[dense(&[4, 5])]).unwrap()),
            [0, 4, 9]
        );
        let sums = apply("rangeSums", &[dense(&[4, 5, 6]), dense(&[0, 2, 2, 3])]);
        assert_eq!(read(&sums.unwrap()), [9, 0, 6]);
        assert!(apply("rangeSums", &[dense(&[4]), dense(&[0, 2])]).is_err());
        assert!(gather(&dense(&[1]), &dense(&[1])).unwrap().is_err());
        assert!(gather(&dense(&[1]), &dense(&[-1])).unwrap().is_err());
    }

    #[test]
    fn texts_are_packed_found_and_read_back() {
        let list =
            |xs: &[&str]| Value::List(xs.iter().map(|s| Value::String((*s).into())).collect());
        let texts = list(&["I\u{1}a", "L\u{1}band\u{1}en", "S\u{1}banana"]);
        let store = apply("packTexts", &[texts]).unwrap();
        let stores = Value::List([store].into_iter().collect());
        let wanted = list(&["S\u{1}banana", "I\u{1}a", "S\u{1}ban"]);
        let found = apply("findText", &[stores.clone(), wanted]).unwrap();
        assert_eq!(read(&found), [2, 0, -1]);
        let test = |mode: &str, pattern: &str| {
            let args = [
                stores.clone(),
                dense(&[0, 1, 2, 3]),
                Value::String(mode.into()),
                Value::String(pattern.into()),
            ];
            read(&apply("matchTexts", &args).unwrap())
        };
        assert_eq!(test("contains", "nan"), [-1, 0, 1, -1]);
        assert_eq!(test("regex", "d$"), [-1, 1, 0, -1]);
        assert_eq!(test("language", "en"), [-1, 1, 0, -1]);
        assert_eq!(test("str:starts", "a"), [1, 0, 0, -1]);
        let Value::List(back) = apply("textsAt", &[stores, dense(&[2, 0, 3])]).unwrap() else {
            panic!()
        };
        assert_eq!(
            strings(back.as_slice()).unwrap(),
            ["S\u{1}banana", "I\u{1}a", ""]
        );
    }

    #[test]
    fn a_packed_column_works_like_a_plain_one() {
        let mut cells = scattered(9000, 700);
        cells.sort_unstable();
        let packed = apply("packColumn", &[dense(&cells)]).unwrap();
        let wanted = dense(&scattered(500, 720));
        let find = |column: &Value| {
            let args = [
                column.clone(),
                wanted.clone(),
                Value::Integer(0),
                Value::Integer(9000),
            ];
            let found = apply("equalRange", &args).unwrap();
            (part(&found, "low"), part(&found, "high"))
        };
        assert_eq!(find(&packed), find(&dense(&cells)));
        let span = [packed.clone(), Value::Integer(10), Value::Integer(4000)];
        assert_eq!(read(&apply("readColumn", &span).unwrap()), cells[10..4000]);
        let parts = Value::List([packed, dense(&[-4])].into_iter().collect());
        let at = apply(
            "columnAt",
            &[parts, dense(&[9000, 7, -1]), Value::Integer(-9)],
        );
        assert_eq!(read(&at.unwrap()), [-4, cells[7], -9]);
    }
}
