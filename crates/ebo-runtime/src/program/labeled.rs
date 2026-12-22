//! Logical axes, storage slots and numerical reduction order are independent.
//! An axis permutation only changes a view until a positional kernel asks
//! for bytes. The same checked routes serve reverse-mode pullbacks.
use super::{Engine, Env, Value, binary, calls::Args, neural::LIMIT, ordered, tensor};
use crate::{
    exact::{Atom, Op},
    tensor::{Axis, Float, Precision},
};
use ebo_binary::{Scalar, Tensor, elements};
use ebo_syntax::Node;
use std::rc::Rc;
type Result<T> = std::result::Result<T, String>;
pub type Axes = Vec<Option<Rc<Axis>>>;

#[derive(Clone)]
pub struct Labeled {
    data: Tensor,
    physical: Axes,
    axes: Axes,
}

pub(super) fn signature(name: &str) -> Option<(usize, &'static [&'static str])> {
    Some(match name {
        "positional" | "axesOf" => (1, &[]),
        "withAxes" | "reduceSum" => (2, &[]),
        "reorder" | "storageSlot" | "appendRows" => (3, &[]),
        _ => return None,
    })
}

fn axis(v: &Value) -> Result<Rc<Axis>> {
    let keys = match v {
        Value::Axis(a) => {
            a.keys().iter().try_for_each(ordered::stable)?;
            return Ok(a.clone());
        }
        Value::Rows(r) if r.columns.len() == 1 => r.keys.keys().map(|k| k[0].clone()).collect(),
        Value::Exact(Atom::Set(set)) => set.iter().cloned().collect(),
        Value::Fixed(f) => f.values.iter().cloned().collect(),
        Value::List(keys) => keys
            .iter()
            .map(|v| v.as_ground().ok_or("expected RDF axis keys"))
            .collect::<std::result::Result<Vec<_>, _>>()?,
        _ => return Err("expected a nonnegative extent, axis, key list or unary relation".into()),
    };
    keys.iter().try_for_each(ordered::stable)?;
    Axis::new("rdf", keys, "local")
        .map(Rc::new)
        .map_err(|e| e.message)
}

pub(super) fn dimensions(values: &[Value]) -> Result<(Vec<usize>, Axes)> {
    let mut dims = vec![];
    let mut axes = vec![];
    for v in values {
        if let Ok(n) = binary::integer(v) {
            dims.push(n);
            axes.push(None);
        } else {
            let a = axis(v)?;
            dims.push(a.keys().len());
            axes.push(Some(a));
        }
    }
    elements(&dims)?;
    Ok((dims, axes))
}
pub(super) fn wrap(t: Tensor, axes: Axes) -> Result<Value> {
    if t.shape().len() != axes.len()
        || axes
            .iter()
            .zip(t.shape())
            .any(|(a, n)| a.as_ref().is_some_and(|a| a.keys().len() != *n))
    {
        return Err("tensor axis extent mismatch".into());
    }
    if axes.iter().all(Option::is_none) {
        return Ok(Value::Dense(t));
    }
    Ok(Value::Labeled(Rc::new(Labeled {
        data: t,
        physical: axes.clone(),
        axes,
    })))
}
fn slot(a: &Axis, k: &Value) -> Result<usize> {
    let key = k.as_ground().ok_or("expected an RDF axis key")?;
    a.keys()
        .iter()
        .position(|x| x == &key)
        .ok_or_else(|| format!("missing axis key {}", key.text()))
}

pub(super) fn permutation(
    source: &Option<Rc<Axis>>,
    target: &Option<Rc<Axis>>,
) -> Result<Option<Vec<usize>>> {
    match (source, target) {
        (a, b) if a == b => Ok(None),
        (Some(a), Some(b)) => a.permutation(b).map(Some).map_err(|e| e.message),
        _ => Err("cannot silently align keyed and positional axes".into()),
    }
}

