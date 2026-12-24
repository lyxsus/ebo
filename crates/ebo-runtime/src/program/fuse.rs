//! One pass over a tree of array steps such as `a * b + c`. Each step still
//! rounds to its dtype and must stay finite, exactly as if it had produced an
//! array of its own. Anything unusual, including every failure, falls back to
//! the separate steps, which own the diagnostics.
use super::{Engine, Env, Value, tensor, transformer};
use crate::{exact::Op, tensor::Precision};
use ebo_binary::{Bytes, Tensor, elements};
use ebo_modules::Result;
use ebo_syntax::{Kind, Node, Token};
use rayon::prelude::*;

/// A value, or arithmetic on arrays that has not run yet.
enum Term {
    Value(Value),
    Step { op: Op, node: Node, args: Vec<Term> },
}

/// Deepest nesting at which arithmetic is still fused.
const DEPTH: usize = 72;

/// The innermost operands of the outermost nested arithmetic. Nothing for
/// other code, and for arithmetic nested too deeply to fuse.
pub(super) fn operands(node: &Node) -> Option<Vec<Node>> {
    fn walk(node: &Node, depth: usize, out: &mut Vec<Node>) -> Option<()> {
        let node = inner(node.clone());
        if operator(&node).is_none() {
            out.push(node);
            return Some(());
        }
        let deeper = depth.checked_sub(1)?;
        node.children().try_for_each(|n| walk(&n, deeper, out))
    }
    let mut above = node.parent();
    while above.as_ref().is_some_and(|n| n.kind() == Kind::Group) {
        above = above?.parent();
    }
    if above.is_some_and(|n| operator(&n).is_some())
        || operator(node).is_none()
        || !node.children().any(|n| operator(&inner(n)).is_some())
    {
        return None;
    }
    let mut out = vec![];
    walk(node, 32, &mut out)?;
    Some(out)
}

impl Engine<'_> {
    /// Evaluate nested arithmetic. None leaves a node that has no nested
    /// arithmetic, or a mode that observes every step, to the caller.
    pub(super) fn fuse(&mut self, env: &Env, node: &Node, op: &Token) -> Result<Option<Value>> {
        if arithmetic(op.kind()).is_none()
            || !node.children().any(|n| operator(&inner(n)).is_some())
            || !self.fusion
            // Past this depth `term` evaluates a node instead of fusing it,
            // which would come straight back here.
            || self.depth >= DEPTH
            || self.tape.is_some()
            || self.suspended > 0
            || self.demand != super::Demand::Value
        {
            return Ok(None);
        }
        let term = self.term(env, node)?;
        self.settle(env, term).map(Some)
    }

    fn term(&mut self, env: &Env, node: &Node) -> Result<Term> {
        let node = inner(node.clone());
        let Some(op) = operator(&node).filter(|_| self.depth < DEPTH) else {
            return self.eval(env, &node).map(Term::Value);
        };
        self.depth += 1;
        let args = self.operands(env, &node);
        self.depth -= 1;
        self.join(env, op, node, args?)
    }

    /// Evaluate nested arithmetic whose innermost operands are known.
    pub(super) fn fuse_ready(
        &mut self,
        env: &Env,
        node: &Node,
        values: Vec<Value>,
    ) -> Result<Value> {
        let term = self.ready(env, node, &mut values.into_iter())?;
        self.settle(env, term)
    }

    fn ready(
        &mut self,
        env: &Env,
        node: &Node,
        values: &mut std::vec::IntoIter<Value>,
    ) -> Result<Term> {
        let node = inner(node.clone());
        let Some(op) = operator(&node) else {
            return Ok(Term::Value(
                values.next().expect("a value for each operand"),
            ));
        };
        let args = node
            .children()
            .map(|n| self.ready(env, &n, values))
            .collect::<Result<_>>()?;
        self.join(env, op, node, args)
    }

    /// Operands run from left to right. A pending step settles before an
    /// operand that calls a function, so that no call overtakes its failure.
    fn operands(&mut self, env: &Env, node: &Node) -> Result<Vec<Term>> {
        let mut children = node.children();
        let mut left = self.term(env, &children.next().unwrap())?;
        let Some(rhs) = children.next() else {
            return Ok(vec![left]);
        };
        if matches!(left, Term::Step { .. }) && rhs.descendants().any(|n| !quiet(n.kind())) {
            left = Term::Value(self.settle(env, left)?);
        }
        match self.term(env, &rhs) {
            Ok(right) => Ok(vec![left, right]),
            Err(error) => {
                self.settle(env, left)?;
                Err(error)
            }
        }
    }

    fn join(&mut self, env: &Env, op: Op, node: Node, args: Vec<Term>) -> Result<Term> {
        let mut found = None;
        let fits = args.iter().all(|arg| match arg {
            Term::Value(Value::Integer(_) | Value::Float(_) | Value::Exact(_)) => true,
            _ => match (arg.precision(), found) {
                (None, _) => false,
                (p, None) => {
                    found = p;
                    true
                }
                (p, q) => p == q,
            },
        });
        if fits && found.is_some() {
            return Ok(Term::Step { op, node, args });
        }
        let mut values = Vec::with_capacity(args.len());
        for arg in args {
            values.push(self.settle(env, arg)?)
        }
        self.step(env, &node, op, values).map(Term::Value)
    }

    fn step(&mut self, env: &Env, node: &Node, op: Op, mut values: Vec<Value>) -> Result<Value> {
        if values.len() == 1 {
            return self.math_op(env, node, op, &values);
        }
        let right = values.pop().unwrap();
        self.combine(env, node, values.pop().unwrap(), right)
    }

    fn settle(&mut self, env: &Env, term: Term) -> Result<Value> {
        let Term::Step { args, .. } = &term else {
            return self.separate(env, term);
        };
        if args.iter().any(|a| matches!(a, Term::Step { .. }))
            && let Some(value) = evaluate(&term)
        {
            self.record_plan("array-steps");
            return Ok(value);
        }
        self.separate(env, term)
    }
    fn separate(&mut self, env: &Env, term: Term) -> Result<Value> {
        match term {
            Term::Value(value) => Ok(value),
            Term::Step { op, node, args } => {
                let mut values = Vec::with_capacity(args.len());
                for arg in args {
                    values.push(self.separate(env, arg)?)
                }
                self.step(env, &node, op, values)
            }
        }
    }
}

