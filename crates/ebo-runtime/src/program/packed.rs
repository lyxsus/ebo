//! Int64 columns in fewer bytes that can still be read at any row.
//!
//! Every distinct value has a code, and codes rise with the values. A code
//! below `split` stands for `base + code`. The others index `values`, which
//! lists what lies far from the rest, such as the numbers in a column of
//! dictionary identifiers. A column then has either `cells`, the code of each
//! row in one, two, four or eight bytes, or `starts`, the first row of each
//! code, when its rows are sorted and that is smaller.
use super::{Value, binary::integer};
use ebo_binary::{BlockAccess, BlockBytes, BlockPolicy, Bytes, Tensor};
use rayon::prelude::*;

type Checked<T> = std::result::Result<T, String>;
const PARALLEL: usize = 1 << 15;
/// Values this far above the lowest one are listed.
const FAR: u64 = 1 << 32;
/// `split` when no value is listed.
const ALL: i64 = -1;

/// Whole numbers of one, two or four bytes without a sign, or Int64.
#[derive(Clone)]
pub struct Short {
    bytes: Bytes,
    width: usize,
}
impl Short {
    pub fn of(t: &Tensor) -> Checked<Self> {
        let width = match t.dtype().to_string().as_str() {
            "UInt8" => 1,
            "UInt16" => 2,
            "UInt32" => 4,
            "Int64" => 8,
            other => return Err(format!("expected whole numbers, found {other}")),
        };
        if t.shape().len() != 1 {
            return Err("expected a vector".into());
        }
        Ok(Self {
            bytes: t.bytes(),
            width,
        })
    }
    pub fn read(v: &Value) -> Checked<Self> {
        match v {
            Value::Dense(t) => Self::of(t),
            _ => Err("expected a vector of whole numbers".into()),
        }
    }
    pub fn view(&self) -> View<'_> {
        let bytes = self.bytes.as_slice();
        match self.width {
            1 => View::One(bytes),
            2 => View::Two(bytes.as_chunks().0),
            4 => View::Four(bytes.as_chunks().0),
            _ => View::Eight(bytes.as_chunks().0),
        }
    }
    /// Store numbers that are at most `highest` in the fewest bytes.
    pub fn pack(highest: u64, cells: impl IndexedParallelIterator<Item = u64>) -> Checked<Tensor> {
        fn made<const N: usize>(
            dtype: &str,
            cells: impl IndexedParallelIterator<Item = [u8; N]>,
        ) -> Checked<Tensor> {
            let cells: Vec<[u8; N]> = cells.collect();
            let n = cells.len();
            Tensor::new(dtype.parse()?, vec![n], cells.into_flattened().into())
        }
        match width(highest) {
            1 => made("UInt8", cells.map(|x| [x as u8])),
            2 => made("UInt16", cells.map(|x| (x as u16).to_le_bytes())),
            4 => made("UInt32", cells.map(|x| (x as u32).to_le_bytes())),
            _ => made("Int64", cells.map(u64::to_le_bytes)),
        }
    }
}
fn width(highest: u64) -> usize {
    match highest {
        ..0x100 => 1,
        0x100..0x1_0000 => 2,
        0x1_0000..0x1_0000_0000 => 4,
        _ => 8,
    }
}

