//! CPU numerical algebra. Rank decisions use an explicit relative threshold.
//! The exact constraint solver owns the one-argument spelling of solve.
use super::{
    Engine, Env, Value,
    array::{Array, Layout, Result},
    binary,
    calls::Args,
    labeled,
    neural::LIMIT,
    tensor,
};
use crate::tensor::{Float, Precision};
use ebo_syntax::Node;
use nalgebra::{
    DMatrix,
    linalg::{SVD, SymmetricEigen},
};
use serde_json::json;
use std::rc::Rc;

pub(super) fn signature(name: &str, n: usize) -> Option<(usize, &'static [&'static str])> {
    Some(match name {
        "solve" if n == 2 => (2, &["rcond"]),
        "leastSquares" | "solveReport" => (2, &["rcond"]),
        "rank" | "pinv" => (1, &["rcond"]),
        "qr" | "svd" | "cholesky" | "eigen" | "diag" | "norm" | "square" | "zerosLike"
        | "onesLike" => (1, &[]),
        _ => return None,
    })
}

fn epsilon(p: Precision) -> f64 {
    match p {
        Precision::Float64 => f64::EPSILON,
        Precision::Float32 => f32::EPSILON.into(),
    }
}
fn matrix(a: &Array) -> Result<DMatrix<f64>> {
    let [m, n] = a.layout.shape[..] else {
        return Err("expected rank-two matrix".into());
    };
    if m == 0 || n == 0 || m.saturating_mul(n).saturating_mul(m.min(n)) > 1 << 27 {
        return Err("empty matrix or factorization work budget exceeded".into());
    }
    Ok(DMatrix::from_row_slice(m, n, &a.data.wide()))
}
fn pack(a: &DMatrix<f64>, layout: Layout) -> Result<Array> {
    let mut data = Vec::with_capacity(a.len());
    for row in a.row_iter() {
        data.extend(row.iter().copied())
    }
    Array::new(layout, data)
}

fn symmetric(mut a: Array) -> Result<Array> {
    if !matches!(a.layout.shape.as_slice(),[m,n] if m==n) {
        return Err("expected a square matrix".into());
    }
    let mut common = a.layout.clone();
    common.axes[1] = common.axes[0].clone();
    a = a.aligned(&common)?;
    let n = a.layout.shape[0];
    // Reject asymmetric input explicitly. Several libraries otherwise read
    // only the lower triangle, silently changing the problem.
    for i in 0..n {
        for j in 0..i {
            if a.data.at(i * n + j) != a.data.at(j * n + i) {
                return Err("expected a real symmetric matrix".into());
            }
        }
    }
    Ok(a)
}

/// A converged iteration is insufficient evidence. In particular, repeated
/// columns near deflation can leave orthogonal factors that fail to reproduce
/// the input. Check the complete thin decomposition before *any* consumer,
/// including rank. The solver's rcond does not affect this internal check.
fn checked_svd(a: &DMatrix<f64>) -> Result<SVD<f64, nalgebra::Dyn, nalgebra::Dyn>> {
    let (m, n) = a.shape();
    let scale = a.amax();
    let scale = if scale == 0. { 1. } else { scale };
    let normalized = a.map(|x| x / scale);
    let tolerance = 64. * f64::EPSILON * m.max(n) as f64;
    let small = |x: DMatrix<f64>| x.iter().all(|v| v.is_finite() && v.abs() <= tolerance);
    let eye = DMatrix::identity(m.min(n), m.min(n));
    for (transpose, eps) in [(false, 5.), (true, 5.), (false, 32.), (true, 32.)] {
        let input = if transpose {
            normalized.transpose()
        } else {
            normalized.clone()
        };
        let Some(mut s) = SVD::try_new(input, true, true, eps * f64::EPSILON, 4096) else {
            continue;
        };
        if transpose {
            let u = s.u.take().unwrap();
            s.u = Some(s.v_t.take().unwrap().transpose());
            s.v_t = Some(u.transpose());
        }
        let (u, v) = (s.u.as_ref().unwrap(), s.v_t.as_ref().unwrap());
        if small(u * DMatrix::from_diagonal(&s.singular_values) * v - &normalized)
            && small(u.transpose() * u - &eye)
            && small(v * v.transpose() - &eye)
        {
            s.singular_values *= scale;
            if s.singular_values.iter().all(|x| x.is_finite()) {
                return Ok(s);
            }
        }
    }
    Err("SVD failed convergence, orthogonality or reconstruction checks".into())
}