fn inner(mut node: Node) -> Node {
    while node.kind() == Kind::Group {
        node = node.first_child().unwrap()
    }
    node
}
pub(super) fn operator(node: &Node) -> Option<Op> {
    match node.kind() {
        Kind::Unary => (node.first_token()?.kind() == Kind::Minus).then_some(Op::Neg),
        Kind::Binary => arithmetic(super::expr::infix(node).kind()),
        _ => None,
    }
}
fn arithmetic(kind: Kind) -> Option<Op> {
    Some(match kind {
        Kind::Plus => Op::Add,
        Kind::Minus => Op::Sub,
        Kind::Star => Op::Mul,
        Kind::Slash => Op::Div,
        Kind::Caret => Op::Pow,
        _ => return None,
    })
}
fn quiet(kind: Kind) -> bool {
    matches!(
        kind,
        Kind::Reference
            | Kind::Literal
            | Kind::Group
            | Kind::Binary
            | Kind::Unary
            | Kind::ArgumentSlot
            | Kind::Index
            | Kind::Lookup
    )
}

impl Term {
    /// The common precision of positional arrays, which share one kernel.
    fn precision(&self) -> Option<Precision> {
        match self {
            Self::Step { args, .. } => args.iter().find_map(Self::precision),
            Self::Value(Value::Dense(t)) if t.dtype().float() => Some(if t.dtype().bits() == 64 {
                Precision::Float64
            } else {
                Precision::Float32
            }),
            _ => None,
        }
    }
}

fn evaluate(term: &Term) -> Option<Value> {
    let out = match term.precision()? {
        Precision::Float32 => build::<f32>(term)?.run()?,
        Precision::Float64 => {
            let program = build::<f64>(term)?;
            // The reference path returns a scalar here and has its own budget.
            if program.shape.is_empty()
                || program.shape.len() > 64
                || elements(&program.shape).ok()? > super::tensor_cells()
            {
                return None;
            }
            program.run()?
        }
    };
    Some(Value::Dense(Box::new(out)))
}

/// One step on positional arrays. None asks for the reference path.
pub(super) fn single<T: Element>(op: &Op, args: &[Value]) -> Option<Tensor> {
    let mut code = vec![];
    let mut leaves = vec![];
    for v in args {
        code.push(Code::Load(leaves.len()));
        leaves.push(Leaf::<T>::read(v)?);
    }
    code.push(Code::step(op, args.len())?);
    let shape = leaves[1..]
        .iter()
        .try_fold(leaves[0].shape.clone(), |s, l| broadcast(&s, &l.shape))?;
    Program {
        shape,
        leaves,
        code,
    }
    .run()
}

