//! Stable mean categorical loss over the last axis. Targets are discrete.
use super::{
    super::{
        Value,
        array::{Layout, Result},
        binary,
    },
    graph::Unary,
    operands, tracked,
};
use ebo_binary::Scalar;

fn targets(
    v: &Value,
    shape: &[usize],
    axis: Option<&crate::tensor::Axis>,
    out: &mut Vec<usize>,
) -> Result<()> {
    if let Value::Dense(t) = v {
        if axis.is_some() || t.shape() != shape || !t.dtype().integer() {
            return Err(
                "labels must match the batch shape and integer dtype of positional indices".into(),
            );
        }
        for i in 0..t.len() {
            let Scalar::Int(n) = t.get(i)? else {
                unreachable!()
            };
            out.push(usize::try_from(n).map_err(|_| "invalid class index")?);
        }
    } else if let Some((n, tail)) = shape.split_first() {
        let Value::List(items) = v else {
            return Err("labels must match the batch shape".into());
        };
        if items.len() != *n {
            return Err("labels must match the batch shape".into());
        }
        for item in items {
            targets(item, tail, axis, out)?
        }
    } else if let Some(a) = axis {
        let key = v.as_ground().ok_or("expected a class key")?;
        out.push(
            a.keys()
                .iter()
                .position(|k| k == &key)
                .ok_or("unknown class key")?,
        );
    } else {
        out.push(binary::integer(v)?)
    }
    Ok(())
}

pub(in crate::program) fn loss(xs: &[Value]) -> Result<Value> {
    let (t, p) = operands(&xs[..1])?;
    let x = t.read(&xs[0], p)?;
    let Layout { shape, axes, .. } = x.layout();
    let (&classes, batch) = shape
        .split_last()
        .ok_or("crossEntropy needs a class axis")?;
    if x.layout().len() == 0 {
        return Err("empty crossEntropy batch or class axis".into());
    }
    if axes[..batch.len()].iter().any(Option::is_some) {
        return Err("make the batch positional before matching ordered labels".into());
    }
    let mut indices = Vec::new();
    targets(&xs[1], batch, axes[batch.len()].as_deref(), &mut indices)?;
    if indices.iter().any(|&i| i >= classes) {
        return Err("class index out of bounds".into());
    }
    let z = x.shifted()?;
    let denom = z.unary(Unary::Exp)?.last_sum(false)?.unary(Unary::Log)?;
    let chosen = z.reindex(
        denom.layout(),
        indices
            .into_iter()
            .enumerate()
            .map(|(i, j)| i * classes + j)
            .collect(),
    )?;
    let result = denom.sub(&chosen)?.total(true)?;
    if tracked(xs) {
        Ok(Value::Tracked(Box::new(result)))
    } else {
        result.primal()
    }
}