pub(super) fn canonical(axis: &Option<Rc<Axis>>) -> Result<Option<Rc<Axis>>> {
    axis.as_ref()
        .map(|a| {
            let mut keys = a.keys().to_vec();
            keys.sort();
            a.for_keys(keys).map(Rc::new).map_err(|e| e.message)
        })
        .transpose()
}

impl Labeled {
    pub fn axes(&self) -> &Axes {
        &self.axes
    }
    pub fn shape(&self) -> &[usize] {
        self.data.shape()
    }
    pub fn dtype(&self) -> ebo_binary::DType {
        self.data.dtype()
    }
    pub fn positional(&self) -> Result<Tensor> {
        self.aligned(&self.axes)
    }
    fn aligned(&self, tgt: &Axes) -> Result<Tensor> {
        if tgt.len() != self.axes.len() {
            return Err("axis rank mismatch".into());
        }
        let mut data = self.data.clone();
        for (i, (s, t)) in self.physical.iter().zip(tgt).enumerate() {
            if let Some(ids) = permutation(s, t)? {
                data = data.gather(i, &ids)?
            }
        }
        Ok(data)
    }
    fn reorder(&self, i: usize, a: Rc<Axis>) -> Result<Self> {
        let mut view = self.clone();
        let old = view.axes.get_mut(i).ok_or("axis out of bounds")?;
        let target = Some(a);
        permutation(old, &target)?;
        *old = target;
        Ok(view)
    }
    fn storage_slot(&self, i: usize, k: &Value) -> Result<usize> {
        let axis = self.physical.get(i).ok_or("axis out of bounds")?;
        if let Some(a) = axis {
            return slot(a, k);
        }
        let j = binary::integer(k)?;
        if j >= self.shape()[i] {
            return Err("index out of bounds".into());
        }
        Ok(j)
    }
    pub(super) fn index(&self, k: &Value) -> Result<Value> {
        let i = self.storage_slot(0, k)?;
        let t = self.data.prefix(&[i])?;
        if t.shape().is_empty() {
            return binary::extract(&t, 0);
        }
        let out = Self {
            data: t,
            physical: self.physical[1..].to_vec(),
            axes: self.axes[1..].to_vec(),
        };
        if out.axes.iter().all(Option::is_none) {
            return Ok(Value::Dense(out.data));
        }
        Ok(Value::Labeled(Rc::new(out)))
    }
    fn append(&self, rows: &Tensor, keys: Rc<Axis>) -> Result<Value> {
        let Some(Some(old)) = self.physical.first() else {
            return Err("appendRows requires a keyed first axis".into());
        };
        if old.space() != keys.space()
            || old.snapshot() != keys.snapshot()
            || rows.shape().first() != Some(&keys.keys().len())
            || rows.shape()[1..] != self.shape()[1..]
        {
            return Err("appended keys or row shape do not match".into());
        }
        // New rows follow the current logical column order. Reindex them once
        // to the existing physical columns before extending the storage.
        let mut rows = rows.clone();
        for i in 1..self.axes.len() {
            if let Some(order) = permutation(&self.axes[i], &self.physical[i])? {
                rows = rows.gather(i, &order)?
            }
        }
        let mut physical = old.keys().to_vec();
        physical.extend_from_slice(keys.keys());
        let next = old.for_keys(physical).map_err(|e| e.message)?;
        keys.permutation(&old.for_keys(keys.keys().to_vec()).map_err(|e| e.message)?)
            .map_err(|e| e.message)?;
        let mut out = self.clone();
        out.physical[0] = Some(Rc::new(next));
        out.axes[0] = canonical(&out.physical[0])?;
        out.data = Tensor::concat(&[&self.data, &rows])?;
        Ok(Value::Labeled(Rc::new(out)))
    }
    pub fn axis_values(&self) -> Value {
        Value::List(
            self.axes
                .iter()
                .zip(self.shape())
                .map(|(a, n)| match a {
                    Some(a) => Value::Axis(a.clone()),
                    None => Value::Integer(*n as i64),
                })
                .collect(),
        )
    }
}