fn build<T: Element>(term: &Term) -> Option<Program<T>> {
    match term {
        Term::Value(v) => {
            let leaf = Leaf::read(v)?;
            Some(Program {
                shape: leaf.shape.clone(),
                leaves: vec![leaf],
                code: vec![Code::Load(0)],
            })
        }
        Term::Step { op, args, .. } => {
            let parts = args.iter().map(build::<T>).collect::<Option<Vec<_>>>()?;
            let shape = parts[1..]
                .iter()
                .try_fold(parts[0].shape.clone(), |s, p| broadcast(&s, &p.shape))?;
            let mut out = Program {
                shape,
                leaves: vec![],
                code: vec![],
            };
            for mut part in parts {
                // Run a smaller operand once instead of once per repeat.
                if part.code.len() > 1 && part.shape != out.shape {
                    let t = part.run()?;
                    part = Program {
                        shape: t.shape().to_vec(),
                        leaves: vec![Leaf::tensor(&t)?],
                        code: vec![Code::Load(0)],
                    };
                }
                let base = out.leaves.len();
                out.leaves.append(&mut part.leaves);
                out.code.extend(part.code.into_iter().map(|c| match c {
                    Code::Load(i) => Code::Load(base + i),
                    c => c,
                }));
            }
            out.code.push(Code::step(op, args.len())?);
            Some(out)
        }
    }
}

fn broadcast(a: &[usize], b: &[usize]) -> Option<Vec<usize>> {
    let rank = a.len().max(b.len());
    let at = |s: &[usize], i: usize| (i + s.len()).checked_sub(rank).map_or(1, |i| s[i]);
    (0..rank)
        .map(|i| match (at(a, i), at(b, i)) {
            (x, y) if x == y || y == 1 => Some(x),
            (1, y) => Some(y),
            _ => None,
        })
        .collect()
}

/// Postfix code over a stack of blocks.
#[derive(Clone, Copy)]
enum Code {
    Load(usize),
    Neg,
    Pos,
    Add,
    Sub,
    Mul,
    Div,
    Pow,
}
impl Code {
    fn step(op: &Op, arity: usize) -> Option<Self> {
        Some(match (op, arity) {
            (Op::Neg, 1) => Self::Neg,
            (Op::Pos, 1) => Self::Pos,
            (Op::Add, 2) => Self::Add,
            (Op::Sub, 2) => Self::Sub,
            (Op::Mul, 2) => Self::Mul,
            (Op::Div, 2) => Self::Div,
            (Op::Pow, 2) => Self::Pow,
            _ => return None,
        })
    }
}

/// A block of partial results stays in the first-level cache.
const BLOCK: usize = 512;
/// Element steps worth handing to another thread.
const GRAIN: usize = 1 << 16;
const MAX: usize = 1 << 29;

pub(super) trait Element:
    super::dense::Real
    + std::ops::Sub<Output = Self>
    + std::ops::Div<Output = Self>
    + std::ops::Neg<Output = Self>
{
    const DTYPE: &'static str;
    /// Inputs of the Float64 reference must be finite. FP32 checks results.
    const STRICT: bool;
    fn finite(self) -> bool;
    fn power(self, rhs: Self) -> Self;
    fn scalar(v: &Value) -> Option<Self>;
    fn store(values: &[Self], out: &mut [u8]);
    fn load(dtype: &str, bytes: &[u8], start: usize, out: &mut [Self]);
    fn number(v: f64) -> Self;
}
macro_rules! element {
    ($ty:ident, $width:literal, $dtype:literal, $strict:literal, $scalar:expr) => {
        impl Element for $ty {
            const DTYPE: &'static str = $dtype;
            const STRICT: bool = $strict;
            #[inline(always)]
            fn finite(self) -> bool {
                self.abs() < $ty::INFINITY
            }
            #[inline(always)]
            fn power(self, rhs: Self) -> Self {
                self.powf(rhs)
            }
            fn scalar(v: &Value) -> Option<Self> {
                ($scalar)(v)
            }
            #[inline(always)]
            fn store(values: &[Self], out: &mut [u8]) {
                for (v, b) in values.iter().zip(out.as_chunks_mut::<$width>().0) {
                    *b = v.to_le_bytes()
                }
            }
            #[inline(always)]
            fn load(dtype: &str, bytes: &[u8], start: usize, out: &mut [Self]) {
                match dtype {
                    "BFloat16" => {
                        let cells = &bytes.as_chunks::<2>().0[start..];
                        for (v, b) in out.iter_mut().zip(cells) {
                            *v = f32::from_le_bytes([0, 0, b[0], b[1]]).into()
                        }
                    }
                    _ => {
                        let cells = &bytes.as_chunks::<$width>().0[start..];
                        for (v, b) in out.iter_mut().zip(cells) {
                            *v = $ty::from_le_bytes(*b)
                        }
                    }
                }
            }
            fn number(v: f64) -> Self {
                v as $ty
            }
        }
    };
}
element!(f32, 4, "Float32", false, |v| transformer::scalar(v).ok());
element!(f64, 8, "Float64", true, |v| tensor::cast(
    v,
    Precision::Float64
)
.ok()
.map(|x| x.value()));

