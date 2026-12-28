//! Typed names for the elementwise column kernels in the parent module.
//!
//! The module is intentionally kept separate from dispatch. `columns.rs`
//! remains the compatibility owner of `combine` until registration is merged.
use super::{Checked, Side, Value, combine};

/// Return an Int64 mask for values greater than or equal to `low`.
pub(super) fn ge(ids: &Value, low: &Value) -> Checked<Value> {
    combine(">=", &Side::new(ids)?, &Side::new(low)?)
}

/// Return an Int64 mask for values less than `high`.
pub(super) fn lt(ids: &Value, high: &Value) -> Checked<Value> {
    combine("<", &Side::new(ids)?, &Side::new(high)?)
}

/// Elementwise checked addition with scalar broadcasting.
pub(super) fn add(lhs: &Value, rhs: &Value) -> Checked<Value> {
    combine("+", &Side::new(lhs)?, &Side::new(rhs)?)
}

#[cfg(test)]
mod tests {
    use super::super::{Column, column, pack};
    use super::*;

    fn integers(xs: &[i64]) -> Value {
        pack("Int64", xs.iter().map(|x| x.to_le_bytes()).collect()).unwrap()
    }

    fn floats(xs: &[f64]) -> Value {
        pack("Float64", xs.iter().map(|x| x.to_le_bytes()).collect()).unwrap()
    }

    fn check(result: Checked<Value>, expected: Value) {
        match (
            column(&result.unwrap()).unwrap(),
            column(&expected).unwrap(),
        ) {
            (Column::Ints(a), Column::Ints(b)) | (Column::Floats(a), Column::Floats(b)) => {
                assert_eq!(a.raw(), b.raw())
            }
            _ => panic!("wrong column type"),
        }
    }

    #[test]
    fn exact_boundaries_and_checked_addition() {
        let x = integers(&[i64::MIN, i64::MIN + 1, i64::MAX - 1, i64::MAX]);
        check(ge(&x, &Value::Integer(i64::MAX)), integers(&[0, 0, 0, 1]));
        check(
            lt(&x, &Value::Integer(i64::MIN + 1)),
            integers(&[1, 0, 0, 0]),
        );
        check(add(&Value::Integer(0), &x), x.clone());
        for delta in [-1, 1] {
            assert_eq!(
                add(&x, &Value::Integer(delta)).err().as_deref(),
                Some("integer column overflow")
            );
        }
    }

    #[test]
    fn mixed_numbers_unordered_and_signed_zero() {
        let x = floats(&[f64::NAN, -0.0, 0.0, -1.5]);
        let zero = Value::Integer(0);
        check(ge(&x, &zero), integers(&[0, 1, 1, 0]));
        check(lt(&x, &zero), integers(&[0, 0, 0, 1]));
        check(ge(&zero, &x), integers(&[0, 1, 1, 1]));
        check(lt(&zero, &x), integers(&[0, 0, 0, 0]));
        check(add(&floats(&[-0.0]), &floats(&[-0.0])), floats(&[-0.0]));
        check(
            add(&integers(&[2, -1]), &floats(&[0.5, 1.5])),
            floats(&[2.5, 0.5]),
        );
    }

    #[test]
    fn exact_integer_comparison_and_mixed_float_rounding_at_two_to_53() {
        let base = 1_i64 << 53;
        let x = integers(&[base, base + 1, base + 2]);
        let next = Value::Integer(base + 1);
        check(ge(&x, &next), integers(&[0, 1, 1]));
        check(lt(&x, &next), integers(&[1, 0, 0]));
        // Mixed comparisons intentionally inherit combine's Float64 promotion.
        let rounded = floats(&[base as f64; 3]);
        check(ge(&rounded, &x), integers(&[1, 1, 0]));
        check(lt(&rounded, &x), integers(&[0, 0, 1]));
        check(
            add(&x, &floats(&[0.0; 3])),
            floats(&[base as f64, base as f64, (base + 2) as f64]),
        );
    }

    #[test]
    fn shape_contract() {
        for op in [ge, lt, add] {
            check(op(&integers(&[]), &Value::Integer(2)), integers(&[]));
            assert!(op(&integers(&[]), &integers(&[0])).is_err());
            assert!(op(&Value::Integer(0), &Value::Integer(1)).is_err());
        }
    }
}
