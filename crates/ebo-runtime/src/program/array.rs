//! Checked real arrays used by numerical kernels. A route is a gather;
//! multiple output coordinates can depend on the same input coordinate.
use super::{
    Value,
    dense::{Matrix, product},
    fuse,
    labeled::{self, Axes},
    tensor,
};
use crate::{
    exact::Op,
    tensor::{Float, Precision},
};
use ebo_binary::{Tensor, elements};
use std::rc::Rc;
pub(super) type Result<T> = std::result::Result<T, String>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Layout {
    pub shape: Vec<usize>,
    pub axes: Axes,
    pub p: Precision,
}

impl Layout {
    pub fn new(shape: Vec<usize>, axes: Axes, p: Precision) -> Result<Self> {
        if shape.len() != axes.len()
            || shape.len() > 64
            || axes
                .iter()
                .zip(&shape)
                .any(|(a, d)| a.as_ref().is_some_and(|a| a.keys().len() != *d))
        {
            return Err("invalid tensor axes or rank".into());
        }
        if elements(&shape)? > super::tensor_cells()
            || shape.iter().any(|&d| d > super::tensor_cells())
        {
            return Err("numerical element budget exceeded".into());
        }
        Ok(Self { shape, axes, p })
    }
    pub fn plain(shape: Vec<usize>, p: Precision) -> Result<Self> {
        Self::new(shape.clone(), vec![None; shape.len()], p)
    }
    pub fn len(&self) -> usize {
        elements(&self.shape).unwrap()
    }
    pub fn rank(&self) -> usize {
        self.shape.len()
    }
    fn prepend(&self, n: usize) -> Self {
        let mut out = self.clone();
        out.shape.splice(..0, std::iter::repeat_n(1, n));
        out.axes.splice(..0, std::iter::repeat_n(None, n));
        out
    }
    pub fn broadcast(&self, rhs: &Self) -> Result<Self> {
        if self.p != rhs.p {
            return Err("floating dtype mismatch".into());
        }
        let rank = self.rank().max(rhs.rank());
        let mut a = self.prepend(rank - self.rank());
        let b = rhs.prepend(rank - rhs.rank());
        for i in 0..rank {
            let (x, y) = (a.shape[i], b.shape[i]);
            if x == 1 && a.axes[i].is_none() {
                a.shape[i] = y;
                a.axes[i] = b.axes[i].clone();
            } else if y != 1 || b.axes[i].is_some() {
                if x != y {
                    return Err("incompatible broadcast dimensions".into());
                }
                labeled::permutation(&b.axes[i], &a.axes[i])?;
            }
        }
        Self::new(a.shape, a.axes, a.p)
    }
    /// Unlike arithmetic broadcasting, a seed or parameter update
    /// cannot acquire a new axis, even at extent one.
    pub fn check_identity_axes(&self, target: &Self) -> Result<()> {
        if self.axes.len() != target.axes.len()
            || self
                .axes
                .iter()
                .zip(&target.axes)
                .any(|(a, b)| a.is_some() != b.is_some())
        {
            return Err("cannot silently align keyed and positional axes".into());
        }
        Ok(())
    }
    pub fn route(&self, to: &Self) -> Result<Vec<usize>> {
        if self.rank() > to.rank() || self.p != to.p {
            return Err("incompatible layout".into());
        }
        let src = self.prepend(to.rank() - self.rank());
        let mut maps = vec![];
        for (i, &n) in src.shape.iter().enumerate() {
            maps.push(if n == 1 && src.axes[i].is_none() {
                None
            } else if n != to.shape[i] {
                return Err("incompatible broadcast dimensions".into());
            } else {
                labeled::permutation(&src.axes[i], &to.axes[i])?
            });
        }
        let mut stride = src.len();
        let mut ids = vec![0];
        for (i, &d) in to.shape.iter().enumerate() {
            let n = src.shape[i];
            stride /= n.max(1);
            let step = |k: usize| match &maps[i] {
                _ if n <= 1 => 0,
                Some(map) => map[k] * stride,
                None => k * stride,
            };
            ids = expand(&ids, d, step);
        }
        Ok(ids)
    }
    pub fn transpose(&self, i: usize, j: usize) -> Result<(Self, Vec<usize>)> {
        if i >= self.rank() || j >= self.rank() {
            return Err("transpose axis out of bounds".into());
        }
        let mut out = self.clone();
        out.shape.swap(i, j);
        out.axes.swap(i, j);
        let mut strides = vec![1; self.rank()];
        for k in (1..self.rank()).rev() {
            strides[k - 1] = strides[k] * self.shape[k]
        }
        strides.swap(i, j);
        let mut ids = vec![0; self.len().min(1)];
        for (&d, &stride) in out.shape.iter().zip(&strides) {
            ids = expand(&ids, d, |k| k * stride)
        }
        Ok((out, ids))
    }
}