struct Leaf<T> {
    shape: Vec<usize>,
    dtype: &'static str,
    data: Source<T>,
}
enum Source<T> {
    Bytes(Bytes),
    Owned(Vec<T>),
}
impl<T: Element> Leaf<T> {
    fn read(v: &Value) -> Option<Self> {
        match v {
            Value::Dense(t) => Self::tensor(t),
            _ => Some(Self {
                shape: vec![],
                dtype: T::DTYPE,
                data: Source::Owned(vec![T::scalar(v)?]),
            }),
        }
    }
    fn tensor(t: &Tensor) -> Option<Self> {
        let name = t.dtype().to_string();
        let (dtype, data) = match name.as_str() {
            "BFloat16" if T::DTYPE == "Float32" => ("BFloat16", Source::Bytes(t.bytes())),
            _ if name == T::DTYPE => (T::DTYPE, Source::Bytes(t.bytes())),
            "Float16" if T::DTYPE == "Float32" => {
                let values = (0..t.len())
                    .map(|i| match t.get(i) {
                        Ok(ebo_binary::Scalar::Float(v)) => Some(T::number(v)),
                        _ => None,
                    })
                    .collect::<Option<_>>()?;
                (T::DTYPE, Source::Owned(values))
            }
            _ => return None,
        };
        Some(Self {
            shape: t.shape().to_vec(),
            dtype,
            data,
        })
    }
}

struct Program<T> {
    shape: Vec<usize>,
    leaves: Vec<Leaf<T>>,
    code: Vec<Code>,
}

/// Neighbouring axes merge when every leaf walks them without a gap.
struct Walk {
    dims: Vec<usize>,
    strides: Vec<Vec<usize>>,
}
impl Walk {
    fn new<'a>(shape: &[usize], leaves: impl Iterator<Item = &'a [usize]>) -> Self {
        let leaves: Vec<_> = leaves
            .map(|leaf| {
                let mut strides = vec![0; shape.len()];
                let mut stride = 1;
                for (slot, &d) in strides.iter_mut().rev().zip(leaf.iter().rev()) {
                    if d != 1 {
                        *slot = stride
                    }
                    stride *= d
                }
                strides
            })
            .collect();
        let mut dims: Vec<usize> = vec![];
        let mut strides = vec![vec![]; leaves.len()];
        for (i, &d) in shape.iter().enumerate().filter(|&(_, &d)| d != 1) {
            let joined = !dims.is_empty()
                && leaves
                    .iter()
                    .zip(&strides)
                    .all(|(leaf, out)| out.last() == Some(&(leaf[i] * d)));
            if joined {
                *dims.last_mut().unwrap() *= d
            } else {
                dims.push(d)
            }
            for (leaf, out) in leaves.iter().zip(&mut strides) {
                if joined {
                    out.pop();
                }
                out.push(leaf[i])
            }
        }
        if dims.is_empty() {
            dims.push(1);
            strides.iter_mut().for_each(|s| s.push(0));
        }
        Self { dims, strides }
    }
}

impl<T: Element> Program<T> {
    fn run(&self) -> Option<Tensor> {
        let n = elements(&self.shape).ok()?;
        if n == 0 || n > MAX || self.shape.len() > 128 {
            return None;
        }
        let width = size_of::<T>();
        let walk = Walk::new(&self.shape, self.leaves.iter().map(|l| l.shape.as_slice()));
        let mut out = vec![0u8; n * width];
        let threads = super::dense::threads();
        let tasks = (n.saturating_mul(self.code.len() / 2) / GRAIN).min(threads * 4);
        let finite = if tasks < 2 || threads == 1 {
            self.fill(&walk, 0, &mut out)
        } else {
            let part = n.div_ceil(tasks);
            out.par_chunks_mut(part * width)
                .enumerate()
                .map(|(i, out)| self.fill(&walk, i * part, out))
                .reduce(|| true, |a, b| a && b)
        };
        if !finite {
            return None;
        }
        Tensor::new(T::DTYPE.parse().ok()?, self.shape.clone(), out.into()).ok()
    }