#[derive(Clone, Copy)]
pub enum View<'a> {
    One(&'a [u8]),
    Two(&'a [[u8; 2]]),
    Four(&'a [[u8; 4]]),
    Eight(&'a [[u8; 8]]),
}
impl View<'_> {
    pub fn len(&self) -> usize {
        match self {
            Self::One(c) => c.len(),
            Self::Two(c) => c.len(),
            Self::Four(c) => c.len(),
            Self::Eight(c) => c.len(),
        }
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    pub fn at(&self, i: usize) -> u64 {
        match self {
            Self::One(c) => c[i].into(),
            Self::Two(c) => u16::from_le_bytes(c[i]).into(),
            Self::Four(c) => u32::from_le_bytes(c[i]).into(),
            Self::Eight(c) => u64::from_le_bytes(c[i]),
        }
    }
    // Dispatch once per probe so the binary search reads a fixed-width slice.
    fn code_range(&self, from: usize, to: usize, low: u64, high: u64) -> (usize, usize) {
        fn search<T>(cells: &[T], low: u64, high: u64, read: impl Fn(&T) -> u64) -> (usize, usize) {
            let start = cells.partition_point(|v| read(v) < low);
            let tail = &cells[start..];
            if low == high || tail.first().is_none_or(|v| read(v) >= high) {
                return (start, start);
            }
            // Search only the untested part of the last doubling interval.
            let mut known = 1;
            let mut reach = 1;
            while reach < tail.len() && read(&tail[reach]) < high {
                known = reach + 1;
                reach *= 2;
            }
            let rest = &tail[known..reach.min(tail.len())];
            (
                start,
                start + known + rest.partition_point(|v| read(v) < high),
            )
        }
        let (a, b) = match self {
            Self::One(c) => search(&c[from..to], low, high, |v| u64::from(*v)),
            Self::Two(c) => search(&c[from..to], low, high, |v| u16::from_le_bytes(*v).into()),
            Self::Four(c) => search(&c[from..to], low, high, |v| u32::from_le_bytes(*v).into()),
            Self::Eight(c) => search(&c[from..to], low, high, |v| u64::from_le_bytes(*v)),
        };
        (from + a, from + b)
    }
    pub fn get(&self, i: usize) -> Option<u64> {
        (i < self.len()).then(|| self.at(i))
    }
}

/// The first position from `low` up to `high` where `below` stops holding.
pub fn boundary(mut low: usize, mut high: usize, below: impl Fn(usize) -> bool) -> usize {
    while low < high {
        let mid = low + (high - low) / 2;
        if below(mid) {
            low = mid + 1;
        } else {
            high = mid;
        }
    }
    low
}

/// A test-only prototype for a borrowed, ordered view with a forward cursor.
/// Reads are infallible because this prototype borrows an in-memory slice.
/// A future packed-storage adapter must surface decode errors explicitly.
#[cfg(test)]
pub(super) mod ordered_cursor {
    use super::boundary;
    use std::cmp::Ordering;

    /// A borrowed, ordered view with an explicit forward cursor.
    /// Implementations own no rows and values must be nondecreasing. `read_at`
    /// returns `None` outside `0..len()` and `Some` for every in-range row.
    pub trait OrderedCursor<T: Copy + Ord> {
        fn len(&self) -> usize;
        fn position(&self) -> usize;
        fn read_at(&self, index: usize) -> Option<T>;
        fn set_position(&mut self, index: usize);
        fn is_empty(&self) -> bool {
            self.position() >= self.len()
        }
        fn peek(&self) -> Option<T> {
            self.read_at(self.position())
        }
        fn advance(&mut self, count: usize) {
            self.set_position(self.position().saturating_add(count).min(self.len()));
        }
        /// Seek to the first value greater than or equal to `target`.
        fn seek(&mut self, target: T) {
            let at = boundary(self.position(), self.len(), |i| {
                self.read_at(i).is_some_and(|value| value < target)
            });
            self.set_position(at);
        }
        /// Fill at most the caller-provided buffer, advancing by the number read.
        fn read_batch(&mut self, out: &mut [T]) -> usize {
            let start = self.position();
            let count = out.len().min(self.len().saturating_sub(start));
            for (offset, slot) in out[..count].iter_mut().enumerate() {
                *slot = self.read_at(start + offset).expect("cursor range checked");
            }
            self.advance(count);
            count
        }
    }

    /// Ordered cursor over a borrowed slice. The slice remains owned by its caller.
    pub struct SliceCursor<'a, T> {
        values: &'a [T],
        at: usize,
    }
    impl<'a, T: Copy + Ord> SliceCursor<'a, T> {
        pub fn new(values: &'a [T]) -> Self {
            Self { values, at: 0 }
        }
    }
    impl<T: Copy + Ord> OrderedCursor<T> for SliceCursor<'_, T> {
        fn len(&self) -> usize {
            self.values.len()
        }
        fn position(&self) -> usize {
            self.at
        }
        fn read_at(&self, index: usize) -> Option<T> {
            self.values.get(index).copied()
        }
        fn set_position(&mut self, index: usize) {
            self.at = index.min(self.values.len());
        }
    }

    /// Stream a sorted multiset merge, preserving every input occurrence.
    /// Cancellation is observed at each emitted value.
    pub fn merge<T: Copy + Ord, A: OrderedCursor<T>, B: OrderedCursor<T>>(
        a: &mut A,
        b: &mut B,
        mut emit: impl FnMut(T) -> bool,
    ) {
        while let (Some(x), Some(y)) = (a.peek(), b.peek()) {
            if x <= y {
                a.advance(1);
                if !emit(x) {
                    return;
                }
            } else {
                b.advance(1);
                if !emit(y) {
                    return;
                }
            }
        }
        while let Some(value) = a.peek() {
            a.advance(1);
            if !emit(value) {
                return;
            }
        }
        while let Some(value) = b.peek() {
            b.advance(1);
            if !emit(value) {
                return;
            }
        }
    }

    /// Stream sorted multiset intersection with minimum duplicate multiplicity.
    /// Cancellation is observed when a match is emitted. Finding a match can scan
    /// disjoint input prefixes first, and no callback occurs when there is no match.
    pub fn intersect<T: Copy + Ord, A: OrderedCursor<T>, B: OrderedCursor<T>>(
        a: &mut A,
        b: &mut B,
        mut emit: impl FnMut(T) -> bool,
    ) {
        while let (Some(x), Some(y)) = (a.peek(), b.peek()) {
            match x.cmp(&y) {
                Ordering::Less => a.advance(1),
                Ordering::Greater => b.advance(1),
                Ordering::Equal => {
                    a.advance(1);
                    b.advance(1);
                    if !emit(x) {
                        break;
                    }
                }
            }
        }
    }

    /// Stream sorted multiset difference, subtracting counts from `b` from `a`.
    /// Cancellation is observed when an unmatched left value is emitted.
    pub fn difference<T: Copy + Ord, A: OrderedCursor<T>, B: OrderedCursor<T>>(
        a: &mut A,
        b: &mut B,
        mut emit: impl FnMut(T) -> bool,
    ) {
        while let Some(x) = a.peek() {
            match b.peek() {
                Some(y) if y < x => b.advance(1),
                Some(y) if y == x => {
                    a.advance(1);
                    b.advance(1);
                }
                _ => {
                    a.advance(1);
                    if !emit(x) {
                        break;
                    }
                }
            }
        }
    }

    /// Reduce adjacent equal values and emit each key with its multiplicity.
    /// Cancellation is observed after the current group has been scanned.
    pub fn reduce_groups<T: Copy + Ord, C: OrderedCursor<T>>(
        cursor: &mut C,
        mut emit: impl FnMut(T, usize) -> bool,
    ) {
        while let Some(key) = cursor.peek() {
            let mut count = 0;
            while cursor.peek().is_some_and(|value| value == key) {
                cursor.advance(1);
                count += 1;
            }
            if !emit(key, count) {
                break;
            }
        }
    }
}

struct BlockCells(BlockBytes);
impl BlockCells {
    fn read(v: &Value, count: usize) -> Checked<Self> {
        let Value::Dense(t) = v else {
            return Err("expected compressed packed cells".into());
        };
        let bytes = BlockBytes::read(t.bytes())?;
        if bytes.len() / bytes.width() != count {
            return Err("compressed packed column size mismatch".into());
        }
        Ok(Self(bytes))
    }
    fn width(&self) -> usize {
        self.0.width()
    }
    fn read_value(bytes: &[u8]) -> u64 {
        let mut n = [0; 8];
        n[..bytes.len()].copy_from_slice(bytes);
        u64::from_le_bytes(n)
    }
    fn at(&self, row: usize) -> Checked<u64> {
        let w = self.width();
        let at = row.checked_mul(w).ok_or("packed offset overflow")?;
        Ok(Self::read_value(
            self.0.range_as(at..at + w, BlockAccess::Point)?.as_slice(),
        ))
    }
    fn lower(&self, from: usize, to: usize, x: u64) -> Checked<usize> {
        if from >= to {
            return Ok(from);
        }
        let rows = self.0.block_bytes() / self.width();
        let first = from / rows;
        let last = (to - 1) / rows;
        // All complete page starts after the first lie in this sorted subrange.
        // The preceding page contains the earliest row >= x, if any.
        let page = boundary(first + 1, last + 1, |i| {
            self.0.first(i).is_some_and(|v| v < x)
        }) - 1;
        let low = from.max(page * rows);
        let high = to.min((page + 1) * rows);
        let w = self.width();
        let bytes = self.0.range_as(low * w..high * w, BlockAccess::Point)?;
        Ok(low
            + boundary(0, high - low, |i| {
                Self::read_value(&bytes.as_slice()[i * w..(i + 1) * w]) < x
            }))
    }
    fn span(
        &self,
        from: usize,
        to: usize,
        map: impl Fn(u64) -> Checked<i64>,
    ) -> Checked<Vec<[u8; 8]>> {
        let w = self.width();
        let bytes = self.0.range_as(from * w..to * w, BlockAccess::Scan)?;
        bytes
            .as_slice()
            .chunks_exact(w)
            .map(|b| Ok(map(Self::read_value(b))?.to_le_bytes()))
            .collect()
    }
}
enum By {
    Cells(Short),
    Starts(Short),
    Blocks(BlockCells),
    Segments(Box<super::segments::Segments>),
}
/// A packed column, or a plain vector of whole numbers read the same way.
pub struct Packed {
    count: usize,
    base: i64,
    split: u64,
    values: Short,
    by: By,
    plain: bool,
}

/// A forward reader over a packed column. Each batch decodes only the rows
/// supplied by its caller, and compressed block errors are returned to it.
pub struct PackedCursor<'a> {
    column: &'a Packed,
    at: usize,
}
impl PackedCursor<'_> {
    pub fn len(&self) -> usize {
        self.column.len()
    }
    pub fn position(&self) -> usize {
        self.at
    }
    pub fn is_empty(&self) -> bool {
        self.at >= self.len()
    }
    pub fn advance(&mut self, count: usize) {
        self.at = self.at.saturating_add(count).min(self.len());
    }
    /// Seek to the first row whose value is at least `target`.
    pub fn seek(&mut self, target: i64) -> Checked<usize> {
        // The plain Int64 representation stores signed cells directly. Its
        // unsigned code order differs from signed value order around zero.
        let (mut low, mut high) = (self.at, self.len());
        while low < high {
            let mid = low + (high - low) / 2;
            if self.column.at_checked(mid)? < target {
                low = mid + 1;
            } else {
                high = mid;
            }
        }
        self.at = low;
        Ok(self.at)
    }
    /// Decode no more than `out.len()` rows and advance past those rows.
    pub fn read_batch(&mut self, out: &mut [i64]) -> Checked<usize> {
        let count = out.len().min(self.len().saturating_sub(self.at));
        for (dst, cell) in out[..count]
            .iter_mut()
            .zip(self.column.span(self.at, self.at + count)?.iter())
        {
            *dst = i64::from_le_bytes(*cell);
        }
        self.at += count;
        Ok(count)
    }
}
impl Packed {
    pub fn read(v: &Value) -> Checked<Self> {
        let Value::Record(r) = v else {
            let cells = Short::read(v)?;
            return Ok(Self {
                count: cells.view().len(),
                base: 0,
                split: u64::MAX,
                values: cells.clone(),
                by: By::Cells(cells),
                plain: true,
            });
        };
        let bad = || "expected a packed column".to_string();
        if let Some(value) = r.get("segments") {
            let segments = super::segments::Segments::read(value)?;
            let dummy = segments.spare_short();
            return Ok(Self {
                count: segments.len(),
                base: 0,
                split: u64::MAX,
                values: dummy,
                by: By::Segments(Box::new(segments)),
                plain: false,
            });
        }
        let number = |name: &str| match r.get(name) {
            Some(Value::Integer(n)) => Ok(*n),
            _ => Err(bad()),
        };
        let count = usize::try_from(number("count")?).map_err(|_| bad())?;
        let split = number("split")?;
        let values = Short::read(r.get("values").ok_or_else(bad)?)?;
        let split = if split == ALL { u64::MAX } else { split as u64 };
        let by = if let Some(cells) = r.get("cellsBlocks") {
            if r.contains_key("cells") || r.contains_key("starts") {
                return Err(bad());
            }
            By::Blocks(BlockCells::read(cells, count)?)
        } else if let Some(cells) = r.get("cells") {
            let cells = Short::read(cells)?;
            if cells.view().len() != count {
                return Err(bad());
            }
            By::Cells(cells)
        } else {
            let starts = Short::read(r.get("starts").ok_or_else(bad)?)?;
            let view = starts.view();
            let codes = split.checked_add(values.view().len() as u64);
            if codes.and_then(|n| n.checked_add(1)) != Some(view.len() as u64)
                || view.at(view.len() - 1) != count as u64
            {
                return Err(bad());
            }
            By::Starts(starts)
        };
        Ok(Self {
            count,
            base: number("base")?,
            split,
            values,
            by,
            plain: false,
        })
    }
    pub fn len(&self) -> usize {
        self.count
    }
    pub fn is_empty(&self) -> bool {
        self.count == 0
    }
    pub fn cursor(&self) -> PackedCursor<'_> {
        PackedCursor {
            column: self,
            at: 0,
        }
    }
    fn value(&self, code: u64) -> i64 {
        if self.plain || self.split == u64::MAX {
            return self.base.wrapping_add(code as i64);
        }
        if code < self.split {
            self.base.wrapping_add(code as i64)
        } else {
            // A damaged code reads as no value.
            self.values
                .view()
                .get((code - self.split) as usize)
                .map_or(-1, |x| x as i64)
        }
    }
    /// The codes at or above a value and past it. Both are the same when the
    /// value has no code.
    fn codes(&self, x: i64) -> (u64, u64) {
        if x < self.base {
            return (0, 0);
        }
        let near = x.wrapping_sub(self.base) as u64;
        if near < self.split {
            return (near, near + 1);
        }
        let values = self.values.view();
        let k = boundary(0, values.len(), |i| (values.at(i) as i64) < x);
        let code = self.split + k as u64;
        let there = values.get(k).is_some_and(|y| y as i64 == x);
        (code, code + u64::from(there))
    }
    fn value_checked(&self, code: u64) -> Checked<i64> {
        if self.plain || self.split == u64::MAX {
            return Ok(self.base.wrapping_add(code as i64));
        }
        if code < self.split {
            Ok(self.base.wrapping_add(code as i64))
        } else {
            self.values
                .view()
                .get((code - self.split) as usize)
                .map(|x| x as i64)
                .ok_or_else(|| "damaged packed column code".into())
        }
    }
    pub fn at_checked(&self, row: usize) -> Checked<i64> {
        if row >= self.count {
            return Err("row outside the column".into());
        }
        if let By::Segments(s) = &self.by {
            return s.at(row);
        }
        let code = match &self.by {
            By::Cells(c) => c.view().at(row),
            By::Starts(s) => {
                let s = s.view();
                boundary(0, s.len(), |i| s.at(i) <= row as u64).saturating_sub(1) as u64
            }
            By::Blocks(c) => c.at(row)?,
            By::Segments(_) => unreachable!(),
        };
        self.value_checked(code)
    }
    /// Legacy infallible accessor is retained for existing raw callers.
    /// New storage readers must use the checked version.
    pub fn at(&self, row: usize) -> i64 {
        self.at_checked(row).unwrap_or(-1)
    }
    /// Where a value sits between two rows whose part is sorted.
    pub fn find_checked(&self, x: i64, from: usize, to: usize) -> Checked<(usize, usize)> {
        if from > to || to > self.count {
            return Err("range outside the column".into());
        }
        if let By::Segments(s) = &self.by {
            return s.find(x, from, to);
        }
        if self.plain {
            let By::Cells(cells) = &self.by else {
                unreachable!()
            };
            let cells = cells.view();
            let low = boundary(from, to, |i| (cells.at(i) as i64) < x);
            let high = boundary(low, to, |i| (cells.at(i) as i64) <= x);
            return Ok((low, high));
        }
        if self.split == u64::MAX {
            let mut low = from;
            let mut high = to;
            while low < high {
                let mid = low + (high - low) / 2;
                if self.at_checked(mid)? < x {
                    low = mid + 1;
                } else {
                    high = mid;
                }
            }
            let start = low;
            high = to;
            while low < high {
                let mid = low + (high - low) / 2;
                if self.at_checked(mid)? <= x {
                    low = mid + 1;
                } else {
                    high = mid;
                }
            }
            return Ok((start, low));
        }
        let (low, high) = self.codes(x);
        Ok(match &self.by {
            By::Starts(s) => {
                let s = s.view();
                let row = |code: u64| (s.at(code as usize) as usize).clamp(from, to);
                (row(low), row(high))
            }
            By::Cells(c) => c.view().code_range(from, to, low, high),
            By::Blocks(c) => {
                let start = c.lower(from, to, low)?;
                let end = c.lower(start, to, high)?;
                (start, end)
            }
            By::Segments(_) => unreachable!(),
        })
    }
    pub fn find(&self, x: i64, from: usize, to: usize) -> Option<(usize, usize)> {
        self.find_checked(x, from, to).ok()
    }
    /// The values of some neighbouring rows.
    pub fn span(&self, from: usize, to: usize) -> Checked<Vec<[u8; 8]>> {
        if from > to || to > self.count {
            return Err("range outside the column".into());
        }
        Ok(match &self.by {
            // Telling the widths apart once, not per row, halves the time.
            By::Cells(c) => match c.view() {
                View::One(c) => self.decoded(&c[from..to], |x| u64::from(*x)),
                View::Two(c) => self.decoded(&c[from..to], |x| u16::from_le_bytes(*x).into()),
                View::Four(c) => self.decoded(&c[from..to], |x| u32::from_le_bytes(*x).into()),
                View::Eight(c) => self.decoded(&c[from..to], |x| u64::from_le_bytes(*x)),
            },
            By::Starts(s) => {
                let s = s.view();
                let mut out = Vec::with_capacity(to - from);
                let mut code = boundary(0, s.len(), |i| s.at(i) <= from as u64).saturating_sub(1);
                while out.len() < to - from {
                    let end = s.get(code + 1).ok_or("a packed column is damaged")?;
                    let end = (end as usize).min(to);
                    let size = (end.saturating_sub(from)).max(out.len());
                    out.resize(size, self.value(code as u64).to_le_bytes());
                    code += 1;
                }
                out
            }
            By::Blocks(c) => return c.span(from, to, |code| self.value_checked(code)),
            By::Segments(s) => return s.span(from, to),
        })
    }
    fn decoded<T: Sync>(&self, cells: &[T], code: impl Fn(&T) -> u64 + Sync) -> Vec<[u8; 8]> {
        let read = |x: &T| self.value(code(x)).to_le_bytes();
        if cells.len() < PARALLEL {
            cells.iter().map(read).collect()
        } else {
            cells.par_iter().map(read).collect()
        }
    }
    /// Stream adjacent distinct values from a sorted column using a bounded
    /// decode window. `keep_going` is checked before the first decode and
    /// after every window, including while a duplicate group spans windows.
    /// Returns `false` when cancelled and `true` after exhausting the column.
    pub fn for_each_key_bounded(
        &self,
        batch_size: usize,
        mut keep_going: impl FnMut() -> bool,
        mut emit: impl FnMut(i64) -> bool,
    ) -> Checked<bool> {
        if batch_size == 0 {
            return Err("packed key batch size must be positive".into());
        }
        if !keep_going() {
            return Ok(false);
        }
        if let By::Starts(starts) = &self.by {
            let starts = starts.view();
            for code in 0..starts.len().saturating_sub(1) {
                if !keep_going() {
                    return Ok(false);
                }
                if starts.at(code) < starts.at(code + 1) {
                    if !emit(self.value(code as u64)) || !keep_going() {
                        return Ok(false);
                    }
                }
            }
            return Ok(true);
        }
        let mut cursor = self.cursor();
        let mut batch = Vec::new();
        let capacity = batch_size.min(self.len());
        batch
            .try_reserve_exact(capacity)
            .map_err(|_| "packed key batch allocation failed".to_string())?;
        batch.resize(capacity, 0);
        let mut prior = None;
        loop {
            let count = cursor.read_batch(&mut batch)?;
            for &value in &batch[..count] {
                if prior != Some(value) {
                    prior = Some(value);
                    if !emit(value) {
                        return Ok(false);
                    }
                }
            }
            if !keep_going() {
                return Ok(false);
            }
            if count == 0 {
                return Ok(true);
            }
        }
    }
    /// The values of a sorted column, collected through the bounded consumer.
    pub fn keys(&self) -> Checked<Vec<[u8; 8]>> {
        // Segments already stream their source windows and keep boundary keys
        // across segments; retain that specialized path.
        if let By::Segments(segments) = &self.by {
            return segments.keys();
        }
        let mut out = Vec::new();
        self.for_each_key_bounded(
            4096,
            || true,
            |key| {
                out.push(key.to_le_bytes());
                true
            },
        )?;
        Ok(out)
    }
}

