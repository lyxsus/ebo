//! Logical axes, storage slots and numerical reduction order are independent.
//! An axis permutation only changes a view until a positional kernel asks
//! for bytes. The same checked routes serve reverse-mode pullbacks.
use super::{Engine, Env, Value, binary, calls::Args, ordered};
use crate::{
    exact::Atom,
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
    pub(super) features: Option<Rc<super::features::Cells>>,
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

pub(super) fn axis(v: &Value) -> Result<Rc<Axis>> {
    let keys = match v {
        Value::Traversal(path) => return path.axis(),
        Value::Axis(a) => {
            a.keys().iter().try_for_each(ordered::stable)?;
            return Ok(a.clone());
        }
        Value::Rows(r) if r.columns.len() == 1 => r.keys.keys().map(|k| k[0].clone()).collect(),
        Value::Exact(atom) if let Atom::Set(set) = &**atom => set.iter().cloned().collect(),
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
        return Ok(Value::Dense(Box::new(t)));
    }
    Ok(Value::Labeled(Rc::new(Labeled {
        data: t,
        features: None,
        physical: axes.clone(),
        axes,
    })))
}
pub(super) fn slot(a: &Axis, k: &Value) -> Result<usize> {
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
    /// Borrow the physical row layout for bounded slicing before permutation.
    pub(super) fn storage(&self) -> (&Tensor, &Axes) {
        (&self.data, &self.physical)
    }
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
            features: None,
            physical: self.physical[1..].to_vec(),
            axes: self.axes[1..].to_vec(),
        };
        if out.axes.iter().all(Option::is_none) {
            return Ok(Value::Dense(Box::new(out.data)));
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
        out.features = None;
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
    if let Value::Tracked(x) = value {
        let mut target = x.layout();
        let name = match target.p {
            Precision::Float32 => "Float32",
            Precision::Float64 => "Float64",
        };
        if target.shape != dims || name != dtype.to_string() {
            return Err("derivative tensor contract mismatch".into());
        }
        for (i, a) in axes.into_iter().enumerate() {
            if a.is_some() {
                permutation(&target.axes[i], &a)?;
                target.axes[i] = a
            }
        }
        return x.align(&target).map(|v| Value::Tracked(Box::new(v)));
    }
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
        // Sixteen-bit floats are stored narrow and computed as Float32.
        (true, 16 | 32) => Ok(Precision::Float32),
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

/// A sum in binary64 over several running totals, which the compiler can
/// keep in vector registers. Its terms are not added from left to right.
fn unordered_sum(t: &Tensor, p: Precision) -> Result<f64> {
    fn add<const N: usize>(cells: &[[u8; N]], f: impl Fn([u8; N]) -> f64) -> f64 {
        let (blocks, rest) = cells.as_chunks::<8>();
        let mut totals = [0.; 8];
        for block in blocks {
            for (total, &c) in totals.iter_mut().zip(block) {
                *total += f(c)
            }
        }
        let tail: f64 = rest.iter().map(|&c| f(c)).sum();
        totals.iter().sum::<f64>() + tail
    }
    let bytes = t.bytes();
    let bytes = bytes.as_slice();
    let sum = match (p, t.dtype().bits()) {
        (Precision::Float32, 32) => add(bytes.as_chunks().0, |c| f32::from_le_bytes(c).into()),
        (Precision::Float64, 64) => add(bytes.as_chunks().0, f64::from_le_bytes),
        _ => {
            let mut sum = 0.;
            for i in 0..t.len() {
                sum += read(t, i)?;
            }
            sum
        }
    };
    Ok(p.round(sum))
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
        "left" | "wide" if super::dense::fast_math_enabled() => unordered_sum(t, p)?,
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

fn apply(name: &str, xs: &[Value]) -> Result<Value> {
    match (name, xs) {
        ("withAxes", [Value::Dense(t), Value::List(xs)]) => {
            let (shape, axes) = dimensions(xs)?;
            if t.shape() != shape {
                return Err("tensor axis extent mismatch".into());
            }
            wrap(*t.clone(), axes)
        }
        ("axesOf", [Value::Mapped(a, _)]) => Ok(Value::List(vec![Value::Axis(a.clone())].into())),
        ("axesOf", [Value::Cells(x)]) => Ok(x.axis_values()),
        ("axesOf", [Value::Labeled(x)]) => Ok(x.axis_values()),
        ("axesOf", [Value::Dense(t)]) => Ok(Value::List(
            t.shape()
                .iter()
                .map(|x| Value::Integer(*x as i64))
                .collect(),
        )),
        ("positional", [Value::Labeled(x)]) => x.positional().map(|v| Value::Dense(Box::new(v))),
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
        if super::ad::tracked(&xs) {
            return super::ad::apply(name, &xs).map_err(|e| self.error(env, node, "N003", e));
        }
        apply(name, &xs).map_err(|e| self.error(env, node, "O003", e))
    }
}
