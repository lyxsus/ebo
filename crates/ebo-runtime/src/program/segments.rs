//! Lazy packed-column views of repeated whole spans. A logical segment names
//! an exact range in one physical source column; graph membership/identity is
//! held by the caller, not this codec. Neither opening nor random lookup
//! expands the logical column.
use super::{Packed, Short, Value, packed::boundary};

type Checked<T> = Result<T, String>;

pub(super) struct Segments {
    count: usize,
    starts: Short,
    offsets: Short,
    source: Box<Packed>,
}

impl Segments {
    /// Cheap shape check for every query read; durable readers additionally
    /// call `validate_segments` once, checking all mapping boundaries.
    pub(super) fn read(value: &Value) -> Checked<Self> {
        let Value::Record(fields) = value else {
            return Err("expected shared column segments".into());
        };
        let bad = || "invalid shared column segment metadata".to_owned();
        let count = match fields.get("count") {
            Some(Value::Integer(n)) => usize::try_from(*n).map_err(|_| bad())?,
            _ => return Err(bad()),
        };
        let starts = Short::read(fields.get("starts").ok_or_else(bad)?)?;
        let offsets = Short::read(fields.get("offsets").ok_or_else(bad)?)?;
        let source = fields.get("source").ok_or_else(bad)?;
        // One hop, not arbitrary recursive pointers or cycles.
        if matches!(source, Value::Record(r) if r.contains_key("segments")) {
            return Err("nested shared columns are not supported".into());
        }
        let source = Box::new(Packed::read(source)?);
        let s = starts.view();
        let o = offsets.view();
        if o.len().checked_add(1) != Some(s.len())
            || s.get(0) != Some(0)
            || s.get(o.len()) != Some(count as u64)
            || (count == 0) != o.is_empty()
        {
            return Err(bad());
        }
        Ok(Self {
            count,
            starts,
            offsets,
            source,
        })
    }

    pub(super) fn len(&self) -> usize {
        self.count
    }

    // Packed's ordinary dictionary field is unused in the Segments variant.
    // Reuse an already mapped Short instead of allocating a dummy tensor.
    pub(super) fn spare_short(&self) -> Short {
        self.starts.clone()
    }

    fn range(&self, index: usize) -> Checked<(usize, usize, usize)> {
        let bad = || "shared column segment outside physical payload".to_owned();
        let start =
            usize::try_from(self.starts.view().get(index).ok_or_else(bad)?).map_err(|_| bad())?;
        let end = usize::try_from(self.starts.view().get(index + 1).ok_or_else(bad)?)
            .map_err(|_| bad())?;
        let offset =
            usize::try_from(self.offsets.view().get(index).ok_or_else(bad)?).map_err(|_| bad())?;
        if end <= start
            || end > self.count
            || offset
                .checked_add(end - start)
                .is_none_or(|end| end > self.source.len())
        {
            return Err(bad());
        }
        Ok((start, end, offset))
    }

    fn segment(&self, row: usize) -> Checked<(usize, usize, usize)> {
        if row >= self.count {
            return Err("row outside shared column".into());
        }
        let starts = self.starts.view();
        let index = boundary(0, starts.len(), |i| starts.at(i) <= row as u64)
            .checked_sub(1)
            .ok_or("a shared column is damaged")?;
        let (start, end, offset) = self.range(index)?;
        if row < start || row >= end {
            return Err("a shared column is damaged".into());
        }
        Ok((start, end, offset))
    }

    pub(super) fn at(&self, row: usize) -> Checked<i64> {
        let (start, _, offset) = self.segment(row)?;
        self.source.at_checked(offset + (row - start))
    }

    /// The caller establishes that the logical range is ascending (often an
    /// exact graph prefix). Binary search never visits unrequested payloads.
    pub(super) fn find(&self, x: i64, from: usize, to: usize) -> Checked<(usize, usize)> {
        if from > to || to > self.count {
            return Err("range outside shared column".into());
        }
        let search = |mut low: usize, mut high: usize, inclusive: bool| -> Checked<usize> {
            while low < high {
                let mid = low + (high - low) / 2;
                let value = self.at(mid)?;
                if value < x || inclusive && value == x {
                    low = mid + 1;
                } else {
                    high = mid;
                }
            }
            Ok(low)
        };
        // Most graph-bound searches lie wholly in one shared span. Reuse
        // the physical source's own lower/upper bound implementation.
        if from < to {
            let (start, end, offset) = self.segment(from)?;
            if to <= end {
                let (low, high) =
                    self.source
                        .find_checked(x, offset + (from - start), offset + (to - start))?;
                return Ok((low - offset + start, high - offset + start));
            }
        }
        let low = search(from, to, false)?;
        Ok((low, search(low, to, true)?))
    }