/// Which codes a column uses, counted no further than two bytes can tell apart.
fn distinct(cells: &[i64], base: i64, codes: u64) -> Option<Vec<i64>> {
    let mut seen = std::collections::HashSet::new();
    let mut last = None;
    // A window of the lowest values answers most rows without hashing.
    let window = codes.min(16 * cells.len() as u64).min(1 << 20);
    let mut near = vec![false; window as usize];
    let mut count = 0;
    for x in cells {
        if last == Some(*x) {
            continue;
        }
        last = Some(*x);
        let fresh = match near.get_mut(x.wrapping_sub(base) as u64 as usize) {
            Some(slot) => !std::mem::replace(slot, true),
            None => seen.insert(*x),
        };
        count += usize::from(fresh);
        if count > 1 << 16 {
            return None;
        }
    }
    let mut out: Vec<i64> = near
        .iter()
        .enumerate()
        .filter(|(_, used)| **used)
        .map(|(i, _)| base.wrapping_add(i as i64))
        .chain(seen)
        .collect();
    out.sort_unstable();
    Some(out)
}

/// Pack a column in the smallest of the layouts described above.
pub fn pack(cells: &[i64]) -> Checked<Value> {
    let n = cells.len();
    let record = |base: i64, split: i64, values: &[i64], name: &str, codes: Tensor| {
        let values = Short::pack(u64::MAX, values.par_iter().map(|x| *x as u64))?;
        Ok(Value::Record(
            [
                ("count", Value::Integer(n as i64)),
                ("base", Value::Integer(base)),
                ("split", Value::Integer(split)),
                ("values", Value::Dense(Box::new(values))),
                (name, Value::Dense(Box::new(codes))),
            ]
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v))
            .collect(),
        ))
    };
    let Some(base) = cells.par_iter().copied().min() else {
        let starts = Short::pack(0, [0u64].into_par_iter())?;
        return record(0, 0, &[], "starts", starts);
    };
    let offset = |x: i64| x.wrapping_sub(base) as u64;
    let mut far: Vec<i64> = cells
        .par_iter()
        .copied()
        .filter(|x| offset(*x) >= FAR)
        .collect();
    far.par_sort_unstable();
    far.dedup();
    let near = cells
        .par_iter()
        .map(|x| offset(*x))
        .filter(|x| *x < FAR)
        .max()
        .unwrap_or(0)
        + 1;
    let rising = cells.par_windows(2).all(|w| w[0] <= w[1]);
    let runs = 1 + if rising {
        cells.par_windows(2).filter(|w| w[0] != w[1]).count()
    } else {
        n
    };
    let codes = near + far.len() as u64;
    let few = if codes > 256 {
        distinct(cells, base, codes)
    } else {
        None
    };
    // The bytes each layout needs.
    let listed = 8 * far.len() as u64;
    let row = width(n as u64) as u64;
    let rows = n as u64;
    let sizes = [
        8 * rows,
        width(codes - 1) as u64 * rows + listed,
        few.as_ref().map_or(u64::MAX, |v| {
            (width(v.len() as u64 - 1) * n + 8 * v.len()) as u64
        }),
        if rising {
            row * (codes + 1) + listed
        } else {
            u64::MAX
        },
        if rising {
            (row + 8) * runs as u64 + row
        } else {
            u64::MAX
        },
    ];
    let best = (0..sizes.len())
        .rev()
        .min_by_key(|i| sizes[*i])
        .unwrap_or(0);
    let coded = |split: u64, values: &[i64]| {
        let place = |x: &i64| match offset(*x) {
            near if near < split => near,
            _ => split + values.partition_point(|y| y < x) as u64,
        };
        Short::pack(split + values.len() as u64 - 1, cells.par_iter().map(place))
    };
    let first_rows = |codes: usize, code: &(dyn Fn(i64) -> usize + Sync)| {
        let mut starts = vec![0u64; codes + 1];
        let mut next = 0;
        for (i, x) in cells.iter().enumerate() {
            if i > 0 && cells[i - 1] == *x {
                continue;
            }
            let k = code(*x);
            starts[next..=k].fill(i as u64);
            next = k + 1;
        }
        starts[next..].fill(rows);
        Short::pack(rows, starts.into_par_iter())
    };
    match best {
        0 => record(
            base,
            ALL,
            &[],
            "cells",
            Short::pack(u64::MAX, cells.par_iter().map(|x| offset(*x)))?,
        ),
        1 => record(base, near as i64, &far, "cells", coded(near, &far)?),
        2 => {
            let values = few.unwrap_or_default();
            record(base, 0, &values, "cells", coded(0, &values)?)
        }
        3 => {
            let place = |x: i64| match offset(x) {
                k if k < near => k as usize,
                _ => near as usize + far.partition_point(|y| *y < x),
            };
            let starts = first_rows(codes as usize, &place)?;
            record(base, near as i64, &far, "starts", starts)
        }
        _ => {
            let mut values = cells.to_vec();
            values.dedup();
            let place = |x: i64| values.partition_point(|y| *y < x);
            let starts = first_rows(values.len(), &place)?;
            record(base, 0, &values, "starts", starts)
        }
    }
}

