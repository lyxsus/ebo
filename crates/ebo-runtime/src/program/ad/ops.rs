//! Lower numerical library calls to a small differentiable vocabulary.
use super::{
    super::{
        Value,
        array::{Array, Layout, Result},
        binary, labeled,
        neural::LIMIT,
    },
    graph::{Unary, Var},
    operands, tracked,
};

impl Var {
    pub(in crate::program) fn total(&self, mean: bool) -> Result<Self> {
        let l = self.layout();
        if mean && l.len() == 0 {
            return Err("mean of an empty tensor".into());
        }
        let mut sorted = l.clone();
        sorted.axes = l
            .axes
            .iter()
            .map(labeled::canonical)
            .collect::<Result<_>>()?;
        let x = self.align(&sorted)?;
        let sum = x.route(Layout::plain(vec![], l.p)?, vec![0; l.len()].into(), true)?;
        if mean {
            sum.div(&sum.scalar(l.len() as f64)?)
        } else {
            Ok(sum)
        }
    }
    fn last_shape(&self) -> Result<(Layout, usize)> {
        let mut l = self.layout();
        let n = l.shape.last_mut().ok_or("expected a feature axis")?;
        if *n == 0 {
            return Err("empty feature axis".into());
        }
        let width = std::mem::replace(n, 1);
        *l.axes.last_mut().unwrap() = None;
        Ok((l, width))
    }
    pub(in crate::program) fn last_sum(&self, mean: bool) -> Result<Self> {
        let (l, n) = self.last_shape()?;
        let ids = (0..self.layout().len()).map(|i| i / n).collect::<Vec<_>>();
        let y = self.route(l, ids.into(), true)?;
        if mean {
            y.div(&y.scalar(n as f64)?)
        } else {
            Ok(y)
        }
    }
    pub(in crate::program) fn shifted(&self) -> Result<Self> {
        let (l, n) = self.last_shape()?;
        // Subtract a detached per-row maximum. All downstream uses are
        // translation invariant (softmax and log-softmax).
        let maxima = self
            .array()
            .data
            .chunks_exact(n)
            .map(|row| row.iter().copied().fold(f64::NEG_INFINITY, f64::max))
            .collect();
        self.sub(&self.tape.literal(Array::new(l, maxima)?)?)
    }
    pub(in crate::program) fn softmax(&self) -> Result<Self> {
        let e = self.shifted()?.unary(Unary::Exp)?;
        e.div(&e.last_sum(false)?)
    }
    fn causal_softmax(&self) -> Result<Self> {
        let l = self.layout();
        let (rows, n) = self.last_shape()?;
        if l.rank() < 2 || l.shape[l.rank() - 2] != n {
            return Err("causal mask expects square score matrices".into());
        }
        if l.axes[l.rank() - 2] != l.axes[l.rank() - 1] {
            return Err("causal score axes need the same ordered keys".into());
        }
        // Never put -infinity on a differentiable tape. Mask the
        // operands before subtraction, then exclude masked exponentials.
        let mask = (0..l.len())
            .map(|i| f64::from(i % n <= i / n % n))
            .collect();
        let mask = self.tape.literal(Array::new(l, mask)?)?;
        let peaks = self
            .array()
            .data
            .chunks_exact(n)
            .enumerate()
            .map(|(i, row)| {
                row[..=i % n]
                    .iter()
                    .copied()
                    .fold(f64::NEG_INFINITY, f64::max)
            })
            .collect();
        let max = self.tape.literal(Array::new(rows, peaks)?)?;
        let shifted = self.mul(&mask)?.sub(&max.mul(&mask)?)?;
        let exp = shifted.unary(Unary::Exp)?.mul(&mask)?;
        exp.div(&exp.last_sum(false)?)
    }
    pub(in crate::program) fn gather(
        &self,
        axis: usize,
        ids: &[usize],
        squeeze: bool,
    ) -> Result<Self> {
        let mut layout = self.layout();
        let n = *layout.shape.get(axis).ok_or("gather axis out of bounds")?;
        if ids.iter().any(|&i| i >= n) {
            return Err("gather index out of bounds".into());
        }
        let stride = ebo_binary::elements(&layout.shape[axis + 1..])?;
        if squeeze {
            layout.shape.remove(axis);
            layout.axes.remove(axis);
        } else {
            layout.shape[axis] = ids.len();
            // Repeated destinations have occurrence identity, not unique keys.
            layout.axes[axis] = None;
        }
        let out = Layout::new(layout.shape, layout.axes, layout.p)?;
        let route = (0..out.len())
            .map(|i| {
                let q = i / stride;
                (q / ids.len() * n + ids[q % ids.len()]) * stride + i % stride
            })
            .collect();
        self.reindex(out, route)
    }
    fn scatter_rows(&self, ids: &[usize], n: usize) -> Result<Self> {
        let mut l = self.layout();
        if l.shape.first() != Some(&ids.len()) {
            return Err("each incoming row requires one scatter index".into());
        }
        if ids.iter().any(|&i| i >= n) {
            return Err("scatter index out of bounds".into());
        }
        let stride = ebo_binary::elements(&l.shape[1..])?;
        l.shape[0] = n;
        l.axes[0] = None;
        let target = Layout::new(l.shape, l.axes, l.p)?;
        let route = (0..self.layout().len())
            .map(|i| ids[i / stride] * stride + i % stride)
            .collect::<Vec<_>>();
        self.route(target, route.into(), true)
    }
    fn concat(&self, b: &Self) -> Result<Self> {
        let (mut l, n) = self.last_shape()?;
        let (r, m) = b.last_shape()?;
        if l != r {
            return Err("incompatible leading dimensions".into());
        }
        *l.shape.last_mut().unwrap() = n + m;
        let out = Layout::new(l.shape, l.axes, l.p)?;
        let put = |v: &Self, width, offset| {
            let ids: Vec<usize> = (0..v.layout().len())
                .map(|i| i / width * (n + m) + offset + i % width)
                .collect();
            v.route(out.clone(), ids.into(), true)
        };
        put(self, n, 0)?.add(&put(b, m, n)?)
    }
}