pub(super) fn contract(
    value: &Value,
    dtype: ebo_binary::DType,
    dims: Vec<usize>,
    axes: Axes,
) -> Result<Value> {
    if let Value::Labeled(x) = value {
        if x.dtype() != dtype || x.shape() != dims {
            return Err("keyed tensor contract mismatch".into());
        }
        if axes.iter().all(Option::is_none) {
            return Ok(value.clone());
        }
        let mut out = (**x).clone();
        for (i, a) in axes.iter().enumerate() {
            if a.is_some() {
                permutation(&x.axes[i], a)?;
                out.axes[i] = a.clone()
            }
        }
        return Ok(Value::Labeled(out.into()));
    }
    let t = binary::tensor(dtype, Some(dims), value)?;
    wrap(t, axes)
}

pub(super) fn precision(t: &Tensor) -> Result<Precision> {
    match (t.dtype().float(), t.dtype().bits()) {
        (true, 32) => Ok(Precision::Float32),
        (true, 64) => Ok(Precision::Float64),
        _ => Err("expected a Float32 or Float64 tensor".into()),
    }
}
pub(super) fn read(t: &Tensor, i: usize) -> Result<f64> {
    match t.get(i)? {
        Scalar::Float(x) if x.is_finite() => Ok(x),
        _ => Err("expected finite floating elements".into()),
    }
}

pub(super) fn reduction(v: &Value, policy: &str) -> Result<Value> {
    let aligned;
    let t = match v {
        Value::Dense(t) => t,
        Value::Labeled(x) => {
            let ordered = x.axes.iter().map(canonical).collect::<Result<Axes>>()?;
            aligned = x.aligned(&ordered)?;
            &aligned
        }
        _ => return Err("reduceSum needs a floating tensor".into()),
    };
    let p = precision(t)?;
    let value = match policy {
        "left" | "wide" => {
            let mut sum = 0.;
            for i in 0..t.len() {
                sum += read(t, i)?;
                if policy == "left" {
                    sum = p.round(sum)
                }
            }
            sum
        }
        "pairwise" => {
            fn tree(t: &Tensor, l: usize, r: usize, p: Precision) -> Result<f64> {
                if l == r {
                    return Ok(0.);
                }
                if r - l == 1 {
                    return read(t, l);
                }
                let m = l + (r - l) / 2;
                Ok(p.round(tree(t, l, m, p)? + tree(t, m, r, p)?))
            }
            tree(t, 0, t.len(), p)?
        }
        _ => return Err("reduction policy must be left, pairwise or wide".into()),
    };
    Float::new(p, value)
        .map(Value::Float)
        .map_err(|e| e.message)
}