/// Compress the packed random-access code column while keeping its value
/// dictionary and run starts directly readable. The logical count/base/split
/// and every dictionary identifier are unchanged.
pub fn compress_packed(value: &Value, policy: BlockPolicy) -> Checked<Value> {
    let Value::Record(fields) = value else {
        return Ok(value.clone());
    };
    let Some(Value::Dense(t)) = fields.get("cells") else {
        return Ok(value.clone());
    };
    if fields.contains_key("cellsBlocks") {
        return Err("ambiguous compressed column".into());
    }
    let width = match t.dtype().to_string().as_str() {
        "UInt8" => 1,
        "UInt16" => 2,
        "UInt32" => 4,
        "Int64" => 8,
        _ => return Err("invalid packed code dtype".into()),
    };
    let Some(encoded) = BlockBytes::encode(t.bytes().as_slice(), width, policy)? else {
        return Ok(value.clone());
    };
    let mut out = fields.clone();
    out.remove("cells");
    out.insert(
        "cellsBlocks".into(),
        Value::Dense(Box::new(Tensor::new(
            "UInt8".parse()?,
            vec![encoded.len()],
            encoded,
        )?)),
    );
    Ok(Value::Record(out))
}

/// Several columns read as one, each continuing where the one before it ends.
pub struct Parts<T> {
    pub parts: Vec<T>,
    /// The first row of each part, and the end.
    pub from: Vec<usize>,
}
impl<T> Parts<T> {
    pub fn new(parts: Vec<T>, len: impl Fn(&T) -> usize) -> Self {
        let mut from = vec![0];
        for p in &parts {
            from.push(from[from.len() - 1] + len(p));
        }
        Self { parts, from }
    }
    pub fn len(&self) -> usize {
        self.from[self.parts.len()]
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    /// The part that holds a row, and the row within it.
    pub fn part(&self, row: usize) -> Option<(usize, usize)> {
        if row >= self.len() {
            return None;
        }
        let k = if row < self.from[1] {
            0
        } else {
            self.from.partition_point(|f| *f <= row) - 1
        };
        Some((k, row - self.from[k]))
    }
    /// The same for an identifier that may be negative.
    pub fn find(&self, row: i64) -> Option<(usize, usize)> {
        self.part(usize::try_from(row).ok()?)
    }
}

/// The cells at some rows of a column kept in parts, or `other` outside it.
pub fn read_at(parts: &[Value], rows: &[[u8; 8]], other: i64) -> Checked<Vec<[u8; 8]>> {
    let parts = parts
        .iter()
        .map(Packed::read)
        .collect::<Checked<Vec<_>>>()?;
    let parts = Parts::new(parts, Packed::len);
    let read = |row: &[u8; 8]| -> Checked<[u8; 8]> {
        let n = match parts.find(i64::from_le_bytes(*row)) {
            Some((k, i)) => parts.parts[k].at_checked(i)?,
            None => other,
        };
        Ok(n.to_le_bytes())
    };
    if rows.len() < PARALLEL {
        rows.iter().map(read).collect()
    } else {
        rows.par_iter().map(read).collect()
    }
}

pub fn read_span(column: &Value, low: &Value, high: &Value) -> Checked<Vec<[u8; 8]>> {
    Packed::read(column)?.span(integer(low)?, integer(high)?)
}

#[cfg(test)]
mod tests {
    use super::ordered_cursor::{
        OrderedCursor, SliceCursor, difference, intersect, merge, reduce_groups,
    };
    use super::*;