pub(in crate::program) fn index(v: &Var, k: &Value) -> Result<Value> {
    if matches!(k, Value::List(_) | Value::Dense(_)) {
        return Ok(Value::Tracked(v.gather(0, &binary::indices(k)?, false)?));
    }
    let i = if let Some(Some(a)) = v.layout().axes.first() {
        let key = k.as_ground().ok_or("expected an RDF axis key")?;
        a.keys()
            .iter()
            .position(|k| *k == key)
            .ok_or("missing axis key")?
    } else {
        binary::integer(k)?
    };
    Ok(Value::Tracked(v.gather(0, &[i], true)?))
}

fn normalize(x: &Var, w: &Var, b: Option<&Var>, eps: &Var) -> Result<Var> {
    let (_, n) = x.last_shape()?;
    if w.layout().shape != [n]
        || b.is_some_and(|b| b.layout().shape != [n])
        || eps.layout().rank() != 0
        || eps.array().data[0] <= 0.
    {
        return Err("invalid normalization parameters".into());
    }
    let centered = if b.is_some() {
        x.sub(&x.last_sum(true)?)?
    } else {
        x.clone()
    };
    let scale = centered
        .mul(&centered)?
        .last_sum(true)?
        .add(eps)?
        .unary(Unary::Sqrt)?;
    let z = centered.div(&scale)?.mul(w)?;
    if let Some(b) = b { z.add(b) } else { Ok(z) }
}

