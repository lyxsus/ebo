//! Native dense operations. Inputs may have compact storage. Computation and
//! intermediate tensors use FP32, independently of keyed relation algebras.
use super::{
    Engine, Env, Value,
    binary::integer,
    calls::Args,
    dense::{Matrix, each, product},
    fuse, math32,
    weights::ModelCache,
};
use crate::{
    exact::Op,
    tensor::{Float, Precision},
};
use ebo_binary::{Scalar, Tensor, elements};
use ebo_syntax::Node;
use num_traits::ToPrimitive;
type Result<T> = std::result::Result<T, String>;

pub(super) fn signature(name: &str, n: usize) -> Option<(usize, &'static [&'static str])> {
    Some(match name {
        "softmax" | "causalMask" | "gelu" | "geluNew" | "silu" | "meanLast" | "rsqrt" | "sqrt"
        | "sin" | "cos" | "toFloat32" | "argmax" => (1, &[]),
        "sampleToken" => (5, &[]),
        "matmul" | "chunk" | "concatLast" => (2, &[]),
        "transpose" if n == 3 => (3, &[]),
        "arange" if n == 1 => (1, &[]),
        "int8Linear" | "arange" | "repeatAxis" | "addmm" | "rmsNorm" | "iterate" | "rope"
        | "causalAttention" => (3, &[]),
        "cachedAttention" | "layerNorm" => (4, &[]),
        "format" => (n.max(1), &[]),
        _ => return None,
    })
}

pub(super) fn real(x: f64) -> Result<Value> {
    Float::new(Precision::Float32, x)
        .map(Value::Float)
        .map_err(|_| "invalid float".into())
}
const MAX: usize = 1 << 29;
fn size(shape: &[usize]) -> Result<usize> {
    let count = elements(shape)?;
    if count == 0 || count > MAX || shape.len() > 128 {
        return Err("expected nonempty dense axes within FP32 budget".into());
    }
    Ok(count)
}
pub(super) fn scalar(x: &Value) -> Result<f32> {
    let n = match x {
        Value::Float(a) => a.value() as f32,
        _ => super::tensor::number(x)
            .ok()
            .and_then(|r| r.to_f32())
            .ok_or("expected real number")?,
    };
    if n.is_finite() {
        Ok(n)
    } else {
        Err("nonfinite scalar".into())
    }
}
/// Test whole blocks, so that the compiler can use vector instructions.
fn finite(data: &[f32]) -> bool {
    data.chunks(1024)
        .all(|block| block.iter().fold(true, |ok, v| ok & v.is_finite()))
}
/// The first position of the greatest value. All values are finite.
fn first_max(data: &[f32]) -> usize {
    let greater = |a: f32, b: f32| if b > a { b } else { a };
    let (blocks, tail) = data.as_chunks::<16>();
    let lanes = blocks
        .iter()
        .fold([f32::NEG_INFINITY; 16], |mut top, block| {
            for (a, &b) in top.iter_mut().zip(block) {
                *a = greater(*a, b)
            }
            top
        });
    let top = lanes
        .iter()
        .chain(tail)
        .fold(f32::NEG_INFINITY, |a, &b| greater(a, b));
    data.iter().position(|&v| v == top).unwrap_or(0)
}
#[derive(Clone)]
struct Array {
    shape: Vec<usize>,
    data: Vec<f32>,
}
impl Array {
    fn read(x: &Value) -> Result<Self> {
        #[cfg(feature = "decoder-profile")]
        let _read = crate::decoder_profile::span("read", 0);

        let Value::Dense(t) = x else {
            return Err("expected a floating point tensor".into());
        };
        size(t.shape())?;
        let data = match t.dtype().to_string().as_str() {
            "Float32" => t
                .bytes()
                .as_slice()
                .chunks_exact(4)
                .map(|s| f32::from_le_bytes(s.try_into().unwrap()))
                .collect(),
            "BFloat16" => t
                .bytes()
                .as_slice()
                .chunks_exact(2)
                .map(|s| f32::from_le_bytes([0, 0, s[0], s[1]]))
                .collect(),
            "Float16" | "Float64" => (0..t.len())
                .map(|i| match t.get(i).unwrap() {
                    Scalar::Float(v) => v as f32,
                    _ => unreachable!(),
                })
                .collect(),
            _ => {
                return Err(
                    "expected floating point tensor, use toFloat32 for explicit conversion".into(),
                );
            }
        };
        Ok(Self {
            shape: t.shape().to_vec(),
            data,
        })
    }
    fn output(self) -> Result<Value> {
        if !finite(&self.data) {
            return Err("nonfinite dense result".into());
        }
        self.encode()
    }
    fn encode(self) -> Result<Value> {
        let mut bytes = vec![0; self.data.len() * 4];
        for (out, v) in bytes.as_chunks_mut().0.iter_mut().zip(&self.data) {
            *out = v.to_le_bytes()
        }
        Tensor::new("Float32".parse()?, self.shape, bytes.into()).map(|v| Value::Dense(Box::new(v)))
    }
    fn last(&self) -> Result<usize> {
        self.shape
            .last()
            .copied()
            .ok_or_else(|| "expected a feature axis".into())
    }
    fn input(x: &Value) -> Result<Self> {
        if matches!(x, Value::Dense(_)) {
            Self::read(x)
        } else {
            Ok(Self {
                shape: vec![],
                data: vec![scalar(x)?],
            })
        }
    }
    fn transpose(mut self, i: usize, j: usize) -> Result<Self> {
        let (i, j) = (i.min(j), i.max(j));
        if j >= self.shape.len() {
            return Err("transpose axis outside rank".into());
        }
        if i == j {
            return Ok(self);
        }
        let a = self.shape[i];
        let b = self.shape[j];
        let inner = elements(&self.shape[j + 1..])?;
        let middle = elements(&self.shape[i + 1..j])?;
        let mut out = vec![0.; self.data.len()];
        for (src, dst) in self
            .data
            .chunks_exact(a * middle * b * inner)
            .zip(out.chunks_exact_mut(a * middle * b * inner))
        {
            for m in 0..middle {
                for tile in (0..b).step_by(32) {
                    for x in 0..a {
                        for y in tile..(tile + 32).min(b) {
                            let from = ((x * middle + m) * b + y) * inner;
                            let to = ((y * middle + m) * a + x) * inner;
                            dst[to..to + inner].copy_from_slice(&src[from..from + inner]);
                        }
                    }
                }
            }
        }
        self.shape.swap(i, j);
        self.data = out;
        Ok(self)
    }
    fn mask(&mut self) -> Result<()> {
        let n = self.last()?;
        if self.shape.len() < 2 || self.shape[self.shape.len() - 2] != n {
            return Err("causal mask expects square score matrices".into());
        }
        for (i, row) in self.data.chunks_exact_mut(n).enumerate() {
            row[i % n + 1..].fill(f32::NEG_INFINITY)
        }
        Ok(())
    }
    fn softmax(&mut self) -> Result<()> {
        let n = self.last()?;
        for row in self.data.chunks_exact_mut(n) {
            let max = row.iter().copied().fold(f32::NEG_INFINITY, f32::max);
            let mut total = 0.;
            for x in row.iter_mut() {
                *x = math32::exp(*x - max);
                total += *x
            }
            for x in row {
                *x /= total
            }
        }
        Ok(())
    }
}