    fn plain(cells: Vec<[u8; 8]>) -> Vec<i64> {
        cells.into_iter().map(i64::from_le_bytes).collect()
    }
    fn bytes(v: &Value) -> usize {
        let Value::Record(r) = v else { panic!() };
        ["values", "cells", "starts"]
            .iter()
            .filter_map(|n| r.get(n))
            .map(|v| match v {
                Value::Dense(t) => t.byte_len(),
                _ => 0,
            })
            .sum()
    }

    #[test]
    fn packed_columns_read_like_plain_ones() {
        let mut x = 5u64;
        let mut next = |below: u64| {
            x = x
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695);
            (x >> 20) % below
        };
        let inline = 1i64 << 60;
        let columns: Vec<(Vec<i64>, usize)> = vec![
            (vec![], 1),
            (vec![-1; 5000], 8),
            ((0..5000).map(|_| next(200) as i64 - 1).collect(), 5000),
            (
                (0..5000).map(|_| 7_000_000 * next(200) as i64).collect(),
                6600,
            ),
            ((0..5000).map(|_| next(60_000) as i64).collect(), 10_000),
            ((0..5000).map(|_| next(1 << 31) as i64).collect(), 20_000),
            // Dictionary identifiers and a few numbers.
            (
                (0..5000)
                    .map(|i| {
                        if i % 3 == 0 {
                            inline - next(40) as i64
                        } else {
                            next(200_000) as i64
                        }
                    })
                    .collect(),
                20_320,
            ),
            (
                (0..5000).map(|_| (next(1 << 40) as i64) << 22).collect(),
                40_000,
            ),
            (vec![i64::MIN, 0, i64::MAX, -5], 32),
        ];
        for (cells, most) in columns {
            for sorted in [false, true] {
                let mut cells = cells.clone();
                if sorted {
                    cells.sort_unstable();
                }
                let packed = pack(&cells).unwrap();
                assert!(bytes(&packed) <= most, "{} > {most}", bytes(&packed));
                let read = Packed::read(&packed).unwrap();
                let n = cells.len();
                assert_eq!(plain(read.span(0, n).unwrap()), cells);
                assert_eq!(plain(read.span(n / 3, n / 2).unwrap()), cells[n / 3..n / 2]);
                for i in (0..n).step_by(17) {
                    assert_eq!(read.at(i), cells[i]);
                }
                if !sorted {
                    continue;
                }
                let mut keys = cells.clone();
                keys.dedup();
                assert_eq!(plain(read.keys().unwrap()), keys);
                let part = &cells[n / 4..n - n / 4];
                for x in keys
                    .iter()
                    .flat_map(|k| [k.saturating_sub(1), *k, k.saturating_add(1)])
                {
                    let low = n / 4 + part.partition_point(|y| *y < x);
                    let high = n / 4 + part.partition_point(|y| *y <= x);
                    let found = read.find(x, n / 4, n - n / 4).unwrap();
                    assert_eq!(found.1 - found.0, high - low);
                    if low < high {
                        assert_eq!(found, (low, high));
                    }
                }
            }
        }
    }

