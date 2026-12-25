//! Arithmetic on integer tensors. A result keeps the element type of its
//! operands and has to fit it: nothing wraps around.
use super::Value;
use crate::exact::Op;
use ebo_binary::{DType, Scalar, Tensor};

type Checked<T> = Result<T, String>;

/// A dense tensor of signed or unsigned whole numbers.
pub(super) fn integers(v: &Value) -> Option<&Tensor> {
    let Value::Dense(t) = v else { return None };
    let name = t.dtype().to_string();
    (name.starts_with("Int") || name.starts_with("UInt")).then_some(&**t)
}

fn element(t: &Tensor, i: usize) -> Checked<i128> {
    match t.get(i).map_err(|e| e.to_string())? {
        Scalar::Int(n) => Ok(n),
        _ => Err("expected a whole number".into()),
    }
}

fn made(dtype: DType, shape: Vec<usize>, values: Vec<i128>) -> Checked<Value> {
    let bits = dtype.bits() as u32;
    let signed = !dtype.to_string().starts_with('U');
    let (low, high) = if signed {
        let half = 1_i128 << (bits - 1);
        (-half, half - 1)
    } else {
        (0, (1_i128 << bits) - 1)
    };
    if !bits.is_multiple_of(8) || bits > 64 {
        return Err(format!("no arithmetic on {dtype} tensors yet"));
    }
    let width = dtype.bits() as usize / 8;
    let mut bytes = Vec::with_capacity(values.len() * width);
    for v in values {
        if v < low || v > high {
            return Err(format!("{v} does not fit {dtype}"));
        }
        bytes.extend_from_slice(&v.to_le_bytes()[..width]);
    }
    Tensor::new(dtype, shape, bytes.into())
        .map(|t| Value::Dense(Box::new(t)))
        .map_err(|e| e.to_string())
}

/// `+`, `-` and `*` between integer tensors of one type and shape, or with a
/// whole number. `None` for operands this does not cover.
pub(super) fn arithmetic(op: &Op, args: &[Value]) -> Option<Checked<Value>> {
    let like = args.iter().find_map(integers)?;
    let fits = |v: &Value| match integers(v) {
        Some(t) => t.dtype() == like.dtype() && t.shape() == like.shape(),
        None => matches!(v, Value::Integer(_)),
    };
    if !matches!(op, Op::Add | Op::Sub | Op::Mul | Op::Neg | Op::Pos) || !args.iter().all(fits) {
        return None;
    }
    let read = |v: &Value, i| match v {
        Value::Integer(n) => Ok(i128::from(*n)),
        v => element(integers(v).ok_or("expected a tensor")?, i),
    };
    let run = || {
        let values = (0..like.len())
            .map(|i| {
                let a = read(&args[0], i)?;
                let b = args.get(1).map_or(Ok(0), |v| read(v, i))?;
                match op {
                    Op::Add => a.checked_add(b),
                    Op::Sub => a.checked_sub(b),
                    Op::Mul => a.checked_mul(b),
                    Op::Neg => a.checked_neg(),
                    _ => Some(a),
                }
                .ok_or_else(|| "integer overflow".to_string())
            })
            .collect::<Checked<_>>()?;
        made(like.dtype(), like.shape().to_vec(), values)
    };
    Some(run())
}

/// The exact sum of all elements.
pub(super) fn sum(t: &Tensor) -> Checked<Value> {
    let total = (0..t.len()).try_fold(0_i128, |a, i| {
        a.checked_add(element(t, i)?)
            .ok_or_else(|| "integer overflow".to_string())
    })?;
    i64::try_from(total)
        .map(Value::Integer)
        .map_err(|_| "the sum does not fit a whole number".into())
}

/// The first position of the largest element of a vector.
pub(super) fn argmax(t: &Tensor) -> Checked<Value> {
    if t.shape().len() != 1 || t.len() == 0 {
        return Err("argmax expects a vector".into());
    }
    let mut best = (0, element(t, 0)?);
    for i in 1..t.len() {
        let x = element(t, i)?;
        if x > best.1 {
            best = (i, x);
        }
    }
    Ok(Value::Integer(best.0 as i64))
}

/// Swap the two axes of a matrix.
pub(super) fn transpose(t: &Tensor) -> Checked<Value> {
    let &[rows, columns] = t.shape() else {
        return Err("transpose expects a matrix".into());
    };
    let values = (0..columns)
        .flat_map(|c| (0..rows).map(move |r| element(t, r * columns + c)))
        .collect::<Checked<_>>()?;
    made(t.dtype(), vec![columns, rows], values)
}