fn broadcast(a: &[usize], b: &[usize]) -> Result<Vec<usize>> {
    let rank = a.len().max(b.len());
    let mut out = vec![1; rank];
    for shape in [a, b] {
        for (slot, &d) in out.iter_mut().rev().zip(shape.iter().rev()) {
            if *slot != 1 && d != 1 && *slot != d {
                return Err(format!("cannot broadcast {a:?} and {b:?}"));
            }
            *slot = (*slot).max(d)
        }
    }
    size(&out)?;
    Ok(out)
}
fn offset(mut idx: usize, out: &[usize], input: &[usize]) -> usize {
    if out.ends_with(input) {
        return idx % input.iter().product::<usize>();
    }
    let mut base = 0;
    let mut stride = 1;
    for (&d, &n) in input.iter().rev().zip(out.iter().rev()) {
        if d != 1 {
            base += idx % n * stride
        }
        stride *= d;
        idx /= n;
    }
    base
}
#[cfg(all(feature = "metal", target_os = "macos"))]
use crate::neural::device::dense;
#[cfg(not(all(feature = "metal", target_os = "macos")))]
fn dense(_: &[f32], _: &[f32], _: &mut [f32], _: usize, _: bool) -> Result<usize> {
    Err(crate::neural::device::metal_unavailable("Metal requires macOS").into())
}
impl Engine<'_> {
    pub fn enable_dense_metal(&mut self) -> Result<()> {
        dense(&[1.], &[1.], &mut [0.], 1, false)?;
        self.dense_metal = true;
        self.kernels.enable_metal();
        Ok(())
    }
}
/// Whether matrix products can run on Metal, and why not.
pub fn probe_metal() -> std::result::Result<(), String> {
    dense(&[1.], &[1.], &mut [0.], 1, false).map(|_| ())
}
fn matmul(a: &Array, b: &Array, metal: bool) -> Result<Array> {
    #[cfg(feature = "decoder-profile")]
    let _matmul = crate::decoder_profile::span("matmul", 0);

    let [aa @ .., m, k] = a.shape.as_slice() else {
        return Err("matrix product needs rank >= 2".into());
    };
    let [bb @ .., l, n] = b.shape.as_slice() else {
        return Err("matrix product needs rank >= 2".into());
    };
    if k != l {
        return Err(format!("inner dimensions differ: {k} and {l}"));
    }
    let mut shape = broadcast(aa, bb)?;
    shape.extend([m, n]);
    let mut data = vec![0.; size(&shape)?];
    let batches = &shape[..shape.len() - 2];
    for (batch, z) in data.chunks_exact_mut(m * n).enumerate() {
        let i = offset(batch, batches, aa) * m * k;
        let j = offset(batch, batches, bb) * k * n;
        let left = &a.data[i..i + m * k];
        let right = &b.data[j..j + k * n];
        if metal {
            dense(left, right, z, *k, false)?;
            continue;
        }
        product(
            left,
            Matrix {
                cells: right,
                k: *k,
                transposed: false,
            },
            z,
        );
    }
    Ok(Array { shape, data })
}

/// x @ w on CPU for every row of x, reading stored FP32 or BF16 in place.
/// None leaves other dtypes, and all shape errors, to the general product.
fn stored(x: &Array, w: &Tensor, transposed: bool) -> Result<Option<Array>> {
    let (&[rows, cols], Some((&last, batch))) = (w.shape(), x.shape.split_last()) else {
        return Ok(None);
    };
    let (k, n) = if transposed {
        (cols, rows)
    } else {
        (rows, cols)
    };
    if batch.is_empty() || last != k {
        return Ok(None);
    }
    size(w.shape())?;
    let shape = [batch, &[n]].concat();
    let mut data = vec![0.; size(&shape)?];
    let raw = w.bytes();
    let raw = raw.as_slice();
    match w.dtype().to_string().as_str() {
        "Float32" => {
            let cells = raw.as_chunks::<4>().0;
            let w = Matrix {
                cells,
                k,
                transposed,
            };
            product(&x.data, w, &mut data)
        }
        "BFloat16" => {
            let cells = raw.as_chunks::<2>().0;
            let w = Matrix {
                cells,
                k,
                transposed,
            };
            product(&x.data, w, &mut data)
        }
        _ => return Ok(None),
    }
    Ok(Some(Array { shape, data }))
}

pub(super) fn arithmetic(op: &Op, args: &[Value], metal: bool) -> Result<Value> {
    if *op != Op::Dot
        && let Some(t) = fuse::single::<f32>(op, args)
    {
        return Ok(Value::Dense(Box::new(t)));
    }
    if let [v] = args {
        let mut a = Array::read(v)?;
        match op {
            Op::Neg => a.data.iter_mut().for_each(|x| *x = -*x),
            Op::Pos => (),
            _ => return Err("unsupported dense unary operator".into()),
        }
        return a.output();
    }
    let [x, y] = args else {
        return Err("expected two dense operands".into());
    };
    let a = Array::input(x)?;
    if *op == Op::Dot
        && !metal
        && let Value::Dense(w) = y
        && let Some(z) = stored(&a, w, false)?
    {
        return z.output();
    }
    let b = Array::input(y)?;
    if *op == Op::Dot {
        return matmul(&a, &b, metal)?.output();
    }
    let shape = broadcast(&a.shape, &b.shape)?;
    let mut data = Vec::with_capacity(size(&shape)?);
    for i in 0..size(&shape)? {
        let x = a.data[offset(i, &shape, &a.shape)];
        let y = b.data[offset(i, &shape, &b.shape)];
        data.push(match op {
            Op::Add => x + y,
            Op::Sub => x - y,
            Op::Mul => x * y,
            Op::Div => x / y,
            Op::Pow => x.powf(y),
            _ => return Err("unsupported dense operator".into()),
        })
    }
    Array { shape, data }.output()
}

fn norm(mut a: Array, w: Array, b: Option<Array>, eps: f32) -> Result<Value> {
    let n = a.last()?;
    if w.shape != [n] || b.as_ref().is_some_and(|t| t.shape != [n]) || eps <= 0. {
        return Err("normalization requires matching feature vectors and positive epsilon".into());
    }
    for row in a.data.chunks_exact_mut(n) {
        let mean = if b.is_some() {
            row.iter().sum::<f32>() / n as f32
        } else {
            0.
        };
        let scale = (row.iter().map(|x| (x - mean) * (x - mean)).sum::<f32>() / n as f32 + eps)
            .sqrt()
            .recip();
        for (i, x) in row.iter_mut().enumerate() {
            *x = (*x - mean) * scale * w.data[i] + b.as_ref().map_or(0., |v| v.data[i])
        }
    }
    a.output()
}

fn attention(q: Array, k: Array, v: Array, metal: bool) -> Result<Value> {
    let rank = q.shape.len();
    if rank < 3
        || k.shape.len() != rank
        || q.shape[..rank - 2] != k.shape[..rank - 2]
        || q.shape[rank - 1] != k.shape[rank - 1]
        || q.shape[rank - 2] > k.shape[rank - 2]
        || k.shape != v.shape
    {
        return Err("expected matching [..., heads, tokens, features] tensors".into());
    }
    let scale = (q.last()? as f32).sqrt().recip();
    let mut scores = matmul(&q, &k.transpose(rank - 2, rank - 1)?, metal)?;
    for x in &mut scores.data {
        *x *= scale
    }
    let (rows, cols) = (q.shape[rank - 2], scores.shape[rank - 1]);
    for (i, row) in scores.data.chunks_exact_mut(cols).enumerate() {
        row[cols - rows + i % rows + 1..].fill(f32::NEG_INFINITY);
    }
    scores.softmax()?;
    matmul(&scores, &v, metal)?.output()
}