    #[test]
    fn parts_read_as_one_column() {
        let parts = [
            pack(&[5, 6, 7]).unwrap(),
            pack(&[]).unwrap(),
            pack(&[-3, 1 << 60]).unwrap(),
        ];
        let rows: Vec<[u8; 8]> = [4i64, 0, -1, 3, 5, 2]
            .iter()
            .map(|r| r.to_le_bytes())
            .collect();
        assert_eq!(
            plain(read_at(&parts, &rows, 9).unwrap()),
            [1 << 60, 5, 9, -3, 9, 7]
        );
    }
    #[test]
    fn compressed_packed_cells_seek_across_blocks() {
        let cells: Vec<i64> = (0..65536).map(|i| (i % 8192 / 8) as i64 - 20).collect();
        let packed = pack(&cells).unwrap();
        for codec in [ebo_binary::BlockCodec::Lz4, ebo_binary::BlockCodec::Zstd] {
            let policy = BlockPolicy {
                codec,
                block_bytes: 4096,
                min_bytes: 0,
            };
            let coded = compress_packed(&packed, policy).unwrap();
            let Value::Record(r) = &coded else { panic!() };
            assert!(r.contains_key("cellsBlocks"));
            let actual = Packed::read(&coded).unwrap();
            assert_eq!(
                actual.span(2039, 2057).unwrap(),
                cells[2039..2057]
                    .iter()
                    .map(|x| x.to_le_bytes())
                    .collect::<Vec<_>>()
            );
            for i in (0..cells.len()).step_by(97) {
                assert_eq!(actual.at_checked(i).unwrap(), cells[i]);
            }
            // Every range is sorted but a page may start outside the range.
            for (from, to) in [
                (0, 8192),
                (123, 8123),
                (8193, 16381),
                (2047, 2049),
                (4000, 8000),
            ] {
                let slice = &cells[from..to];
                for x in [-21, -20, 0, 235, 236, 490, 511, 730, 1003, 1004] {
                    let low = from + slice.partition_point(|v| *v < x);
                    let high = from + slice.partition_point(|v| *v <= x);
                    let found = actual.find_checked(x, from, to).unwrap();
                    assert_eq!(found.1 - found.0, high - low);
                    if low < high {
                        assert_eq!(found, (low, high));
                    }
                }
            }
        }
    }

