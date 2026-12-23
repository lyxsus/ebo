//! Whole-column operations on Int64 and Float64 vectors. A program that keeps
//! a table as columns pays for one evaluation step per operation, not per row.
//! A Float64 column may hold NaN for a missing number, which no test accepts.
use super::texts::{Test, Texts, index_texts, match_texts, pack_texts, search_texts};
use super::{Value, binary::integer, binary::scalar};
use crate::memory;
use ebo_binary::{Bytes, DType, Scalar, Tensor};
use rayon::prelude::*;
use std::cmp::Ordering;

type Checked<T> = std::result::Result<T, String>;
/// Below this many rows a second thread costs more than it saves.
const PARALLEL: usize = 1 << 15;

pub(super) fn signature(name: &str) -> Option<(usize, &'static [&'static str])> {
    Some(match name {
        "series" | "whereTrue" | "sortIndex" | "runningSum" => (1, &[]),
        "repeated" | "expandRanges" | "rangeSums" => (2, &[]),
        "packTexts" => (1, &[]),
        "textIndex" => (3, &[]),
        "combine" | "choose" => (3, &[]),
        "findText" | "textsAt" => (4, &[]),
        "equalRange" => (4, &[]),
        "matchTexts" => (6, &[]),
        "searchTexts" => (8, &[]),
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
    Tensor::new(dtype.parse()?, vec![n], cells.into_flattened().into()).map(Value::Dense)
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
        _ => Err("expected one of + - * min max == != < <= > >=".into()),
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

fn record<const N: usize>(fields: [(&str, Value); N]) -> Value {
    Value::Record(fields.into_iter().map(|(k, v)| (k.to_owned(), v)).collect())
}

/// Where each wanted value sits in its own ascending part of a column.
fn equal_range(sorted: &Value, wanted: &Side, from: &Side, to: &Side) -> Checked<Value> {
    let sorted = ints(sorted)?;
    let sorted = sorted.raw();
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
    let find = |i: usize| -> Option<[[u8; 8]; 2]> {
        let x = at(wanted, i);
        let (a, b) = (
            usize::try_from(at(from, i)).ok()?,
            usize::try_from(at(to, i)).ok()?,
        );
        let part = sorted.get(a..b)?;
        let low = part.partition_point(|c| int(c) < x);
        // Most ranges are short, so look nearby before halving the rest.
        let rest = &part[low..];
        let mut reach = 1;
        while reach < rest.len() && int(&rest[reach]) == x {
            reach *= 2;
        }
        let end = low + rest[..reach.min(rest.len())].partition_point(|c| int(c) <= x);
        Some([(a + low) as i64, (a + end) as i64].map(i64::to_le_bytes))
    };
    let pairs: Option<Vec<_>> = if n < PARALLEL / 8 {
        (0..n).map(find).collect()
    } else {
        (0..n).into_par_iter().map(find).collect()
    };
    let pairs = pairs.ok_or("range outside the column")?;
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
    room(total.saturating_mul(2))?;
    let (mut parent, mut at) = (Vec::with_capacity(total), Vec::with_capacity(total));
    for (row, (a, b)) in from.iter().zip(to).enumerate() {
        let (a, b) = (int(a), int(b));
        parent.extend(std::iter::repeat_n(
            (row as i64).to_le_bytes(),
            (b - a) as usize,
        ));
        at.extend((a..b).map(i64::to_le_bytes));
    }
    Ok(record([
        ("parent", pack("Int64", parent)?),
        ("at", pack("Int64", at)?),
    ]))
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
    let parts = bounds.raw().windows(2).map(|w| (int(&w[0]), int(&w[1])));
    fn part(cells: &[[u8; 8]], (a, b): (i64, i64)) -> Checked<&[[u8; 8]]> {
        usize::try_from(a)
            .ok()
            .zip(usize::try_from(b).ok())
            .and_then(|(a, b)| cells.get(a..b))
            .ok_or_else(|| "range outside the column".into())
    }
    match column(v)? {
        Column::Ints(c) => {
            let add = |p| {
                part(c.raw(), p)?
                    .iter()
                    .try_fold(0i64, |n, x| n.checked_add(int(x)))
                    .map(i64::to_le_bytes)
                    .ok_or_else(|| "integer column overflow".to_string())
            };
            pack("Int64", parts.map(add).collect::<Checked<_>>()?)
        }
        Column::Floats(c) => {
            let add = |p| {
                Ok(part(c.raw(), p)?
                    .iter()
                    .map(float)
                    .sum::<f64>()
                    .to_le_bytes())
            };
            pack("Float64", parts.map(add).collect::<Checked<_>>()?)
        }
    }
}

fn ids(cells: Vec<i64>) -> Checked<Value> {
    pack("Int64", cells.into_iter().map(i64::to_le_bytes).collect())
}

/// The position of each text in a sorted store, or -1 where it is missing.
fn find_text(texts: &Texts, wanted: &[Value]) -> Checked<Value> {
    let find = |v: &Value| -> Checked<i64> {
        let Value::String(s) = v else {
            return Err("expected a list of strings".into());
        };
        Ok(texts.find(s)?.map_or(-1, |i| i as i64))
    };
    ids(wanted.iter().map(find).collect::<Checked<_>>()?)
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
        ("rangeSums", [values, bounds]) => range_sums(values, bounds),
        ("packTexts", [Value::List(texts)]) => {
            let texts = texts
                .as_slice()
                .iter()
                .map(|v| match v {
                    Value::String(s) => Ok(s.to_string()),
                    _ => Err("expected a list of strings".to_string()),
                })
                .collect::<Checked<Vec<_>>>()?;
            let packed = pack_texts(&texts);
            Ok(record([
                ("heap", Value::Bytes(packed.heap.into())),
                ("starts", ids(packed.starts)?),
                ("prefixes", Value::Bytes(packed.prefixes.into())),
            ]))
        }
        ("textIndex", [Value::Bytes(heap), starts, Value::Bytes(table)]) => {
            let starts = ints(starts)?;
            let index = index_texts(&Texts::new(
                heap.as_slice(),
                starts.raw(),
                table.as_slice(),
            )?)?;
            let size = index.postings.len();
            let kind = "UInt8".parse().map_err(|_| "no byte type")?;
            let postings = Tensor::new(kind, vec![size], index.postings.into());
            Ok(record([
                ("grams", ids(index.grams)?),
                ("ends", ids(index.ends)?),
                (
                    "postings",
                    Value::Dense(postings.map_err(|e| e.to_string())?),
                ),
            ]))
        }
        (
            "searchTexts",
            [
                Value::Bytes(heap),
                starts,
                Value::Bytes(table),
                grams,
                ends,
                Value::Dense(postings),
                Value::String(mode),
                Value::String(p),
            ],
        ) => {
            let (starts, grams, ends) = (ints(starts)?, ints(grams)?, ints(ends)?);
            let texts = Texts::new(heap.as_slice(), starts.raw(), table.as_slice())?;
            let postings = postings.bytes();
            let index = (grams.raw(), ends.raw(), postings.as_slice());
            ids(search_texts(&texts, index, &Test::new(mode, p)?)?)
        }
        (
            "findText",
            [
                Value::Bytes(heap),
                starts,
                Value::Bytes(table),
                Value::List(wanted),
            ],
        ) => {
            let starts = ints(starts)?;
            find_text(
                &Texts::new(heap.as_slice(), starts.raw(), table.as_slice())?,
                wanted.as_slice(),
            )
        }
        (
            "matchTexts",
            [
                Value::Bytes(heap),
                starts,
                Value::Bytes(table),
                rows,
                Value::String(mode),
                Value::String(p),
            ],
        ) => {
            let (starts, rows) = (ints(starts)?, ints(rows)?);
            let texts = Texts::new(heap.as_slice(), starts.raw(), table.as_slice())?;
            room(rows.raw().len())?;
            ids(match_texts(&texts, rows.raw(), &Test::new(mode, p)?)?)
        }
        ("textsAt", [Value::Bytes(heap), starts, Value::Bytes(table), rows]) => {
            let (starts, rows) = (ints(starts)?, ints(rows)?);
            let texts = Texts::new(heap.as_slice(), starts.raw(), table.as_slice())?;
            room(rows.raw().len().saturating_mul(16))?;
            let read = |c: &[u8; 8]| {
                let i = usize::try_from(int(c)).map_err(|_| "negative text position")?;
                Ok(Value::String(texts.get(i)?.into_owned()))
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
        let packed = apply(
            "packTexts",
            &[list(&["I\u{1}a", "L\u{1}band\u{1}en", "S\u{1}banana"])],
        );
        let Value::Record(mut packed) = packed.unwrap() else {
            panic!()
        };
        let (heap, starts, table) = (
            packed.remove("heap").unwrap(),
            packed.remove("starts").unwrap(),
            packed.remove("prefixes").unwrap(),
        );
        let wanted = list(&["S\u{1}banana", "I\u{1}a", "S\u{1}ban"]);
        let found = apply(
            "findText",
            &[heap.clone(), starts.clone(), table.clone(), wanted],
        )
        .unwrap();
        assert_eq!(read(&found), [2, 0, -1]);
        let test = |mode: &str, pattern: &str| {
            let args = [
                heap.clone(),
                starts.clone(),
                table.clone(),
                dense(&[0, 1, 2]),
                Value::String(mode.into()),
                Value::String(pattern.into()),
            ];
            read(&apply("matchTexts", &args).unwrap())
        };
        assert_eq!(test("contains", "nan"), [-1, 0, 1]);
        assert_eq!(test("regex", "d$"), [-1, 1, 0]);
        assert_eq!(test("language", "en"), [-1, 1, 0]);
        assert_eq!(test("str:starts", "a"), [1, 0, 0]);
        let Value::List(back) = apply(
            "textsAt",
            &[heap.clone(), starts.clone(), table.clone(), dense(&[2, 0])],
        )
        .unwrap() else {
            panic!()
        };
        assert!(
            matches!(back.as_slice(), [Value::String(a), Value::String(b)] if *a == *"S\u{1}banana" && *b == *"I\u{1}a")
        );
        assert!(apply("textsAt", &[heap, starts, table, dense(&[3])]).is_err());
    }
}