fn rotary(mut x: Array, base: f32, start: usize) -> Result<Value> {
    let d = x.last()?;
    if x.shape.len() < 2 || d % 2 != 0 || base <= 0. {
        return Err("RoPE requires even head width, a sequence axis and positive base".into());
    }
    let n = x.shape[x.shape.len() - 2];
    start.checked_add(n).ok_or("position overflow")?;
    for (i, row) in x.data.chunks_exact_mut(d).enumerate() {
        for j in 0..d / 2 {
            let theta = (start + i % n) as f32 / base.powf((2 * j) as f32 / d as f32);
            let (s, c) = theta.sin_cos();
            let (a, b) = (row[j], row[j + d / 2]);
            row[j] = a * c - b * s;
            row[j + d / 2] = b * c + a * s;
        }
    }
    x.output()
}

fn apply(name: &str, xs: &[Value], metal: bool) -> Result<Value> {
    match (name, xs) {
        ("int8Linear", [x, Value::Dense(w), s]) => int8_linear(Array::read(x)?, w, Array::read(s)?),
        ("sampleToken", [x, temp, k, p, seed]) => sample_token(
            Array::read(x)?,
            scalar(temp)?,
            integer(k)?,
            scalar(p)?,
            integer(seed)? as u64,
        )
        .map(|i| Value::Integer(i as i64)),
        ("matmul", [_, _]) => arithmetic(&Op::Dot, xs, metal),
        ("addmm", [bias, x, w]) => arithmetic(
            &Op::Add,
            &[weighted(x, w, metal, None)?.output()?, bias.clone()],
            metal,
        ),
        ("layerNorm", [x, w, b, e]) => norm(
            Array::read(x)?,
            Array::read(w)?,
            Some(Array::read(b)?),
            scalar(e)?,
        ),
        ("rmsNorm", [x, w, e]) => norm(Array::read(x)?, Array::read(w)?, None, scalar(e)?),
        ("causalAttention", [q, k, v]) => {
            attention(Array::read(q)?, Array::read(k)?, Array::read(v)?, metal)
        }
        ("rope", [x, base, start]) => rotary(Array::read(x)?, scalar(base)?, integer(start)?),
        ("transpose", [x, i, j]) => Array::read(x)?
            .transpose(integer(i)?, integer(j)?)?
            .output(),
        ("format", values) => {
            let mut text = String::new();
            for x in values {
                match x {
                    Value::String(s) => text.push_str(s),
                    Value::Integer(i) => text.push_str(&i.to_string()),
                    // The shortest digits that read back as the same number.
                    Value::Float(f) if f.precision() == Precision::Float32 => {
                        text.push_str(&format!("{:?}", f.value() as f32));
                    }
                    Value::Float(f) => text.push_str(&format!("{:?}", f.value())),
                    Value::Exact(_) => text.push_str(
                        &super::json::serialize(x)
                            .map_err(|_| "format expects strings and finite decimal numbers")?,
                    ),
                    _ => return Err("format expects strings and numbers".into()),
                }
            }
            Ok(Value::String(text.into()))
        }
        ("arange", args) => arange(args),
        ("toFloat32", [Value::List(v)]) => Array {
            shape: vec![v.len()],
            data: v.iter().map(scalar).collect::<Result<_>>()?,
        }
        .output(),
        ("toFloat32", [Value::Dense(t)]) if t.dtype().integer() => {
            size(t.shape())?;
            let data = (0..t.len())
                .map(|i| match t.get(i).unwrap() {
                    Scalar::Int(n) => n as f32,
                    _ => unreachable!(),
                })
                .collect();
            Array {
                shape: t.shape().to_vec(),
                data,
            }
            .output()
        }
        // A plain number keeps its own precision. Exact numbers use Float64.
        ("sqrt" | "rsqrt" | "sin" | "cos" | "silu" | "gelu" | "geluNew", [v])
            if !matches!(v, Value::Dense(_)) =>
        {
            super::ad::apply(name, xs)
        }
        ("repeatAxis", [Value::Dense(t), count, axis]) => {
            let a = integer(axis)?;
            let k = integer(count)?;
            let n = *t.shape().get(a).ok_or("repeat axis outside rank")?;
            if k == 0 || n > super::tensor_cells() / k || t.len() > MAX / k {
                return Err("invalid or oversized axis repeat".into());
            }
            t.gather(a, &(0..n * k).map(|i| i / k).collect::<Vec<_>>())
                .map(|v| Value::Dense(Box::new(v)))
        }
        ("chunk", [Value::Dense(t), count]) => {
            let k = integer(count)?;
            let n = *t.shape().last().ok_or("chunk needs a feature axis")?;
            if k == 0 || k > 65536 || n == 0 || !n.is_multiple_of(k) {
                return Err("chunk needs an evenly divisible feature axis".into());
            }
            let w = n / k;
            (0..k)
                .map(|i| {
                    t.slice(t.shape().len() - 1, i * w..(i + 1) * w)
                        .map(|v| Value::Dense(Box::new(v)))
                })
                .collect::<Result<Vec<_>>>()
                .map(|items| Value::List(items.into()))
        }
        ("concatLast", [a, b]) => {
            let mut x = Array::read(a)?;
            let y = Array::read(b)?;
            let n = x.last()?;
            let m = y.last()?;
            if x.shape[..x.shape.len() - 1] != y.shape[..y.shape.len() - 1] {
                return Err("incompatible leading dimensions".into());
            }
            *x.shape.last_mut().unwrap() = n + m;
            let mut data = Vec::with_capacity(size(&x.shape)?);
            for (a, b) in x.data.chunks_exact(n).zip(y.data.chunks_exact(m)) {
                data.extend(a);
                data.extend(b)
            }
            Array {
                shape: x.shape,
                data,
            }
            .output()
        }
        (_, [v]) => {
            let mut a = Array::read(v)?;
            match name {
                "toFloat32" => (),
                "argmax" => {
                    if a.shape.len() != 1 || !finite(&a.data) {
                        return Err("argmax expects a finite vector".into());
                    }
                    return Ok(Value::Integer(first_max(&a.data) as i64));
                }
                "meanLast" => {
                    let n = a.last()?;
                    a.data = a
                        .data
                        .chunks_exact(n)
                        .map(|r| r.iter().sum::<f32>() / n as f32)
                        .collect();
                    *a.shape.last_mut().unwrap() = 1
                }
                "softmax" => a.softmax()?,
                "causalMask" => {
                    a.mask()?;
                    // A finite sentinel can leak attention when an allowed
                    // score equals the minimum representable number.
                    return a.encode();
                }
                "gelu" => each(&mut a.data, |v| {
                    0.5 * v * (1. + libm::erff(v * std::f32::consts::FRAC_1_SQRT_2))
                }),
                "geluNew" => each(&mut a.data, |v| {
                    0.5 * v * (1. + math32::tanh(0.7978846 * (v + 0.044715 * v * v * v)))
                }),
                "silu" => each(&mut a.data, |v| v / (1. + math32::exp(-v))),
                "sin" => each(&mut a.data, math32::sin),
                "cos" => each(&mut a.data, math32::cos),
                "sqrt" => each(&mut a.data, f32::sqrt),
                "rsqrt" => each(&mut a.data, |v| v.sqrt().recip()),
                _ => return Err(format!("invalid arguments for {name}")),
            }
            a.output()
        }
        _ => Err(format!("invalid arguments for {name}")),
    }
}
impl Engine<'_> {
    pub(super) fn transformer(
        &mut self,
        env: &Env,
        node: &Node,
        name: &str,
        args: &Args,
    ) -> ebo_modules::Result<Value> {
        if name == "softmax" && args.positional[0].kind() == ebo_syntax::Kind::Call {
            let (head, inner) = self.arguments(env, &args.positional[0])?;
            if self.native_name(env, &head).as_deref() == Some("causalMask")
                && inner.named.is_empty()
                && inner.positional.len() == 1
            {
                let x = self.eval(env, &inner.positional[0])?;
                if matches!(&x, Value::Tracked(_)) || super::array::reference(&x) {
                    return super::ad::apply("causalSoftmax", &[x])
                        .map_err(|e| self.error(env, node, "N003", e));
                }
                if !self.fusion {
                    return apply("causalMask", &[x], self.dense_metal)
                        .and_then(|masked| apply("softmax", &[masked], self.dense_metal))
                        .map_err(|e| self.error(env, node, "B002", e));
                }
                self.record_plan("masked-softmax");
                return Array::read(&x)
                    .and_then(|mut a| {
                        a.mask()?;
                        a.softmax()?;
                        a.output()
                    })
                    .map_err(|e| self.error(env, node, "B002", e));
            }
        }
        let mut xs = args
            .positional
            .iter()
            .map(|n| self.eval(env, n))
            .collect::<ebo_modules::Result<Vec<_>>>()?;
        if name == "arange" && self.graph_fuel.is_some() {
            let (start, end, step) = match xs.as_slice() {
                [n] => (Ok(0), integer(n), Ok(1)),
                [a, b, c] => (integer(a), integer(b), integer(c)),
                _ => unreachable!(),
            };
            let (start, end, step) = (
                start.map_err(|e| self.error(env, node, "B002", e))?,
                end.map_err(|e| self.error(env, node, "B002", e))?,
                step.map_err(|e| self.error(env, node, "B002", e))?,
            );
            if step == 0
                || end < start
                || (end - start).div_ceil(step) > super::graph_program::ITEMS
            {
                return Err(self.error(env, node, "M009", "graph program range budget exceeded"));
            }
            self.graph_reserve(env, node, (end - start).div_ceil(step))?;
        }
        if name != "iterate"
            && (super::ad::tracked(&xs)
                || (xs.iter().any(super::array::reference)
                    && matches!(
                        name,
                        "gelu"
                            | "geluNew"
                            | "rmsNorm"
                            | "layerNorm"
                            | "silu"
                            | "meanLast"
                            | "rsqrt"
                            | "sin"
                            | "cos"
                            | "softmax"
                            | "sqrt"
                            | "addmm"
                    )))
        {
            return super::ad::apply(name, &xs).map_err(|e| self.error(env, node, "N003", e));
        }
        if name == "argmax"
            && let [x] = xs.as_slice()
            && let Some(t) = super::integers::integers(x)
        {
            return super::integers::argmax(t).map_err(|e| self.error(env, node, "B002", e));
        }
        if name == "transpose" && super::array::reference(&xs[0]) {
            return super::linalg::transpose(&xs[0], Some((&xs[1], &xs[2])))
                .map_err(|e| self.error(env, node, "A003", e));
        }
        if name == "matmul" && super::array::use_reference(&Op::Dot, &xs) {
            return super::array::arithmetic(&Op::Dot, &xs)
                .map_err(|e| self.error(env, node, "O003", e));
        }
        if name == "addmm"
            && self.fusion
            && let [Value::Dense(b), Value::Dense(x), Value::Dense(w)] = xs.as_slice()
            && x.shape().len() == 2
            && w.shape().len() == 2
            && b.shape() == &w.shape()[1..]
        {
            self.record_plan("projection-bias");
            return biased(&xs, self.dense_metal, self.kernels.weights.as_ref())
                .map_err(|e| self.error(env, node, "B002", e));
        }
        if name == "cachedAttention" {
            let rows = self
                .kv
                .as_ref()
                .map(|kv| {
                    schedule(
                        kv.count,
                        kv.position.saturating_add(kv.count),
                        self.fusion,
                        self.dense_metal,
                    )
                })
                .unwrap_or(1);
            if self.kv.as_ref().is_some_and(KvCache::is_paged) {
                self.record_plan("attention/paged");
            } else {
                self.record_plan(&format!("attention/{rows}"));
            }
            return self
                .kv
                .as_mut()
                .ok_or_else(|| "cachedAttention requires --kv-cache".to_string())
                .and_then(|cache| cache.evaluate(&xs, self.dense_metal, rows))
                .map_err(|e| self.error(env, node, "B002", e));
        }
        if name == "iterate" {
            let f = xs.pop().unwrap();
            let dataset = matches!(xs.as_slice(), [Value::List(_), Value::Optimizer(_)]);
            let count = if dataset {
                let Value::List(values) = &xs[0] else {
                    unreachable!()
                };
                values.len()
            } else {
                integer(&xs[1]).map_err(|e| self.error(env, node, "B002", e))?
            };
            if !matches!(
                f,
                Value::Function(..) | Value::Partial(_) | Value::Remembered(_)
            ) {
                return Err(self.error(env, node, "B002", "iterate needs a binary function"));
            }
            if count > self.loop_limit {
                return Err(self.error(
                    env,
                    node,
                    "M008",
                    format!("this host limits iterate to {} steps", self.loop_limit),
                ));
            }
            let mut acc = xs.remove(usize::from(dataset));
            let site = Args {
                positional: args.positional[..2].to_vec(),
                named: Default::default(),
            };
            for i in 0..count {
                if let (Some(trace), Value::Dense(t)) = (&mut self.fold_trace, &acc) {
                    trace.push(*t.clone());
                }
                let item = if dataset {
                    let Value::List(values) = &xs[0] else {
                        unreachable!()
                    };
                    values[i].clone()
                } else {
                    Value::Integer(i as i64)
                };
                acc = self.invoke(env, node, f.clone(), &site, Some(vec![acc, item]))?
            }
            return Ok(acc);
        }
        apply(name, &xs, self.dense_metal).map_err(|e| self.error(env, node, "B002", e))
    }
}