    fn fill(&self, walk: &Walk, start: usize, out: &mut [u8]) -> bool {
        #[cfg(target_arch = "x86_64")]
        {
            #[target_feature(enable = "avx2")]
            fn wide<T: Element>(p: &Program<T>, walk: &Walk, start: usize, out: &mut [u8]) -> bool {
                p.blocks(walk, start, out)
            }
            if std::is_x86_feature_detected!("avx2") {
                // SAFETY: The processor supports AVX2.
                return unsafe { wide(self, walk, start, out) };
            }
        }
        self.blocks(walk, start, out)
    }

    /// Fill a range of the output. False as soon as any step leaves the
    /// finite numbers.
    #[inline(always)]
    fn blocks(&self, walk: &Walk, start: usize, out: &mut [u8]) -> bool {
        let width = size_of::<T>();
        let (&run, outer) = walk.dims.split_last().unwrap();
        let mut stack: Vec<[T; BLOCK]> = vec![];
        let end = start + out.len() / width;
        let mut at = start;
        while at < end {
            let offset = at % run;
            let n = BLOCK.min(run - offset).min(end - at);
            let mut top = 0;
            for code in &self.code {
                let finite = match *code {
                    Code::Load(i) => {
                        if top == stack.len() {
                            stack.push([T::default(); BLOCK])
                        }
                        let strides = &walk.strides[i];
                        let mut base = 0;
                        let mut index = at / run;
                        for (&d, &s) in outer.iter().zip(strides).rev() {
                            base += index % d * s;
                            index /= d
                        }
                        let slot = &mut stack[top][..n];
                        top += 1;
                        self.load(i, base, offset, strides[outer.len()], slot);
                        !T::STRICT || finite(slot)
                    }
                    Code::Neg | Code::Pos => {
                        let slot = &mut stack[top - 1][..n];
                        if matches!(code, Code::Neg) {
                            slot.iter_mut().for_each(|x| *x = -*x)
                        }
                        finite(slot)
                    }
                    binary => {
                        top -= 1;
                        let (a, b) = stack.split_at_mut(top);
                        let (a, b) = (&mut a[top - 1][..n], &b[0][..n]);
                        match binary {
                            Code::Add => zip(a, b, |x, y| x + y),
                            Code::Sub => zip(a, b, |x, y| x - y),
                            Code::Mul => zip(a, b, |x, y| x * y),
                            Code::Div => zip(a, b, |x, y| x / y),
                            _ => zip(a, b, |x, y| x.power(y)),
                        }
                        finite(a)
                    }
                };
                if !finite {
                    return false;
                }
            }
            T::store(&stack[0][..n], &mut out[(at - start) * width..]);
            at += n
        }
        true
    }

