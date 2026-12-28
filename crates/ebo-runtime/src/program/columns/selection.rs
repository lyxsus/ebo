//! Stable compaction and explicit output-to-input routing.
use super::{Checked, Column, Value, column, gather, int, ints, pack, room};

/// Accept only Boolean Int64 masks. Callers resolve three-valued truth first.
pub(super) fn select(values: &Value, mask: &Value) -> Checked<Value> {
    let mask = ints(mask)?;
    let mask = mask.raw();
    let (data, dtype) = match column(values)? {
        Column::Ints(c) => (c, "Int64"),
        Column::Floats(c) => (c, "Float64"),
    };
    let cells = data.raw();
    if cells.len() != mask.len() {
        return Err("values and mask differ in length".into());
    }
    let mut count = 0;
    for (row, bit) in mask.iter().enumerate() {
        match int(bit) {
            0 => (),
            1 => count += 1,
            _ => return Err(format!("expected 0 or 1 in selection mask at row {row}")),
        }
    }
    room(count)?;
    let mut out = Vec::with_capacity(count);
    for (cell, bit) in cells.iter().zip(mask) {
        if int(bit) == 1 {
            out.push(*cell);
        }
    }
    pack(dtype, out)
}

/// Each output row requires a valid compact index. The caller supplies the
/// original length through the route and decides how to handle absent rows.
pub(super) fn restore(selection: &Value, positions: &Value) -> Checked<Value> {
    gather(selection, positions).ok_or("expected a numeric vector and Int64 positions")?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(xs: &[i64]) -> Value {
        pack("Int64", xs.iter().map(|x| x.to_le_bytes()).collect()).unwrap()
    }

    #[test]
    fn strict_masks_and_routes() {
        let x = ids(&[9]);
        let real = pack("Float64", vec![1.0_f64.to_le_bytes()]).unwrap();
        for mask in [ids(&[-1]), ids(&[2]), ids(&[]), real.clone()] {
            assert!(select(&x, &mask).is_err());
        }
        for route in [ids(&[-1]), ids(&[1]), ids(&[i64::MAX]), real] {
            assert!(restore(&x, &route).is_err());
        }
        let empty = select(&x, &ids(&[0])).unwrap();
        assert!(restore(&empty, &ids(&[0])).is_err());
        assert!(
            ints(&restore(&empty, &ids(&[])).unwrap())
                .unwrap()
                .raw()
                .is_empty()
        );
    }

    #[test]
    fn preserves_float_bits_through_compaction_and_repetition() {
        let nan = 0x7ff8_0000_0000_0042_u64.to_le_bytes();
        let zero = (-0.0_f64).to_le_bytes();
        let x = pack("Float64", vec![nan, [0; 8], zero]).unwrap();
        let kept = select(&x, &ids(&[1, 0, 1])).unwrap();
        let out = restore(&kept, &ids(&[1, 0, 1])).unwrap();
        let Column::Floats(data) = column(&out).unwrap() else {
            panic!("lost dtype")
        };
        assert_eq!(data.raw(), &[zero, nan, zero]);
    }
}