/// A list of numbers holds no tensor, so it may be longer than one. The
/// parser counts a source file's tokens this way.
const COUNTED: usize = 1 << 24;

pub(super) fn arange(args: &[Value]) -> Result<Value> {
    let (start, end, step) = match args {
        [a, b, c] => (integer(a)?, integer(b)?, integer(c)?),
        [n] => (0, integer(n)?, 1),
        _ => unreachable!(),
    };
    if step == 0 || end < start || (end - start).div_ceil(step) > COUNTED {
        return Err("invalid or oversized range".into());
    }
    Ok(Value::List(
        (start..end)
            .step_by(step)
            .map(|i| Value::Integer(i as i64))
            .collect(),
    ))
}

// x @ transpose(w, 0, 1) occurs in every Qwen projection. Read the stored
// rows directly, retaining the same accumulation order.
fn project(input: &Value, w: &Tensor, metal: bool, files: Option<&ModelCache>) -> Result<Value> {
    #[cfg(feature = "decoder-profile")]
    let _project = crate::decoder_profile::span("project", 0);

    let x = Array::read(input)?;
    let [n, k] = w.shape() else {
        return Err("expected matrix".into());
    };
    size(w.shape())?;
    let mut shape = x.shape.clone();
    if shape.len() < 2 || x.last()? != *k {
        return Err("incompatible projection dimensions".into());
    }
    *shape.last_mut().unwrap() = *n;
    size(&shape)?;
    if metal {
        let mut data = vec![0.; size(&shape)?];
        if let Some(files) = files
            && files.project(w, &x.data, &mut data, true)?
        {
            return Array { data, shape }.output();
        }
        let weights = Array::read(&Value::Dense(Box::new(w.clone())))?;
        dense(&x.data, &weights.data, &mut data, *k, true)?;
        return Array { data, shape }.output();
    }
    stored(&x, w, true)?
        .ok_or("incompatible projection dimensions")?
        .output()
}
impl Engine<'_> {
    pub(super) fn project_transposed(
        &mut self,
        env: &Env,
        site: &Node,
        left: &Value,
    ) -> ebo_modules::Result<Option<Value>> {
        let (head, args) = self.arguments(env, site)?;
        if self.native_name(env, &head).as_deref() != Some("transpose") || !args.named.is_empty() {
            return Ok(None);
        }
        let [weight, i, j] = args.positional.as_slice() else {
            return Ok(None);
        };
        if i.text() != "0" || j.text() != "1" {
            return Ok(None);
        }
        let w = self.eval(env, weight)?;
        let result = match &w {
            v if super::array::reference(v) => {
                super::linalg::transpose(v, Some((&Value::Integer(0), &Value::Integer(1))))
                    .and_then(|w| super::array::arithmetic(&Op::Dot, &[left.clone(), w]))
            }
            Value::Dense(t)
                if t.shape().len() == 2
                    && matches!(t.dtype().to_string().as_str(), "Float32" | "BFloat16") =>
            {
                project(left, t, self.dense_metal, self.kernels.weights.as_ref())
            }
            _ => apply(
                "transpose",
                &[w, Value::Integer(0), Value::Integer(1)],
                self.dense_metal,
            )
            .and_then(|w| arithmetic(&Op::Dot, &[left.clone(), w], self.dense_metal)),
        };
        result
            .map(Some)
            .map_err(|e| self.error(env, site, "B002", e))
    }
}