    #[test]
    fn ordered_cursor_batches_are_bounded_and_equivalent() {
        for mut values in [
            Vec::new(),
            vec![7i64],
            (0..4117).map(|x| x as i64 / 3).collect(),
        ] {
            values.sort_unstable();
            for batch_size in [64, 256, 1024, 4096, 16384] {
                let mut cursor = SliceCursor::new(&values);
                cursor.seek(7);
                assert_eq!(cursor.peek(), values.iter().copied().find(|x| *x >= 7));
                cursor.set_position(0);
                let mut batch = vec![0; batch_size];
                let mut copied = Vec::new();
                loop {
                    let count = cursor.read_batch(&mut batch);
                    assert!(count <= batch_size);
                    copied.extend_from_slice(&batch[..count]);
                    if count < batch_size {
                        break;
                    }
                }
                assert_eq!(copied, values);
                assert_eq!(cursor.position(), values.len());
                assert_eq!(cursor.read_batch(&mut batch), 0);
                assert!(cursor.is_empty());
                assert_eq!(cursor.read_at(values.len()), None);
            }
        }
    }

    #[test]
    fn ordered_multiset_operations_preserve_counts_and_cursor_scope_drop() {
        let left = [1, 1, 1, 2, 4, 4, 8];
        let right = [1, 1, 3, 4, 4, 4, 8, 8];
        let (mut a, mut b) = (SliceCursor::new(&left), SliceCursor::new(&right));
        let mut both = Vec::new();
        intersect(&mut a, &mut b, |x| {
            both.push(x);
            true
        });
        assert_eq!(both, [1, 1, 4, 4, 8]);
        let (mut a, mut b) = (SliceCursor::new(&left), SliceCursor::new(&right));
        let mut union = Vec::new();
        merge(&mut a, &mut b, |x| {
            union.push(x);
            true
        });
        assert_eq!(union, [1, 1, 1, 1, 1, 2, 3, 4, 4, 4, 4, 4, 8, 8, 8]);
        let (mut a, mut b) = (SliceCursor::new(&left), SliceCursor::new(&right));
        let mut only = Vec::new();
        difference(&mut a, &mut b, |x| {
            only.push(x);
            true
        });
        assert_eq!(only, [1, 2]);
        let mut groups = SliceCursor::new(&left);
        let mut reduced = Vec::new();
        reduce_groups(&mut groups, |key, count| {
            reduced.push((key, count));
            true
        });
        assert_eq!(reduced, [(1, 3), (2, 1), (4, 2), (8, 1)]);
        let (mut a, mut b) = (SliceCursor::new(&left), SliceCursor::new(&right));
        let mut seen = Vec::new();
        intersect(&mut a, &mut b, |x| {
            seen.push(x);
            false
        });
        assert_eq!(seen, [1]);
        assert_eq!(a.peek(), Some(1));
        assert_eq!(b.peek(), Some(1));

        use std::cell::Cell;
        use std::rc::Rc;
        struct Tracked<'a> {
            inner: SliceCursor<'a, i32>,
            drops: Rc<Cell<usize>>,
        }
        impl OrderedCursor<i32> for Tracked<'_> {
            fn len(&self) -> usize {
                self.inner.len()
            }
            fn position(&self) -> usize {
                self.inner.position()
            }
            fn read_at(&self, index: usize) -> Option<i32> {
                self.inner.read_at(index)
            }
            fn set_position(&mut self, index: usize) {
                self.inner.set_position(index);
            }
        }
        impl Drop for Tracked<'_> {
            fn drop(&mut self) {
                self.drops.set(self.drops.get() + 1);
            }
        }
        let released = Rc::new(Cell::new(0));
        {
            let values = [1, 2, 3];
            let mut cursor = Tracked {
                inner: SliceCursor::new(&values),
                drops: released.clone(),
            };
            reduce_groups(&mut cursor, |_, _| false);
        }
        assert_eq!(released.get(), 1);
    }
}

#[cfg(test)]
mod code_range_tests {
    use super::View;
    #[test]
    fn clipped_runs_and_missing_codes() {
        let data = [1u8, 1, 3, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 8, 9];
        let two = data.map(|v| u16::from(v).to_le_bytes());
        let four = data.map(|v| u32::from(v).to_le_bytes());
        let eight = data.map(|v| u64::from(v).to_le_bytes());
        for view in [
            View::One(&data),
            View::Two(&two),
            View::Four(&four),
            View::Eight(&eight),
        ] {
            for from in 0..=data.len() {
                for to in from..=data.len() {
                    let below = |x| {
                        from + data[from..to]
                            .iter()
                            .take_while(|&&v| u64::from(v) < x)
                            .count()
                    };
                    for low in 0..=10 {
                        for high in [low, low + 1] {
                            assert_eq!(
                                view.code_range(from, to, low, high),
                                (below(low), below(high))
                            );
                        }
                    }
                }
            }
        }
    }
}