pub(super) fn product_axes(a: &Axes, b: &Axes) -> Result<(Axes, Axes, Axes)> {
    if a.len() != 2 || b.len() != 2 {
        return Err("keyed @ requires rank-two tensors".into());
    }
    let inner = canonical(&a[1])?;
    permutation(&b[0], &inner)?;
    Ok((
        vec![a[0].clone(), inner.clone()],
        vec![inner, b[1].clone()],
        vec![a[0].clone(), b[1].clone()],
    ))
}
pub(super) fn arithmetic(op: &Op, args: &[Value]) -> Result<Value> {
    let x = args
        .iter()
        .find_map(|v| {
            if let Value::Labeled(x) = v {
                Some(x)
            } else {
                None
            }
        })
        .ok_or("missing labeled operand")?;
    let p = precision(&x.data)?;
    let mut axes = x.axes.clone();
    let t = if *op == Op::Dot {
        let [Value::Labeled(a), Value::Labeled(b)] = args else {
            return Err("label both operands before keyed contraction".into());
        };
        if a.dtype() != b.dtype() {
            return Err("contraction dtype mismatch".into());
        }
        let (left, right, result) = product_axes(&a.axes, &b.axes)?;
        axes = result;
        let a = a.aligned(&left)?;
        let b = b.aligned(&right)?;
        let (m, k, n) = (a.shape()[0], a.shape()[1], b.shape()[1]);
        if k != b.shape()[0]
            || m.saturating_mul(n) > LIMIT
            || m.saturating_mul(n).saturating_mul(k) > 1 << 27
        {
            return Err("contraction shape or work budget exceeded".into());
        }
        let mut rows = Vec::with_capacity(m * n);
        for i in 0..m {
            for j in 0..n {
                let mut acc = 0.;
                for r in 0..k {
                    acc = p.round(acc + p.round(read(&a, i * k + r)? * read(&b, r * n + j)?));
                }
                rows.push(Scalar::Float(acc));
            }
        }
        Tensor::from_values(x.dtype(), vec![m, n], &rows)?
    } else {
        let inputs = args
            .iter()
            .map(|v| match v {
                Value::Labeled(y) if y.shape() == x.shape() && y.dtype() == x.dtype() => {
                    Ok((Some(y.aligned(&axes)?), 0.))
                }
                _ => tensor::cast(v, p)
                    .map(|f| (None, f.value()))
                    .map_err(|_| "expected matching keyed tensors or scalars".to_string()),
            })
            .collect::<Result<Vec<_>>>()?;
        let size = x.data.len();
        if size > LIMIT {
            return Err("keyed arithmetic exceeds tensor budget".into());
        }
        let values = (0..size)
            .map(|i| {
                let get = |j: usize| match &inputs[j] {
                    (Some(t), _) => read(t, i),
                    (None, s) => Ok(*s),
                };
                let a = get(0)?;
                let b = if inputs.len() > 1 { get(1)? } else { 0. };
                let y = match op {
                    Op::Add => a + b,
                    Op::Sub => a - b,
                    Op::Mul => a * b,
                    Op::Div => a / b,
                    Op::Neg => -a,
                    Op::Pos => a,
                    _ => return Err("unsupported keyed arithmetic".into()),
                };
                Ok(Scalar::Float(y))
            })
            .collect::<Result<Vec<_>>>()?;
        Tensor::from_values(x.dtype(), x.shape().to_vec(), &values)?
    };
    for i in 0..t.len() {
        read(&t, i)?;
    }
    wrap(t, axes)
}

fn apply(name: &str, xs: &[Value]) -> Result<Value> {
    match (name, xs) {
        ("withAxes", [Value::Dense(t), Value::List(xs)]) => {
            let (shape, axes) = dimensions(xs)?;
            if t.shape() != shape {
                return Err("tensor axis extent mismatch".into());
            }
            wrap(t.clone(), axes)
        }
        ("axesOf", [Value::Labeled(x)]) => Ok(x.axis_values()),
        ("axesOf", [Value::Dense(t)]) => Ok(Value::List(
            t.shape()
                .iter()
                .map(|x| Value::Integer(*x as i64))
                .collect(),
        )),
        ("positional", [Value::Labeled(x)]) => x.positional().map(Value::Dense),
        ("positional", [x @ Value::Dense(_)]) => Ok(x.clone()),
        ("reorder", [Value::Labeled(x), i, a]) => x
            .reorder(binary::integer(i)?, axis(a)?)
            .map(|y| Value::Labeled(y.into())),
        ("storageSlot", [Value::Labeled(x), i, k]) => x
            .storage_slot(binary::integer(i)?, k)
            .map(|s| Value::Integer(s as i64)),
        ("appendRows", [Value::Labeled(x), keys, Value::Dense(rows)]) => {
            x.append(rows, axis(keys)?)
        }
        ("reduceSum", [x, Value::String(policy)]) => reduction(x, policy),
        _ => Err(format!("invalid arguments to {name}")),
    }
}

impl Engine<'_> {
    pub(super) fn labeled_builtin(
        &mut self,
        env: &Env,
        node: &Node,
        name: &str,
        args: &Args,
    ) -> ebo_modules::Result<Value> {
        let xs = args
            .positional
            .iter()
            .map(|n| self.eval(env, n))
            .collect::<ebo_modules::Result<Vec<_>>>()?;
        apply(name, &xs).map_err(|e| self.error(env, node, "O003", e))
    }
}