/// Multiply-adds below which one Metal round trip costs more than the work.
/// A decode step has one query row per head, so its attention stays on CPU.
const DISPATCH: usize = 1 << 21;
/// Vectorizable dot product for CPU work done on behalf of the Metal path.
/// The CPU reference keeps its scalar accumulation order.
fn lanes(a: &[f32], b: &[f32]) -> f32 {
    let (x, xs) = a.as_chunks::<16>();
    let (y, ys) = b.as_chunks::<16>();
    let mut acc = [0f32; 16];
    for (x, y) in x.iter().zip(y) {
        for i in 0..16 {
            acc[i] += x[i] * y[i]
        }
    }
    let tail: f32 = xs.iter().zip(ys).map(|(a, b)| a * b).sum();
    acc.iter().sum::<f32>() + tail
}

mod pages;
pub use pages::KvBudget;

/// A committed history. Default keeps the portable contiguous representation.
/// Use KvBudget::cache for exact ordered CPU pages. Clone before a speculative
/// decode and publish only the handle returned by finish_decode.
#[derive(Default, Clone)]
pub struct KvCache {
    paged: Option<pages::Bank>,
    failed: bool,
    layers: Vec<std::rc::Rc<(Array, Array)>>,
    cursor: usize,
    position: usize,
    count: usize,
}
impl Engine<'_> {
    pub fn begin_decode(&mut self, mut cache: KvCache, count: usize) {
        cache.count = count;
        cache.cursor = 0;
        self.kv = Some(cache)
    }
    pub fn finish_decode(&mut self) -> Result<KvCache> {
        self.end_branch(true)
    }
    pub fn end_branch(&mut self, require_attention: bool) -> Result<KvCache> {
        let mut cache = self.kv.take().ok_or("missing session")?;
        let end = cache
            .position
            .checked_add(cache.count)
            .ok_or("KV position overflow")?;
        if let Some(bank) = &cache.paged {
            if cache.failed
                || (require_attention && cache.cursor == 0)
                || !bank.complete(cache.cursor, end)
            {
                return Err("incomplete paged decode".into());
            }
            if let Some(e) = ebo_memory::exceeded() {
                return Err(e);
            }
        } else if (require_attention && cache.cursor == 0) || cache.cursor != cache.layers.len() {
            return Err("expected cachedAttention once per layer".into());
        }
        cache.position = end;
        Ok(cache)
    }
}
impl KvCache {
    pub fn is_paged(&self) -> bool {
        self.paged.is_some()
    }

    pub fn position(&self) -> usize {
        self.position
    }