pub(super) fn factor(
    name: &str,
    a: Array,
    rhs: Option<&Value>,
    rcond: Option<f64>,
) -> Result<Value> {
    let a = if matches!(name, "cholesky" | "eigen") {
        symmetric(a)?
    } else {
        a
    };
    let mat = matrix(&a)?;
    let (m, n) = mat.shape();
    let p = a.layout.p;
    let axes = &a.layout.axes;
    let projected = |r: usize, c: usize, ax: labeled::Axes| Layout::new(vec![r, c], ax, p);
    let vector =
        |values: Vec<f64>| Array::new(Layout::plain(vec![values.len()], p)?, values)?.value();
    let pack_as = |x: &DMatrix<f64>, ax: labeled::Axes| {
        pack(x, projected(x.nrows(), x.ncols(), ax)?)?.value()
    };
    match name {
        "qr" => {
            let (q, r) = mat.qr().unpack();
            return Ok(Value::List(
                vec![
                    pack_as(&q, vec![axes[0].clone(), None])?,
                    pack_as(&r, vec![None, axes[1].clone()])?,
                ]
                .into(),
            ));
        }
        "cholesky" => {
            let l = mat
                .cholesky()
                .ok_or("matrix is not positive definite")?
                .unpack();
            return pack_as(&l, axes.clone());
        }
        "eigen" => {
            let eig = SymmetricEigen::try_new(mat, f64::EPSILON, 4096)
                .ok_or("symmetric eigen iteration did not converge")?;
            let mut order: Vec<_> = (0..n).collect();
            order.sort_by(|&i, &j| eig.eigenvalues[i].total_cmp(&eig.eigenvalues[j]));
            let q = DMatrix::from_fn(n, n, |i, j| eig.eigenvectors[(i, order[j])]);
            return Ok(Value::List(
                vec![
                    vector(order.iter().map(|&j| eig.eigenvalues[j]).collect())?,
                    pack_as(&q, vec![axes[0].clone(), None])?,
                ]
                .into(),
            ));
        }
        "solve" if m != n => return Err("solve requires a square matrix. Use leastSquares".into()),
        _ => (),
    }

    let rcond = rcond.unwrap_or(epsilon(p) * m.max(n) as f64);
    if !(0.0..1.0).contains(&rcond) {
        return Err("rcond must be in [0,1)".into());
    }
    let svd = checked_svd(&mat)?;
    let s = svd.singular_values.as_slice();
    let cutoff = rcond * s[0];
    let rank = s.iter().filter(|&&v| v > cutoff).count();
    match name {
        "rank" => Ok(Value::Integer(rank as i64)),
        "svd" => Ok(Value::List(
            vec![
                pack_as(svd.u.as_ref().unwrap(), vec![axes[0].clone(), None])?,
                vector(s.to_vec())?,
                pack_as(svd.v_t.as_ref().unwrap(), vec![None, axes[1].clone()])?,
            ]
            .into(),
        )),
        "pinv" => {
            let inv = svd.pseudo_inverse(cutoff).map_err(str::to_owned)?;
            pack_as(&inv, vec![axes[1].clone(), axes[0].clone()])
        }
        "solve" | "leastSquares" | "solveReport" => {
            if name == "solve" && rank < n {
                return Err(format!(
                    "numerically singular matrix: rank {rank}/{n}, cutoff {cutoff}. Use leastSquares for a minimum-norm solution"
                ));
            }
            let b = Array::read(rhs.ok_or("missing right-hand side")?, p)?;
            if !matches!(b.layout.rank(), 1 | 2)
                || b.layout.shape[0] != m
                || b.layout.p != p
                || b.data.is_empty()
            {
                return Err("right-hand side shape or floating dtype mismatch".into());
            }
            let mut target = b.layout.clone();
            target.axes[0] = axes[0].clone();
            let b = b.aligned(&target)?;
            let c = b.data.len() / m;
            if n.saturating_mul(c) > LIMIT || n.saturating_mul(c).saturating_mul(m) > 1 << 27 {
                return Err("solve work budget exceeded".into());
            }
            let rhs = DMatrix::from_row_slice(m, c, &b.data.wide());
            let solution = svd.solve(&rhs, cutoff).map_err(str::to_owned)?;
            target.shape[0] = n;
            target.axes[0] = axes[1].clone();
            let x = pack(&solution, target)?;
            if name != "solveReport" {
                return x.value();
            }
            // Report the residual of the actual returned bits.
            let fitted = DMatrix::from_row_slice(n, c, &x.data.wide());
            let residual = (&mat * &fitted - &rhs).norm();
            let scale = mat.norm() * fitted.norm() + rhs.norm();
            if !residual.is_finite() || !scale.is_finite() {
                return Err("nonfinite residual scale".into());
            }
            let condition = if rank == s.len() {
                Some(s[0] / s[s.len() - 1])
            } else {
                None
            };
            Ok(Value::Discovery(Rc::new(json!({
                "algorithm":"svd","rank":rank,"shape":[m,n],"rcond":rcond,"cutoff":cutoff,
                "condition":condition,"residualNorm":residual,"relativeResidual":if scale==0.{0.}else{residual/scale},
                "unique":rank==n,"precision":p
            }))))
        }
        _ => Err("unsupported factorization".into()),
    }
}