    #[inline(always)]
    fn load(&self, i: usize, base: usize, offset: usize, stride: usize, out: &mut [T]) {
        let leaf = &self.leaves[i];
        let read = |start: usize, out: &mut [T]| match &leaf.data {
            Source::Bytes(b) => T::load(leaf.dtype, b.as_slice(), start, out),
            Source::Owned(v) => out.copy_from_slice(&v[start..][..out.len()]),
        };
        if stride == 0 {
            let mut one = [T::default()];
            read(base, &mut one);
            out.fill(one[0])
        } else {
            read(base + offset, out)
        }
    }
}
#[inline(always)]
fn zip<T: Element>(a: &mut [T], b: &[T], f: impl Fn(T, T) -> T) {
    for (x, &y) in a.iter_mut().zip(b) {
        *x = f(*x, y)
    }
}
#[inline(always)]
fn finite<T: Element>(values: &[T]) -> bool {
    values.iter().fold(true, |ok, x| ok & x.finite())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ebo_modules::{Program, Source};

    fn run(source: &str, fusion: bool) -> (std::result::Result<Value, String>, usize) {
        let program = Program::link(Source::new("fuse.ebo", source), |_, _| Err("none".into()))
            .unwrap_or_else(|e| panic!("{source}: {e}"));
        let mut deny = |_: &str, _: &str| Err("no read".into());
        let mut engine = Engine::new(&program, &mut deny);
        engine.set_fusion(fusion);
        let result = engine
            .run_checked(Some("r"))
            .map(|mut r| r.values.pop().unwrap().1)
            .map_err(|e| e.to_string());
        let fused = engine.dense_plans().get("array-steps").copied();
        (result, fused.unwrap_or_default())
    }

    #[test]
    fn one_pass_returns_the_bits_of_the_separate_steps() {
        for dtype in ["Float32", "Float64"] {
            for (expression, fused) in [
                ("a * b + c", 1),
                ("(a - b) * (a - b) / 2 + -c", 1),
                ("a * row + column", 1),
                ("row * row + a", 1),
                ("3 * 0.1 - a / 7", 1),
                ("a * b + sum(c)", 0),
                ("a + b", 0),
                ("2 * 3 + 4", 0),
                ("cube * a - row ^ 2", 1),
            ] {
                let source = format!(
                    "a = {dtype}[[0.1,2,-3],[4,0.7,6]]. b = {dtype}[[7,0.3,9],[1,-0.9,3]].
                     c = {dtype}[[1e-3,5,5],[0.2,8,1]]. row = {dtype}[0.3,1.7,2].
                     column = {dtype}[[0.6],[5]].
                     cube = {dtype}[[[1,2,3],[4,5,6]],[[0.1,0.2,0.3],[7,8,9]]].
                     r = {expression}."
                );
                let (one, count) = run(&source, true);
                let (separate, none) = run(&source, false);
                assert_eq!((count, none), (fused, 0), "{dtype} {expression}");
                match (one.unwrap(), separate.unwrap()) {
                    (Value::Dense(a), Value::Dense(b)) => {
                        assert_eq!(a, b, "{dtype} {expression}")
                    }
                    (Value::Integer(a), Value::Integer(b)) => assert_eq!(a, b),
                    _ => panic!("{dtype} {expression}"),
                }
            }
        }
    }

    #[test]
    fn failures_name_the_same_step_and_reason() {
        for expression in [
            // Overflow must not disappear in a later division.
            "1 / (big * big) + a",
            "a / zero * zero",
            "a * wrong + a",
            "a / zero + missing(a)",
            "a * a + ints",
            "a * a + keyed",
        ] {
            for dtype in ["Float32", "Float64"] {
                let source = format!(
                    "a = {dtype}[1,2]. zero = {dtype}[0,1]. wrong = {dtype}[1,2,3].
                     big = {dtype}[1e38,1] * 1e30 ^ {}. ints = Int8[1,2].
                     keyed = [1,2]. missing(x) = x[9].
                     r = {expression}.",
                    if dtype == "Float32" { 0 } else { 8 }
                );
                let (one, _) = run(&source, true);
                let (separate, _) = run(&source, false);
                assert_eq!(one.err().unwrap(), separate.err().unwrap(), "{expression}");
            }
        }
    }

    #[test]
    fn large_results_match_a_scalar_loop() {
        // Several blocks and tasks, with every kind of broadcast.
        let shape = [3, 257, 700];
        let make = |shape: &[usize], seed: f32| {
            let n = shape.iter().product::<usize>();
            let values: Vec<f32> = (0..n).map(|i| (i as f32 * 0.37 + seed).sin()).collect();
            let bytes = values
                .iter()
                .flat_map(|v| v.to_le_bytes())
                .collect::<Vec<_>>();
            let t = Tensor::new("Float32".parse().unwrap(), shape.to_vec(), bytes.into()).unwrap();
            (values, Value::Dense(Box::new(t)))
        };
        let (a, x) = make(&shape, 1.);
        for other in [
            vec![700],
            vec![257, 1],
            vec![3, 1, 1],
            vec![3, 1, 700],
            shape.to_vec(),
        ] {
            let (b, y) = make(&other, 2.);
            let out = single::<f32>(&Op::Mul, &[x.clone(), y]).unwrap();
            let pad = [vec![1; 3 - other.len()], other.clone()].concat();
            let raw = out.bytes();
            for (i, v) in raw.as_slice().as_chunks::<4>().0.iter().enumerate() {
                let at = [i / 257 / 700, i / 700 % 257, i % 700];
                let j = (0..3).fold(0, |j, d| j * pad[d] + at[d] % pad[d]);
                assert_eq!(f32::from_le_bytes(*v), a[i] * b[j], "{other:?} {i}");
            }
        }
    }
}