    /// Forget every position from `len` on, keeping the shared prefix.
    pub fn truncate(&mut self, len: usize) {
        if len >= self.position {
            return;
        }
        if let Some(bank) = &mut self.paged {
            bank.trim(len);
            self.position = len;
            return;
        }
        if len == 0 {
            *self = Self::default();
            return;
        }
        for layer in &mut self.layers {
            let (keys, values) = std::rc::Rc::make_mut(layer);
            for a in [keys, values] {
                let (total, d) = (a.shape[1], a.shape[2]);
                for head in 1..a.shape[0] {
                    let start = head * total * d;
                    a.data.copy_within(start..start + len * d, head * len * d);
                }
                a.shape[1] = len;
                a.data.truncate(a.shape[0] * len * d);
            }
        }
        self.position = len;
    }
    fn evaluate(&mut self, xs: &[Value], metal: bool, rows: usize) -> Result<Value> {
        #[cfg(feature = "decoder-profile")]
        let _kv = crate::decoder_profile::span("kv", 0);

        // Poison before validating even the first argument. A failed final
        // layer must not allow end_branch(false) to publish a partial pass.
        if self.failed {
            return Err("aborted paged decode".into());
        }
        self.failed = self.is_paged();
        let index = integer(&xs[3])?;
        let q = Array::read(&xs[0])?;
        let k = Array::read(&xs[1])?;
        let v = Array::read(&xs[2])?;
        let &[h, n, d] = q.shape.as_slice() else {
            return Err("expected rank three query".into());
        };
        let &[heads, m, width] = k.shape.as_slice() else {
            return Err("expected rank three key".into());
        };
        if index != self.cursor
            || n != self.count
            || m != n
            || width != d
            || !h.is_multiple_of(heads)
            || k.shape != v.shape
        {
            return Err("invalid cache layer, sequence or head shape".into());
        }
        let start = self.position;
        if let Some(bank) = &mut self.paged {
            if metal || !ebo_numeric::exact_products() {
                return Err("paged KV requires exact CPU attention".into());
            }
            let answer = bank.run(index, start, q, k, v)?;
            self.cursor += 1;
            self.failed = false;
            return Ok(answer);
        }
        if start == 0 {
            self.layers.push(std::rc::Rc::new((k, v)))
        } else {
            let (keys, values) = self
                .layers
                .get_mut(index)
                .map(std::rc::Rc::make_mut)
                .ok_or("unexpected new cache layer")?;
            for (a, b) in [(keys, k), (values, v)] {
                if a.shape != [heads, start, d] {
                    return Err("stale cache shape".into());
                }
                let total = size(&[heads, start + n, d])?;
                a.data.resize(total, 0.);
                for head in (0..heads).rev() {
                    let offset = head * (start + n) * d;
                    a.data
                        .copy_within(head * start * d..(head + 1) * start * d, offset);
                    a.data[offset + start * d..offset + (start + n) * d]
                        .copy_from_slice(&b.data[head * n * d..(head + 1) * n * d]);
                }
                a.shape[1] += n;
            }
        }
        self.cursor += 1;
        let (k, v) = &*self.layers[index];
        let mut out = vec![0.; q.data.len()];
        let scale = (d as f32).sqrt().recip();
        let cols = start + n;
        size(&[n, cols])?;
        let mut scores = Array {
            shape: vec![rows, cols],
            data: Vec::with_capacity(rows * cols),
        };
        for head in 0..h {
            let base = head / (h / heads) * (start + n) * d;
            let end = base + cols * d;
            for first in (0..n).step_by(rows) {
                let count = rows.min(n - first);
                let offset = (head * n + first) * d;
                let query = &q.data[offset..offset + count * d];
                let output = &mut out[offset..offset + count * d];
                scores.data.resize(count * cols, 0.);
                scores.shape[0] = count;
                let dispatch = metal && count.saturating_mul(cols).saturating_mul(d) >= DISPATCH;
                if dispatch {
                    dense(query, &k.data[base..end], &mut scores.data, d, true)?;
                } else if !metal {
                    let keys = Matrix {
                        cells: &k.data[base..end],
                        k: d,
                        transposed: true,
                    };
                    product(query, keys, &mut scores.data);
                }
                for (i, row) in scores.data.chunks_mut(cols).enumerate() {
                    let visible = start + first + i + 1;
                    for (j, s) in row[..visible].iter_mut().enumerate() {
                        if metal && !dispatch {
                            let y = base + j * d;
                            *s = lanes(&query[i * d..(i + 1) * d], &k.data[y..y + d]);
                        }
                        *s *= scale;
                    }
                    row[visible..].fill(f32::NEG_INFINITY);
                }
                scores.softmax()?;
                if dispatch {
                    dense(&scores.data, &v.data[base..end], output, cols, false)?;
                    continue;
                }
                if !metal {
                    let values = Matrix {
                        cells: &v.data[base..end],
                        k: cols,
                        transposed: false,
                    };
                    product(&scores.data, values, output);
                    continue;
                }
                for (result, row) in output.chunks_mut(d).zip(scores.data.chunks(cols)) {
                    for (p, values) in row.iter().zip(v.data[base..end].chunks(d)) {
                        for (z, w) in result.iter_mut().zip(values) {
                            *z += p * w
                        }
                    }
                }
            }
        }
        Array {
            shape: q.shape,
            data: out,
        }
        .output()
    }
}

#[cfg(test)]
mod cache_tests {
    use super::*;
    fn block(h: usize, n: usize, data: Vec<f32>) -> Value {
        Array {
            shape: vec![h, n, 1],
            data,
        }
        .output()
        .unwrap()
    }
    #[test]
    fn incremental_grouped_attention_preserves_head_and_token_order() {
        let mut cache = KvCache {
            count: 2,
            ..Default::default()
        };
        for (step, vals, expected) in [
            (
                0,
                vec![1., 3., 4., 8.],
                vec![1., 2., 1., 2., 4., 6., 4., 6.],
            ),
            (1, vec![5., 12.], vec![3., 3., 8., 8.]),
            (2, vec![7., 16.], vec![4., 4., 10., 10.]),
        ] {
            let n = vals.len() / 2;
            cache.count = n;
            cache.cursor = 0;
            let xs = [
                block(4, n, vec![0.; 4 * n]),
                block(2, n, vec![0.; 2 * n]),
                block(2, n, vals),
                Value::Integer(0),
            ];
            let result = cache.evaluate(&xs, false, 1).unwrap();
            let actual = Array::read(&result).unwrap();
            for (a, b) in actual.data.iter().zip(expected) {
                assert!((a - b).abs() < 1e-5, "step {step}")
            }
            assert!(cache.evaluate(&xs, false, 1).is_err());
            cache.position += n;
        }
    }
    #[test]
    fn truncated_cache_matches_one_that_never_saw_the_suffix() {
        let feed = |cache: &mut KvCache, vals: Vec<f32>| {
            let n = vals.len() / 2;
            cache.count = n;
            cache.cursor = 0;
            let xs = [
                block(4, n, vec![1.; 4 * n]),
                block(2, n, vals.clone()),
                block(2, n, vals),
                Value::Integer(0),
            ];
            let out = Array::read(&cache.evaluate(&xs, false, 1).unwrap()).unwrap();
            cache.position += n;
            out.data
        };
        let mut long = KvCache::default();
        feed(&mut long, vec![1., 2., 3., 4., 5., 6.]);
        feed(&mut long, vec![9., 9.]);
        long.truncate(2);
        let mut short = KvCache::default();
        feed(&mut short, vec![1., 2., 4., 5.]);
        assert_eq!(long.position, 2);
        assert_eq!(long.layers[0].0.data, short.layers[0].0.data);
        assert_eq!(
            feed(&mut long, vec![7., 8.]),
            feed(&mut short, vec![7., 8.])
        );
        long.truncate(0);
        assert!(long.layers.is_empty() && long.position == 0);
    }
}

#[cfg(test)]
#[test]
fn argmax_keeps_the_first_of_equal_values() {
    for n in [1, 15, 16, 17, 100] {
        for at in 0..n {
            let mut data = vec![-2.; n];
            data[at] = -1.;
            data[n - 1] = -1.;
            assert_eq!(first_max(&data), at);
        }
    }
    assert!(finite(&[0.; 2000]));
    let mut data = vec![0.; 2000];
    data[1500] = f32::NAN;
    assert!(!finite(&data));
}

#[cfg(all(test, feature = "metal", target_os = "macos"))]
#[test]
#[ignore = "requires live Metal"]
fn dense_metal_matches_cpu() {
    let a = Array {
        shape: vec![2, 2, 3],
        data: (0..12).map(|i| i as f32 / 7.).collect(),
    };
    let b = Array {
        shape: vec![3, 2],
        data: vec![1., 2., 3., 4., 5., 6.],
    };
    let cpu = matmul(&a, &b, false).unwrap();
    let gpu = matmul(&a, &b, true).unwrap();
    for (x, y) in cpu.data.iter().zip(gpu.data) {
        assert!((x - y).abs() < 0.00001)
    }
    let make = || Array {
        shape: a.shape.clone(),
        data: a.data.clone(),
    };
    let run = |m| {
        Array::read(&attention(make(), make(), make(), m).unwrap())
            .unwrap()
            .data
    };
    for (x, y) in run(false).iter().zip(run(true)) {
        assert!((x - y).abs() < 0.00001)
    }
}