pub(super) fn transpose(v: &Value, axes: Option<(&Value, &Value)>) -> Result<Value> {
    let x = Array::read(v, Precision::Float64)?;
    let (i, j) = if let Some((i, j)) = axes {
        (binary::integer(i)?, binary::integer(j)?)
    } else {
        let n = x.layout.rank();
        if n < 2 {
            return Err("transpose requires at least two dimensions".into());
        }
        (n - 2, n - 1)
    };
    x.transpose(i, j)?.value()
}

pub(super) fn reduce(x: &Value, mean: bool) -> Result<Value> {
    let v = labeled::reduction(x, "left")?;
    if !mean {
        return Ok(v);
    }
    let n = match x {
        Value::Dense(t) => t.len(),
        Value::Labeled(t) => ebo_binary::elements(t.shape())?,
        _ => unreachable!(),
    };
    if n == 0 {
        return Err("mean of an empty tensor".into());
    }
    let Value::Float(v) = v else { unreachable!() };
    Float::new(v.precision(), v.value() / n as f64)
        .map(Value::Float)
        .map_err(|e| e.message)
}

fn apply(name: &str, xs: &[Value], rcond: Option<&Value>) -> Result<Value> {
    let x = Array::read(&xs[0], Precision::Float64)?;
    let p = x.layout.p;
    match name {
        "norm" => {
            let length = x.data.iter().fold(0.0_f64, |z, v| z.hypot(v));
            Float::new(p, length)
                .map(Value::Float)
                .map_err(|e| e.message)
        }
        "square" => x.map(|a| a * a)?.value(),
        "zerosLike" | "onesLike" => x.map(|_| f64::from(name == "onesLike"))?.value(),
        "diag" => {
            let [n] = x.layout.shape[..] else {
                return Err("diag expects a vector".into());
            };
            let layout = Layout::new(vec![n, n], vec![x.layout.axes[0].clone(); 2], p)?;
            let mut v = vec![0.; layout.len()];
            for i in 0..n {
                v[i * n + i] = x.data.at(i)
            }
            Array::new(layout, v)?.value()
        }
        _ => {
            let threshold = rcond
                .map(|v| {
                    tensor::cast(v, Precision::Float64)
                        .map(|x| x.value())
                        .map_err(|e| e.message)
                })
                .transpose()?;
            factor(name, x, xs.get(1), threshold)
        }
    }
}
impl Engine<'_> {
    pub(super) fn numerical_builtin(
        &mut self,
        env: &Env,
        node: &Node,
        name: &str,
        args: &Args,
    ) -> ebo_modules::Result<Value> {
        let xs = args
            .positional
            .iter()
            .map(|v| self.eval(env, v))
            .collect::<ebo_modules::Result<Vec<_>>>()?;
        let threshold = args
            .named
            .get("rcond")
            .map(|n| self.eval(env, n))
            .transpose()?;
        if super::ad::tracked(&xs) {
            let x = if name == "solve" {
                super::ad::solve(&xs, threshold.as_ref())
            } else {
                super::ad::apply(name, &xs)
            };
            return x.map_err(|e| self.error(env, node, "N003", e));
        }
        apply(name, &xs, threshold.as_ref()).map_err(|e| self.error(env, node, "A003", e))
    }
}