/// Append one row-major axis to a list of storage offsets.
fn expand(ids: &[usize], n: usize, step: impl Fn(usize) -> usize) -> Vec<usize> {
    let steps: Vec<_> = (0..n).map(step).collect();
    let mut out = Vec::with_capacity(ids.len() * n);
    for &id in ids {
        out.extend(steps.iter().map(|s| id + s))
    }
    out
}

#[derive(Clone)]
pub(super) struct Array {
    pub layout: Layout,
    pub data: Rc<[f64]>,
}

impl Array {
    pub fn new(layout: Layout, mut data: Vec<f64>) -> Result<Self> {
        if data.len() != layout.len() {
            return Err("array shape does not match data".into());
        }
        for x in &mut data {
            *x = layout.p.round(*x);
            if !x.is_finite() {
                return Err("nonfinite numerical result".into());
            }
        }
        Ok(Self {
            layout,
            data: data.into(),
        })
    }
    pub fn read(v: &Value, p: Precision) -> Result<Self> {
        let temp;
        let (t, axes) = match v {
            Value::Dense(t) => (&**t, vec![None; t.shape().len()]),
            Value::Labeled(t) => {
                temp = t.positional()?;
                (&temp, t.axes().clone())
            }
            _ => {
                return Self::new(
                    Layout::plain(vec![], p)?,
                    vec![tensor::cast(v, p).map_err(|e| e.message)?.value()],
                );
            }
        };
        let layout = Layout::new(t.shape().to_vec(), axes, labeled::precision(t)?)?;
        let bytes = t.bytes();
        let data: Vec<f64> = match layout.p {
            Precision::Float32 => bytes
                .as_slice()
                .as_chunks()
                .0
                .iter()
                .map(|b| f64::from(f32::from_le_bytes(*b)))
                .collect(),
            Precision::Float64 => bytes
                .as_slice()
                .as_chunks()
                .0
                .iter()
                .map(|b| f64::from_le_bytes(*b))
                .collect(),
        };
        if data.iter().any(|x| !x.is_finite()) {
            return Err("expected finite floating elements".into());
        }
        Self::new(layout, data)
    }
    pub fn value(&self) -> Result<Value> {
        if self.layout.rank() == 0 {
            return Float::new(self.layout.p, self.data[0])
                .map(Value::Float)
                .map_err(|e| e.message);
        }
        // Every element is finite and already rounded to this precision.
        let (dtype, bytes) = match self.layout.p {
            Precision::Float32 => ("Float32", encode(&self.data, |v| (v as f32).to_le_bytes())),
            Precision::Float64 => ("Float64", encode(&self.data, f64::to_le_bytes)),
        };
        labeled::wrap(
            Tensor::new(dtype.parse()?, self.layout.shape.clone(), bytes.into())?,
            self.layout.axes.clone(),
        )
    }
    pub fn gather(&self, target: Layout, route: &[usize]) -> Result<Self> {
        let data = route
            .iter()
            .map(|&i| {
                self.data
                    .get(i)
                    .copied()
                    .ok_or("invalid array index".to_string())
            })
            .collect::<Result<_>>()?;
        Self::new(target, data)
    }
    pub fn aligned(&self, target: &Layout) -> Result<Self> {
        if &self.layout == target {
            return Ok(self.clone());
        }
        self.gather(target.clone(), &self.layout.route(target)?)
    }
    pub fn transpose(&self, i: usize, j: usize) -> Result<Self> {
        let (out, ids) = self.layout.transpose(i, j)?;
        self.gather(out, &ids)
    }
    pub fn map(&self, f: impl Fn(f64) -> f64) -> Result<Self> {
        Self::new(
            self.layout.clone(),
            self.data.iter().copied().map(f).collect(),
        )
    }
    pub fn binary(&self, b: &Self, op: &Op) -> Result<Self> {
        let target = self.layout.broadcast(&b.layout)?;
        let a = self.aligned(&target)?;
        let b = b.aligned(&target)?;
        let values = a
            .data
            .iter()
            .zip(b.data.iter())
            .map(|(&x, &y)| {
                Ok(match op {
                    Op::Add => x + y,
                    Op::Sub => x - y,
                    Op::Mul => x * y,
                    Op::Div => x / y,
                    Op::Pow => x.powf(y),
                    _ => return Err("unsupported tensor arithmetic".into()),
                })
            })
            .collect::<Result<_>>()?;
        Self::new(target, values)
    }
}