    pub(super) fn span(&self, mut from: usize, to: usize) -> Checked<Vec<[u8; 8]>> {
        if from > to || to > self.count {
            return Err("range outside shared column".into());
        }
        let mut rows = Vec::new();
        rows.try_reserve_exact(to - from)
            .map_err(|_| "shared column range exceeds memory")?;
        while from < to {
            let (start, end, offset) = self.segment(from)?;
            let stop = to.min(end);
            rows.extend(
                self.source
                    .span(offset + (from - start), offset + (stop - start))?,
            );
            from = stop;
        }
        Ok(rows)
    }

    pub(super) fn keys(&self) -> Checked<Vec<[u8; 8]>> {
        let mut result = Vec::new();
        // Sorted-column semantics match regular Packed::keys. Do not allocate
        // the entire logical column just to discover adjacent distinct keys.
        for i in 0..self.offsets.view().len() {
            let (start, end, offset) = self.range(i)?;
            let mut at = offset;
            while at < offset + (end - start) {
                let stop = at.saturating_add(4096).min(offset + (end - start));
                for x in self.source.span(at, stop)? {
                    if result.last() != Some(&x) {
                        result.push(x);
                    }
                }
                at = stop;
            }
        }
        Ok(result)
    }
}

/// A durable reader validates all segment ranges, without expanding any
/// repeated payload. Already validated immutable records have cheap reads.
pub fn validate_segments(value: &Value) -> Checked<()> {
    let Value::Record(fields) = value else {
        return Ok(());
    };
    let Some(seg) = fields.get("segments") else {
        return Ok(());
    };
    let column = Segments::read(seg)?;
    for i in 0..column.offsets.view().len() {
        column.range(i)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::program::packed::pack;
    use ebo_binary::Tensor;

    fn ints(rows: &[i64]) -> Value {
        let bytes: Vec<_> = rows.iter().flat_map(|x| x.to_le_bytes()).collect();
        Value::Dense(Box::new(
            Tensor::new("Int64".parse().unwrap(), vec![rows.len()], bytes.into()).unwrap(),
        ))
    }
    fn column(starts: &[i64], offsets: &[i64], source: Value) -> Value {
        let metadata = Value::Record(
            [
                ("count".into(), Value::Integer(*starts.last().unwrap())),
                ("starts".into(), ints(starts)),
                ("offsets".into(), ints(offsets)),
                ("source".into(), source),
            ]
            .into_iter()
            .collect(),
        );
        Value::Record([("segments".into(), metadata)].into_iter().collect())
    }

    #[test]
    fn resolves_only_the_requested_logical_ranges() {
        let source = pack(&[-2, 1, 1, 4, 10, 11]).unwrap();
        let value = column(&[0, 4, 6, 10], &[0, 4, 0], source);
        validate_segments(&value).unwrap();
        let packed = Packed::read(&value).unwrap();
        assert_eq!(packed.len(), 10);
        assert_eq!(packed.at_checked(7).unwrap(), 1);
        assert_eq!(packed.find_checked(1, 6, 10).unwrap(), (7, 9));
        assert_eq!(packed.find_checked(9, 4, 6).unwrap(), (4, 4));
        assert_eq!(
            packed
                .span(3, 9)
                .unwrap()
                .iter()
                .map(|x| i64::from_le_bytes(*x))
                .collect::<Vec<_>>(),
            vec![4, 10, 11, -2, 1, 1]
        );
        assert!(packed.span(0, 11).is_err());
        assert!(packed.at_checked(10).is_err());
        let sorted = column(&[0, 3, 5], &[0, 3], pack(&[1, 1, 2, 2, 4]).unwrap());
        let p = Packed::read(&sorted).unwrap();
        assert_eq!(p.find_checked(2, 0, 5).unwrap(), (2, 4));
        assert_eq!(
            p.keys()
                .unwrap()
                .iter()
                .map(|x| i64::from_le_bytes(*x))
                .collect::<Vec<_>>(),
            vec![1, 2, 4]
        );
    }

    #[test]
    fn malformed_and_nested_memberships_refuse() {
        let missing = column(&[0, 3, 4], &[0, 9], pack(&[1, 2, 3]).unwrap());
        assert!(validate_segments(&missing).is_err());
        assert!(Packed::read(&missing).unwrap().span(3, 4).is_err());
        let descending = column(&[0, 3, 2, 4], &[0, 0, 0], pack(&[1, 2, 3]).unwrap());
        assert!(validate_segments(&descending).is_err());
        let nested = column(&[0, 1], &[0], column(&[0, 1], &[0], pack(&[3]).unwrap()));
        assert!(Packed::read(&nested).is_err());
    }
}