#[cfg(all(test, feature = "metal", target_os = "macos"))]
#[test]
#[ignore = "requires live Metal"]
fn mapped_projection_reads_the_checkpoint_in_place() {
    use ebo_binary::{Archive, Bytes, DType};
    let make = |dtype: &str, shape: [usize; 2]| {
        let values: Vec<_> = (0..shape[0] * shape[1])
            .map(|i| Scalar::Float((i as f64 * 0.7).sin()))
            .collect();
        let dtype: DType = dtype.parse().unwrap();
        Tensor::from_values(dtype, shape.to_vec(), &values).unwrap()
    };
    // Neither width is a multiple of four or sixteen.
    let stored = std::collections::BTreeMap::from([
        ("a.pad".to_string(), make("Float32", [1, 1])),
        ("bf16".to_string(), make("BFloat16", [37, 23])),
        ("f32".to_string(), make("Float32", [37, 23])),
    ]);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("w.safetensors");
    let raw = Archive::encode(&stored, Default::default()).unwrap();
    std::fs::write(&path, raw.as_slice()).unwrap();
    let archive = Archive::decode(Bytes::snapshot(&path).unwrap()).unwrap();
    let files = ModelCache::new([&archive], 0);
    let mut calls = 0;
    for name in ["bf16", "f32"] {
        let w = &archive.tensors()[name];
        for m in [1, 2, 8, 9, 19] {
            let input = |k: usize| {
                Array {
                    shape: vec![m, k],
                    data: (0..m * k).map(|i| (i as f32 * 0.31).cos()).collect(),
                }
                .output()
                .unwrap()
            };
            let x = input(23);
            let cpu = Array::read(&project(&x, w, false, None).unwrap()).unwrap();
            let gpu = Array::read(&project(&x, w, true, Some(&files)).unwrap()).unwrap();
            let y = input(37);
            let dense = Value::Dense(Box::new(w.clone()));
            let cpu2 = weighted(&y, &dense, false, None).unwrap();
            let gpu2 = weighted(&y, &dense, true, Some(&files)).unwrap();
            calls += 2;
            assert_eq!(files.report()["projectedInPlace"], calls);
            for (a, b) in [(cpu, gpu), (cpu2, gpu2)] {
                assert_eq!(a.shape, b.shape);
                for (x, y) in a.data.iter().zip(&b.data) {
                    assert!((x - y).abs() < 1e-5, "{name} {m}: {x} {y}")
                }
            }
        }
    }
    let x = Array {
        shape: vec![2, 23],
        data: (0..46).map(|i| (i as f32 * 0.31).cos()).collect(),
    }
    .output()
    .unwrap();
    // A header of odd length would leave every weight at an odd address. The
    // snapshot realigns the payload without changing the file's bytes or hash.
    let mut shifted = raw.as_slice().to_vec();
    let header = u64::from_le_bytes(shifted[..8].try_into().unwrap()) + 1;
    shifted[..8].copy_from_slice(&header.to_le_bytes());
    shifted.insert(7 + header as usize, b' ');
    std::fs::write(&path, &shifted).unwrap();
    let snapshot = Bytes::snapshot(&path).unwrap();
    assert_eq!(snapshot.as_slice(), shifted);
    assert_eq!(snapshot.sha256(), ebo_binary::digest(&shifted));
    let odd = Archive::decode(snapshot).unwrap();
    let realigned = ModelCache::new([&odd], 0);
    let gpu = project(&x, &odd.tensors()["f32"], true, Some(&realigned)).unwrap();
    assert_eq!(realigned.report()["projectedInPlace"], 1);
    let gpu = Array::read(&gpu).unwrap();
    // Under another name the same file keeps its odd offsets. Each matrix is
    // uploaded once, and only while the budget lasts.
    let path = dir.path().join("w.bin");
    std::fs::write(&path, &shifted).unwrap();
    let odd = Archive::decode(Bytes::snapshot(&path).unwrap()).unwrap();
    let w = &odd.tensors()["f32"];
    let cpu = Array::read(&project(&x, w, false, None).unwrap()).unwrap();
    for (a, b) in cpu.data.iter().zip(&gpu.data) {
        assert!((a - b).abs() < 1e-5)
    }
    for (limit, copies) in [(w.byte_len(), 2), (w.byte_len() - 1, 0)] {
        let files = ModelCache::new([&odd], limit);
        for _ in 0..2 {
            let gpu = project(&x, w, true, Some(&files)).unwrap();
            for (a, b) in cpu.data.iter().zip(Array::read(&gpu).unwrap().data) {
                assert!((a - b).abs() < 1e-5)
            }
        }
        let report = files.report();
        assert_eq!(report["projectedInPlace"], 0);
        assert_eq!(report["projectedFromCopies"], copies);
        assert_eq!(report["reservedBytes"], if copies > 0 { limit } else { 0 });
    }
    // An owned tensor is not part of the archive and takes the copying path.
    let owned = make("Float32", [37, 23]);
    let x = Array {
        shape: vec![2, 23],
        data: vec![0.5; 46],
    }
    .output()
    .unwrap();
    project(&x, &owned, true, Some(&files)).unwrap();
    assert_eq!(files.report()["projectedInPlace"], calls);
}

#[test]
fn vector_lanes_cover_the_tail() {
    for n in [0, 1, 15, 16, 17, 40] {
        let a: Vec<_> = (0..n).map(|i| i as f32).collect();
        let expected: f32 = a.iter().map(|v| v * v).sum();
        assert_eq!(lanes(&a, &a), expected);
    }
}

/// Symmetric per-output-channel quantization. The stored layout is [out, in].
pub fn quantize_rows(weight: &Tensor, transpose: bool) -> Result<(Tensor, Tensor)> {
    let mut a = Array::read(&Value::Dense(Box::new(weight.clone())))?;
    if a.shape.len() != 2 || a.data.iter().any(|v| !v.is_finite()) {
        return Err("expected finite matrix".into());
    }
    if transpose {
        a = a.transpose(0, 1)?
    }
    let mut bytes = Vec::with_capacity(a.data.len());
    let mut scales = vec![];
    for row in a.data.chunks(a.shape[1]) {
        let peak = row.iter().map(|x| x.abs()).fold(0., f32::max);
        let scale = if peak == 0. {
            1.
        } else {
            (peak / 127.).max(f32::from_bits(1))
        };
        scales.push(Scalar::Float(scale.into()));
        bytes.extend(
            row.iter()
                .map(|x| (x / scale).round().clamp(-127., 127.) as i8 as u8),
        );
    }
    Ok((
        Tensor::new("Int8".parse()?, a.shape, bytes.into())?,
        Tensor::from_values("Float32".parse()?, vec![scales.len()], &scales)?,
    ))
}
fn int8_linear(mut x: Array, w: &Tensor, s: Array) -> Result<Value> {
    #[cfg(feature = "decoder-profile")]
    let _int8 = crate::decoder_profile::span("int8", 0);

    let &[out, k] = w.shape() else {
        return Err("expected int8 matrix".into());
    };
    size(w.shape())?;
    if w.dtype().to_string() != "Int8"
        || x.last()? != k
        || s.shape != [out]
        || s.data.iter().any(|v| !v.is_finite() || *v <= 0.)
    {
        return Err("expected Int8[out,in] with positive row scales and matching input".into());
    }
    *x.shape.last_mut().unwrap() = out;
    let mut data = vec![0.; size(&x.shape)?];
    let bytes = w.bytes();
    let weights = Matrix {
        cells: bytes.as_slice().as_chunks::<1>().0,
        k,
        transposed: true,
    };
    product(&x.data, weights, &mut data);
    for y in data.chunks_exact_mut(out) {
        for (z, scale) in y.iter_mut().zip(&s.data) {
            *z *= scale
        }
    }
    Array {
        data,
        shape: x.shape,
    }
    .output()
}
#[test]
fn int8_projection_roundtrip() {
    let Value::Dense(w) = (Array {
        shape: vec![2, 3],
        data: vec![1., 0., -2., -1., 0., 1.],
    })
    .output()
    .unwrap() else {
        unreachable!()
    };
    let (q, s) = quantize_rows(&w, true).unwrap();
    assert_eq!(q.bytes().as_slice().len(), 6);
    let run = |scales| {
        int8_linear(
            Array {
                shape: vec![1, 2],
                data: vec![2., 1.],
            },
            &q,
            scales,
        )
    };
    let result = run(Array::read(&Value::Dense(Box::new(s))).unwrap()).unwrap();
    let y = Array::read(&result).unwrap();
    assert_eq!(y.shape, [1, 3]);
    for (v, e) in y.data.iter().zip([1., 0., -3.]) {
        assert!((v - e).abs() < 0.01)
    }
    assert!(
        run(Array {
            shape: vec![3],
            data: vec![0.; 3]
        })
        .is_err()
    )
}