fn encode<const N: usize>(data: &[f64], f: impl Fn(f64) -> [u8; N]) -> Vec<u8> {
    let mut bytes = vec![0; data.len() * N];
    for (out, &v) in bytes.as_chunks_mut().0.iter_mut().zip(data) {
        *out = f(v)
    }
    bytes
}

pub(super) fn precision(xs: &[Value]) -> Result<Precision> {
    for x in xs {
        match x {
            Value::Dense(t) => return labeled::precision(t),
            Value::Labeled(t) => return labeled::precision(&t.positional()?),
            _ => (),
        }
    }
    Ok(xs
        .iter()
        .find_map(|v| {
            if let Value::Float(f) = v {
                Some(f.precision())
            } else {
                None
            }
        })
        .unwrap_or(Precision::Float64))
}

pub(super) fn reference(x: &Value) -> bool {
    matches!(x, Value::Labeled(_))
        || matches!(x,Value::Dense(t) if t.dtype().float() && t.dtype().bits()==64)
}
pub(super) fn use_reference(op: &Op, xs: &[Value]) -> bool {
    xs.iter().any(reference)
        || *op == Op::Dot
            && xs
                .iter()
                .any(|v| matches!(v, Value::Dense(t) if t.shape().len()==1))
}

pub(super) struct Product {
    pub a: Layout,
    pub b: Layout,
    pub output: Layout,
    pub left: Vec<usize>,
    pub right: Vec<usize>,
}

fn matrix(l: &Layout, left: bool) -> Result<Layout> {
    let mut m = l.clone();
    if l.rank() == 0 {
        return Err("matmul requires vectors or matrices".into());
    }
    if l.rank() == 1 {
        let i = usize::from(!left);
        m.shape.insert(i, 1);
        m.axes.insert(i, None);
    }
    Ok(m)
}

impl Product {
    /// Promote vectors, broadcast batches and canonicalize the shared key axis.
    pub fn new(x: &Layout, y: &Layout) -> Result<Self> {
        let (a, b) = (matrix(x, true)?, matrix(y, false)?);
        let (i, j) = (a.rank() - 2, b.rank() - 2);
        if a.shape[i + 1] != b.shape[j] {
            return Err("matmul inner dimensions differ".into());
        }
        let batch = |l: &Layout, k| Layout::new(l.shape[..k].to_vec(), l.axes[..k].to_vec(), l.p);
        let shared = batch(&a, i)?.broadcast(&batch(&b, j)?)?;
        let k = labeled::canonical(&a.axes[i + 1])?;
        labeled::permutation(&b.axes[j], &k)?;
        let extend = |l: &Layout, i: usize, left: bool| {
            let mut axes = shared.axes.clone();
            axes.extend_from_slice(&l.axes[i..]);
            axes[shared.rank() + usize::from(left)] = k.clone();
            let mut dims = shared.shape.clone();
            dims.extend_from_slice(&l.shape[i..]);
            Layout::new(dims, axes, l.p)
        };
        let (u, v) = (extend(&a, i, true)?, extend(&b, j, false)?);
        let mut shape = shared.shape.clone();
        let mut axes = shared.axes.clone();
        if x.rank() > 1 {
            shape.push(a.shape[i]);
            axes.push(a.axes[i].clone())
        }
        if y.rank() > 1 {
            shape.push(b.shape[j + 1]);
            axes.push(b.axes[j + 1].clone())
        }
        let output = Layout::new(shape, axes, x.p)?;
        if output.len().saturating_mul(a.shape[i + 1]) > 1 << 27 {
            return Err("matmul work budget exceeded".into());
        }
        Ok(Self {
            left: a.route(&u)?,
            right: b.route(&v)?,
            a: u,
            b: v,
            output,
        })
    }
    pub fn apply(self, x: &Array, y: &Array) -> Result<Array> {
        let pick = |v: &Array, to: Layout, ids: &[usize]| {
            if v.layout == to {
                Ok(v.clone())
            } else {
                v.gather(to, ids)
            }
        };
        let a = pick(x, self.a, &self.left)?;
        let b = pick(y, self.b, &self.right)?;
        multiply(&a, &b, self.output)
    }
}

