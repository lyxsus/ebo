//! A local acyclic graph of typed array operations. Edges are arena indices.
//! Derivatives append ordinary nodes so a surrounding derivative can see them.
use super::super::{
    Value,
    array::{Array, Layout, Product, Result},
    weights::Weight,
};
use crate::{exact::Op, tensor::Precision};
use std::{cell::RefCell, rc::Rc};

#[derive(Clone)]
pub(in crate::program) struct Tape(Rc<RefCell<Arena>>, super::Kernels);
impl Default for Tape {
    fn default() -> Self {
        Self::new(super::Kernels::default())
    }
}
struct Arena {
    kernels: super::Kernels,
    cells: usize,
    nodes: Vec<(Array, Rule)>,
}
impl Drop for Arena {
    fn drop(&mut self) {
        self.kernels.release(self.cells)
    }
}
#[derive(Clone)]
pub struct Var {
    pub(super) tape: Tape,
    pub(super) id: usize,
}
#[derive(Clone, Copy, Debug)]
pub(super) enum Unary {
    Neg,
    Exp,
    Log,
    Sqrt,
    Sin,
    Cos,
    Tanh,
    Erf,
    Sigmoid,
    Relu,
}
#[derive(Clone)]
pub(super) enum Rule {
    Leaf,
    Replay(usize, usize, usize, ebo_syntax::Node),
    Alias(usize),
    Route {
        parent: usize,
        ids: Rc<[usize]>,
        scatter: bool,
    },
    Unary(usize, Unary),
    Binary(usize, usize, Op),
    Matmul(usize, usize),
    Mean(Rc<super::batch::Block>),
    Partial(Rc<super::batch::Block>),
    Second(Rc<[usize]>),
    Affine(usize, Rc<Weight>, bool),
    Stack(Rc<[usize]>),
    Solve(usize, usize, Option<f64>),
}
impl Rule {
    pub fn parents(&self) -> Vec<usize> {
        match *self {
            Self::Leaf => vec![],
            Self::Mean(ref batch) | Self::Partial(ref batch) => batch.inputs.to_vec(),
            Self::Second(ref ids) => ids.to_vec(),
            Self::Replay(a, ..)
            | Self::Alias(a)
            | Self::Affine(a, _, _)
            | Self::Unary(a, _)
            | Self::Route { parent: a, .. } => vec![a],
            Self::Stack(ref ids) => ids.to_vec(),
            Self::Binary(a, b, _) | Self::Matmul(a, b) | Self::Solve(a, b, _) => vec![a, b],
        }
    }
}