/// Stateless SplitMix64 draw. Equal logits retain ascending token order.
fn sample_token(x: Array, temp: f32, k: usize, p: f32, seed: u64) -> Result<usize> {
    if x.shape.len() != 1
        || x.data.iter().any(|v| !v.is_finite())
        || !temp.is_finite()
        || temp < 0.
        || !(p > 0. && p <= 1.)
    {
        return Err(
            "expected finite logits vector, nonnegative temperature and 0 < top-p <= 1".into(),
        );
    }
    let order = |&i: &usize, &j: &usize| {
        let (a, b) = (x.data[i], x.data[j]);
        b.partial_cmp(&a).unwrap().then(i.cmp(&j))
    };
    if temp == 0. || k == 1 {
        return (0..x.data.len()).min_by(order).ok_or("empty logits".into());
    }
    let mut ids: Vec<_> = (0..x.data.len()).collect();
    // Only the k best need sorting, which matters for a large vocabulary.
    if k > 0 && k < ids.len() {
        ids.select_nth_unstable_by(k - 1, order);
        ids.truncate(k)
    }
    ids.sort_unstable_by(order);
    let max = x.data[ids[0]] as f64;
    let mut sum = 0.;
    let cumulative: Vec<_> = ids
        .iter()
        .map(|&i| {
            sum += ((x.data[i] as f64 - max) / temp as f64).exp();
            sum
        })
        .collect();
    let last = cumulative.partition_point(|&v| v < sum * p as f64);
    let mut z = seed.wrapping_add(0x9e3779b97f4a7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
    let u = ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 53) as f64;
    let draw = u * cumulative[last];
    Ok(ids[cumulative[..=last]
        .partition_point(|&v| v <= draw)
        .min(last)])
}
#[test]
fn seeded_sampling_filters_and_replays() {
    let draw = |t, k, p, i| {
        sample_token(
            Array {
                shape: vec![3],
                data: vec![1., 2., 2.],
            },
            t,
            k,
            p,
            i,
        )
    };
    let mut seen = [false; 3];
    for i in 0..64 {
        let id = draw(1., 2, 1., i).unwrap();
        assert_eq!(draw(1., 2, 1., i).unwrap(), id);
        seen[id] = true;
        assert_eq!(draw(0., 0, 1., i).unwrap(), 1);
        assert_eq!(draw(1., 0, 0.4, i).unwrap(), 1);
        assert_eq!(draw(1., 1, 1., i).unwrap(), 1);
    }
    assert_eq!(seen, [false, true, true]);
    assert!(draw(-1., 0, 1., 0).is_err());
    assert!(draw(1., 0, 0., 0).is_err())
}

impl Engine<'_> {
    pub fn set_fusion(&mut self, enabled: bool) {
        self.fusion = enabled
    }
    pub(super) fn record_plan(&mut self, name: &str) {
        *self.dense_plans.entry(name.into()).or_default() += 1;
    }
    pub fn dense_plans(&self) -> &std::collections::BTreeMap<String, usize> {
        &self.dense_plans
    }
}
fn biased(xs: &[Value], metal: bool, files: Option<&ModelCache>) -> Result<Value> {
    #[cfg(feature = "decoder-profile")]
    let _bias = crate::decoder_profile::span("bias", 0);

    let mut a = weighted(&xs[1], &xs[2], metal, files)?;
    let bias = Array::read(&xs[0])?;
    for row in a.data.chunks_mut(bias.data.len()) {
        for (x, b) in row.iter_mut().zip(&bias.data) {
            *x += b
        }
    }
    a.output()
}
/// x @ w for rank-two operands, reading w in place when it is a checkpoint
/// matrix that Metal can address.
fn weighted(x: &Value, w: &Value, metal: bool, files: Option<&ModelCache>) -> Result<Array> {
    let x = Array::read(x)?;
    if let (true, Some(files), Value::Dense(t), &[m, k]) = (metal, files, w, x.shape.as_slice())
        && let &[rows, n] = t.shape()
        && rows == k
    {
        size(t.shape())?;
        let shape = vec![m, n];
        let mut data = vec![0.; size(&shape)?];
        if files.project(t, &x.data, &mut data, false)? {
            return Ok(Array { shape, data });
        }
    }
    if let (false, Value::Dense(t)) = (metal, w)
        && let Some(z) = stored(&x, t, false)?
    {
        return Ok(z);
    }
    matmul(&x, &Array::read(w)?, metal)
}
/// Minimize dispatch count under a 32 KiB score scratch target, then
/// minimize scratch at equal dispatch count. Keep Metal dispatches whole.
fn schedule(n: usize, cols: usize, enabled: bool, metal: bool) -> usize {
    if !enabled || metal || n <= 1 {
        return n.max(1);
    }
    (1..=n.min((8192 / cols).max(1)))
        .min_by_key(|&rows| (n.div_ceil(rows), rows))
        .unwrap()
}
#[cfg(test)]
mod plan_tests {
    use super::*;
    #[test]
    fn choose_tiles_and_match_reference() {
        assert_eq!(schedule(512, 512, true, false), 16);
        assert_eq!(schedule(512, 512, true, true), 512);
        assert_eq!(schedule(512, 512, false, false), 512);
        let a = Array {
            shape: vec![2, 7, 3],
            data: (0..42).map(|i| (i as f32).sin()).collect(),
        }
        .output()
        .unwrap();
        let run = |rows| {
            KvCache {
                count: 7,
                ..Default::default()
            }
            .evaluate(
                &[a.clone(), a.clone(), a.clone(), Value::Integer(0)],
                false,
                rows,
            )
            .unwrap()
        };
        let Value::Dense(expected) = run(7) else {
            unreachable!()
        };
        for i in 1..7 {
            let Value::Dense(actual) = run(i) else {
                unreachable!()
            };
            assert_eq!(actual, expected)
        }
    }
}