pub(in crate::program) fn apply(name: &str, xs: &[Value]) -> Result<Value> {
    let (t, p) = operands(xs)?;
    let active = tracked(xs);
    let out = |v: Var| {
        if active {
            Ok(Value::Tracked(v))
        } else {
            v.primal()
        }
    };
    let arg = |i: usize| t.read(&xs[i], p);
    let x = arg(0)?;
    let l = x.layout();
    let y = match name {
        "stopGradient" => return x.primal(),
        "square" => x.mul(&x)?,
        "norm" => x.mul(&x)?.total(false)?.unary(Unary::Sqrt)?,
        "zerosLike" | "onesLike" => x.full(f64::from(name == "onesLike"))?,
        "sum" | "mean" => x.total(name == "mean")?,
        "meanLast" => x.last_sum(true)?,
        "log" => x.unary(Unary::Log)?,
        "exp" => x.unary(Unary::Exp)?,
        "sigmoid" => x.unary(Unary::Sigmoid)?,
        "sin" => x.unary(Unary::Sin)?,
        "cos" => x.unary(Unary::Cos)?,
        "erf" => x.unary(Unary::Erf)?,
        "relu" => x.unary(Unary::Relu)?,
        "tanh" => x.unary(Unary::Tanh)?,
        "sqrt" => x.unary(Unary::Sqrt)?,
        "rsqrt" => x.scalar(1.)?.div(&x.unary(Unary::Sqrt)?)?,
        "silu" => x.mul(&x.unary(Unary::Sigmoid)?)?,
        "gelu" | "geluNew" => {
            let factor = if name == "gelu" {
                x.scale(std::f64::consts::FRAC_1_SQRT_2)?
                    .unary(Unary::Erf)?
            } else {
                x.add(&x.mul(&x)?.mul(&x)?.scale(0.044715)?)?
                    .scale((2. / std::f64::consts::PI).sqrt())?
                    .unary(Unary::Tanh)?
            };
            x.scale(0.5)?.mul(&factor.add(&x.scalar(1.)?)?)?
        }
        "softmax" => x.softmax()?,
        "causalSoftmax" => x.causal_softmax()?,
        "rmsNorm" => normalize(&x, &arg(1)?, None, &arg(2)?)?,
        "layerNorm" => normalize(&x, &arg(1)?, Some(&arg(2)?), &arg(3)?)?,
        "transpose" if xs.len() == 1 => x.t()?,
        "transpose" => x.transpose(binary::integer(&xs[1])?, binary::integer(&xs[2])?)?,
        "matmul" => x.product(&arg(1)?)?,
        "addmm" => arg(1)?.product(&arg(2)?)?.add(&x)?,
        "concatLast" => x.concat(&arg(1)?)?,
        "shapeOf" => {
            return Ok(Value::List(
                l.shape.iter().map(|&d| Value::Integer(d as i64)).collect(),
            ));
        }
        "length" => {
            return Ok(Value::Integer(
                *l.shape.first().ok_or("scalar has no length")? as i64,
            ));
        }
        "reshape" => {
            if l.axes.iter().any(Option::is_some) {
                return Err("use positional before reshaping keyed data".into());
            }
            x.reshape(Layout::plain(binary::indices(&xs[1])?, p)?)?
        }
        "gather" => x.gather(
            if xs.len() == 3 {
                binary::integer(&xs[2])?
            } else {
                0
            },
            &binary::indices(&xs[1])?,
            false,
        )?,
        "scatterAdd" => x.scatter_rows(&binary::indices(&xs[1])?, binary::integer(&xs[2])?)?,
        "slice" => {
            let axis = if xs.len() == 4 {
                binary::integer(&xs[1])?
            } else {
                0
            };
            let (lo, hi) = (
                binary::integer(&xs[xs.len() - 2])?,
                binary::integer(&xs[xs.len() - 1])?,
            );
            if lo > hi || hi > *l.shape.get(axis).ok_or("slice axis out of bounds")? {
                return Err("slice out of bounds".into());
            }
            x.gather(axis, &(lo..hi).collect::<Vec<_>>(), false)?
        }
        "repeatAxis" => {
            let axis = binary::integer(&xs[2])?;
            let n = *l.shape.get(axis).ok_or("axis out of bounds")?;
            let k = binary::integer(&xs[1])?;
            if k == 0 || n > LIMIT / k {
                return Err("invalid repeat count".into());
            }
            x.gather(axis, &(0..n * k).map(|i| i / k).collect::<Vec<_>>(), false)?
        }
        "chunk" => {
            let (_, n) = x.last_shape()?;
            let k = binary::integer(&xs[1])?;
            if k == 0 || k > 65536 || !n.is_multiple_of(k) {
                return Err("chunk needs an evenly divisible feature axis".into());
            }
            let width = n / k;
            return (0..k)
                .map(|i| {
                    out(x.gather(
                        l.rank() - 1,
                        &(i * width..i * width + width).collect::<Vec<_>>(),
                        false,
                    )?)
                })
                .collect::<Result<_>>()
                .map(Value::List);
        }
        "positional" => x.reshape(Layout::plain(l.shape, p)?)?,
        "reorder" => {
            let mut layout = l;
            let i = binary::integer(&xs[1])?;
            *layout.axes.get_mut(i).ok_or("axis out of bounds")? = Some(labeled::axis(&xs[2])?);
            x.align(&layout)?
        }
        "withAxes" => {
            let Value::List(axes) = &xs[1] else {
                return Err("expected axis list".into());
            };
            let (dims, axes) = labeled::dimensions(axes)?;
            if dims != l.shape || l.axes.iter().any(Option::is_some) {
                return Err("withAxes requires matching positional data".into());
            }
            x.reshape(Layout::new(dims, axes, p)?)?
        }
        "diag" => {
            let [n] = l.shape[..] else {
                return Err("diag expects a vector".into());
            };
            let layout = Layout::new(vec![n, n], vec![l.axes[0].clone(); 2], p)?;
            x.route(
                layout,
                (0..n).map(|i| i * n + i).collect::<Vec<_>>().into(),
                true,
            )?
        }
        _ => return Err(format!("no derivative rule for {name}")),
    };
    out(y)
}