/// Operands have identical batch shapes and a common contraction order.
pub(super) fn multiply(a: &Array, b: &Array, out: Layout) -> Result<Array> {
    let r = a.layout.rank();
    if r < 2
        || r != b.layout.rank()
        || a.layout.shape[..r - 2] != b.layout.shape[..r - 2]
        || a.layout.shape[r - 1] != b.layout.shape[r - 2]
    {
        return Err("unaligned matrix operands".into());
    }
    let (m, k, n) = (
        a.layout.shape[r - 2],
        a.layout.shape[r - 1],
        b.layout.shape[r - 1],
    );
    let mut data = vec![0.; out.len()];
    if data.is_empty() || k == 0 {
        return Array::new(out, data);
    }
    // Rounding an FP32 product or sum through binary64 gives the FP32 result,
    // so both precisions can run in their own width.
    match out.p {
        Precision::Float64 => {
            for ((x, w), z) in a
                .data
                .chunks_exact(m * k)
                .zip(b.data.chunks_exact(k * n))
                .zip(data.chunks_exact_mut(m * n))
            {
                let cells = Matrix {
                    cells: w,
                    k,
                    transposed: false,
                };
                product(x, cells, z)
            }
        }
        Precision::Float32 => {
            let narrow = |v: &[f64]| v.iter().map(|&x| x as f32).collect::<Vec<_>>();
            let mut row_block = vec![0f32; m * n];
            for ((x, w), z) in a
                .data
                .chunks_exact(m * k)
                .zip(b.data.chunks_exact(k * n))
                .zip(data.chunks_exact_mut(m * n))
            {
                let cells = Matrix {
                    cells: &narrow(w),
                    k,
                    transposed: false,
                };
                product(&narrow(x), cells, &mut row_block);
                z.iter_mut()
                    .zip(&row_block)
                    .for_each(|(z, &v)| *z = v.into())
            }
        }
    }
    Array::new(out, data)
}

pub(super) fn arithmetic(op: &Op, args: &[Value]) -> Result<Value> {
    if args
        .iter()
        .any(|v| matches!(v, Value::Dense(t) if t.dtype().bits() == 64))
        && !args.iter().any(|v| matches!(v, Value::Labeled(_)))
        && let Some(t) = fuse::single::<f64>(op, args)
        && !t.shape().is_empty()
        && t.shape().len() <= 64
        && t.len() <= super::tensor_cells()
    {
        return Ok(Value::Dense(Box::new(t)));
    }
    let p = precision(args)?;
    let x = Array::read(&args[0], p)?;
    let out = match (op, args) {
        (Op::Neg, [_]) => x.map(|v| -v)?,
        (Op::Pos, [_]) => x,
        (op, [_, b]) => {
            let y = Array::read(b, p)?;
            if *op == Op::Dot {
                Product::new(&x.layout, &y.layout)?.apply(&x, &y)?
            } else {
                x.binary(&y, op)?
            }
        }
        _ => return Err("unsupported dense operation".into()),
    };
    out.value()
}