impl Tape {
    pub(super) fn new(kernels: super::Kernels) -> Self {
        Self(
            Rc::new(RefCell::new(Arena {
                kernels: kernels.clone(),
                nodes: vec![],
                cells: 0,
            })),
            kernels,
        )
    }
    pub fn get(&self, id: usize) -> Var {
        Var {
            tape: self.clone(),
            id,
        }
    }
    pub fn same(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
    pub(super) fn next(&self) -> usize {
        self.0.borrow().nodes.len()
    }
    pub(super) fn push(&self, x: Array, rule: Rule) -> Result<Var> {
        let mut t = self.0.borrow_mut();
        let extra = match &rule {
            Rule::Route { ids, .. } | Rule::Stack(ids) => ids.len(),
            _ => 0,
        };
        let limit = super::super::gradient_cells();
        if t.nodes.len() >= (limit / 256).max(65_536) || t.cells + x.data.len() + extra > limit {
            return Err(full());
        }
        self.1.reserve(x.data.len() + extra)?;
        t.cells += x.data.len() + extra;
        let id = t.nodes.len();
        t.nodes.push((x, rule));
        Ok(self.get(id))
    }
    pub fn literal(&self, array: Array) -> Result<Var> {
        self.push(array, Rule::Leaf)
    }
    pub fn read(&self, v: &Value, p: Precision) -> Result<Var> {
        if let Value::Tracked(x) = v {
            if !self.same(&x.tape) {
                return Err("differentiation scope mismatch".into());
            }
            Ok(*x.clone())
        } else {
            // A typed scalar is already rounded. Only untyped numeric
            // constants inherit the precision of the surrounding expression.
            let p = if let Value::Float(f) = v {
                f.precision()
            } else {
                p
            };
            self.literal(Array::read(v, p)?)
        }
    }
    pub fn scalar(&self, p: Precision, v: f64) -> Result<Var> {
        self.literal(Array::new(Layout::plain(vec![], p)?, vec![v])?)
    }
}

impl Var {
    pub(super) fn rule(&self) -> Rule {
        self.tape.0.borrow().nodes[self.id].1.clone()
    }
    pub(super) fn array(&self) -> Array {
        self.tape.0.borrow().nodes[self.id].0.clone()
    }
    pub(in crate::program) fn layout(&self) -> Layout {
        self.array().layout
    }
    pub fn primal(&self) -> Result<Value> {
        self.array().value()
    }
    // Preserve quantized bits exactly. The caller selected the identity
    // surrogate explicitly, so this edge passes the cotangent unchanged.
    pub(super) fn surrogate(&self, primal: Array) -> Result<Self> {
        if self.layout() != primal.layout {
            return Err("surrogate changed the weight layout".into());
        }
        self.tape.push(primal, Rule::Alias(self.id))
    }
    pub(super) fn alias(&self) -> Result<Self> {
        self.tape.push(self.array(), Rule::Alias(self.id))
    }
    pub(super) fn scalar(&self, v: f64) -> Result<Self> {
        self.tape.scalar(self.layout().p, v)
    }
    pub(super) fn full(&self, v: f64) -> Result<Self> {
        self.tape.literal(self.array().map(|_| v)?)
    }
    pub(super) fn route(&self, out: Layout, ids: Rc<[usize]>, scatter: bool) -> Result<Self> {
        let a = self.array();
        let x = if scatter {
            if ids.len() != a.data.len() {
                return Err("one scatter index required per incoming element".into());
            }
            let mut values = vec![0.; out.len()];
            for (&i, &x) in ids.iter().zip(a.data.iter()) {
                let at = values.get_mut(i).ok_or("scatter index out of bounds")?;
                *at = out.p.round(*at + x)
            }
            Array::new(out, values)?
        } else {
            a.gather(out, &ids)?
        };
        self.tape.push(
            x,
            Rule::Route {
                parent: self.id,
                ids,
                scatter,
            },
        )
    }
    pub(super) fn reindex(&self, out: Layout, ids: Vec<usize>) -> Result<Self> {
        if self.layout() == out && ids.iter().copied().eq(0..out.len()) {
            return Ok(self.clone());
        }
        self.route(out, ids.into(), false)
    }
    pub(super) fn reshape(&self, out: Layout) -> Result<Self> {
        if self.layout().len() != out.len() {
            return Err("reshape size mismatch".into());
        }
        let ids = (0..out.len()).collect();
        self.reindex(out, ids)
    }
    pub(in crate::program) fn align(&self, out: &Layout) -> Result<Self> {
        if self.layout() == *out {
            return Ok(self.clone());
        }
        self.reindex(out.clone(), self.layout().route(out)?)
    }
    pub(super) fn transpose(&self, i: usize, j: usize) -> Result<Self> {
        let (out, ids) = self.layout().transpose(i, j)?;
        self.reindex(out, ids)
    }
    pub(super) fn t(&self) -> Result<Self> {
        let r = self.layout().rank();
        if r < 2 {
            return Err("transpose needs two axes".into());
        }
        self.transpose(r - 2, r - 1)
    }
    pub(super) fn unary(&self, f: Unary) -> Result<Self> {
        let a = self.array();
        let x = a.map(|x| match f {
            Unary::Neg => -x,
            Unary::Exp => x.exp(),
            Unary::Log => x.ln(),
            Unary::Sqrt => x.sqrt(),
            Unary::Sin => x.sin(),
            Unary::Cos => x.cos(),
            Unary::Tanh => x.tanh(),
            Unary::Erf => libm::erf(x),
            Unary::Sigmoid if x < 0. => x.exp() / (1. + x.exp()),
            Unary::Sigmoid => 1. / (1. + (-x).exp()),
            Unary::Relu => x.max(0.),
        })?;
        self.tape.push(x, Rule::Unary(self.id, f))
    }
    pub(super) fn binary(&self, rhs: &Self, op: Op) -> Result<Self> {
        if !self.tape.same(&rhs.tape) {
            return Err("differentiation scope mismatch".into());
        }
        let layout = self.layout().broadcast(&rhs.layout())?;
        let (a, b) = (self.align(&layout)?, rhs.align(&layout)?);
        let data = a.array().binary(&b.array(), &op)?;
        self.tape.push(data, Rule::Binary(a.id, b.id, op))
    }
    pub(super) fn add(&self, b: &Self) -> Result<Self> {
        self.binary(b, Op::Add)
    }
    pub(super) fn sub(&self, b: &Self) -> Result<Self> {
        self.binary(b, Op::Sub)
    }
    pub(super) fn mul(&self, b: &Self) -> Result<Self> {
        self.binary(b, Op::Mul)
    }
    pub(super) fn div(&self, b: &Self) -> Result<Self> {
        self.binary(b, Op::Div)
    }
    pub(super) fn scale(&self, c: f64) -> Result<Self> {
        self.mul(&self.scalar(c)?)
    }
    pub(super) fn product(&self, b: &Self) -> Result<Self> {
        let plan = Product::new(&self.layout(), &b.layout())?;
        let left = self.reindex(plan.a, plan.left)?;
        let right = b.reindex(plan.b, plan.right)?;
        let mut full = left.layout();
        let r = full.rank() - 1;
        full.shape[r] = right.layout().shape[r];
        full.axes[r] = right.layout().axes[r].clone();
        left.matmul(&right, full)?.reshape(plan.output)
    }
    pub(super) fn stack(&self, outer: &Layout, rows: &[Self]) -> Result<Self> {
        let l = self.layout();
        let mut shape = outer.shape.clone();
        shape.extend(&l.shape);
        let mut axes = outer.axes.clone();
        axes.extend(l.axes);
        let out = Layout::new(shape, axes, l.p)?;
        if rows.len() != outer.len() {
            return Err("incomplete Jacobian block".into());
        }
        let mut values = Vec::with_capacity(out.len());
        let mut parents = Vec::with_capacity(rows.len());
        for row in rows {
            values.extend_from_slice(&row.array().data);
            parents.push(row.id);
        }
        self.tape
            .push(Array::new(out, values)?, Rule::Stack(parents.into()))
    }
    /// Trace the well-conditioned equation A Y = B. Both sides use
    /// matrices internally, even for a single right hand side.
    pub(super) fn solve(&self, rhs: &Self, rcond: Option<f64>) -> Result<Self> {
        let (a, mut b) = (self.layout(), rhs.layout());
        if a.rank() != 2 || !matches!(b.rank(), 1 | 2) {
            return Err("solve needs a matrix and one or more right-hand sides".into());
        }
        let vector = b.rank() == 1;
        b.axes[0] = a.axes[0].clone();
        let rhs = rhs.align(&b)?;
        let rhs = if vector {
            b.shape.push(1);
            b.axes.push(None);
            rhs.reshape(b)?
        } else {
            rhs
        };
        let solution =
            super::super::linalg::factor("solve", self.array(), Some(&rhs.primal()?), rcond)?;
        let y = self.tape.push(
            Array::read(&solution, a.p)?,
            Rule::Solve(self.id, rhs.id, rcond),
        )?;
        if !vector {
            return Ok(y);
        }
        let mut out = y.layout();
        out.shape.pop();
        out.axes.pop();
        y.reshape(out)
    }
    /// Align only the activation. Its route supplies the inverse key
    /// permutation to the pullback, without copying/reordering the codes.
    pub(super) fn affine(&self, w: &Rc<Weight>, reverse: bool) -> Result<Self> {
        let mut l = self.layout();
        let layout = w.layout();
        let i = usize::from(!reverse);
        if l.shape.last() != Some(&layout.shape[i]) || l.p != layout.p {
            return Err(format!(
                "affine projection expects Float32 input with last axis {}",
                layout.shape[i]
            ));
        }
        *l.axes.last_mut().unwrap() = layout.axes[i].clone();
        let a = self.align(&l)?;
        let kernels = &self.tape.1;
        let (y, uploaded, scratch) = w.affine_product(&a.array(), reverse, kernels.metal)?;
        if uploaded {
            kernels.upload();
        }
        kernels.note(scratch, true);
        self.tape.push(y, Rule::Affine(a.id, w.clone(), reverse))
    }
    pub(super) fn matmul(&self, b: &Self, out: Layout) -> Result<Self> {
        let x = self.tape.1.matmul(&self.array(), &b.array(), out)?;
        self.tape.push(x, Rule::Matmul(self.id, b.id))
    }
}

pub(super) fn full() -> String {
    format!(
        "differentiation keeps more than {} numbers. Put --gradient-cells N before the command to allow more",
        super::super::gradient_cells()
    )
}
