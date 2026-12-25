use super::{Engine, Env, Named, Value, calls::Args};
use crate::{
    exact::{self, Atom, Number},
    reason::Fault,
    tensor::{self, Algebra, Axis, Float, Keyed, LinearOp, Permission, Precision, Relation},
};
use ebo_modules::Result;
use ebo_syntax::{Kind, Node};
use num_traits::ToPrimitive;
use std::collections::BTreeMap;

pub(super) fn signature(name: &str) -> Option<(usize, &'static [&'static str])> {
    Some(match name {
        "linearAlgebra" | "Float32" | "Float64" => (1, &[]),
        "keyed" => (2, &["space", "snapshot"]),
        "axis" => (2, &["snapshot"]),
        "weighted" => (4, &[]),
        "tabulate" => (5, &["optimize"]),
        "incidence" => (4, &[]),
        "contract" | "applyMany" => (3, &["optimize"]),
        "comparePlans" => (3, &["repeats"]),
        "checkDot" => (3, &["absolute", "relative"]),
        "keys" | "columnKeys" | "values" | "rowSums" | "transpose" | "adjoint" | "inverse"
        | "asNat" => (1, &[]),
        "dot" | "inner" | "pullback" | "anyOver" | "align" => (2, &[]),
        _ => return None,
    })
}

type Checked<T> = std::result::Result<T, Fault>;
fn error(reason: impl Into<String>) -> Fault {
    Fault::new("A001", reason)
}
fn list(v: &Value) -> Checked<&[Value]> {
    if let Value::List(values) = v {
        Ok(values)
    } else {
        Err(error("expected a list"))
    }
}
fn text<'a>(v: Option<&'a Value>, default: &'a str) -> Checked<&'a str> {
    match v {
        None => Ok(default),
        Some(Value::String(s)) => Ok(s),
        Some(Value::Iri(s)) => Ok(s.as_str()),
        Some(Value::Snapshot(v)) => Ok(v.identity()),
        _ => Err(error("expected a space or snapshot identifier")),
    }
}
fn axis(v: &Value, space: Option<&str>, snapshot: Option<&str>) -> Checked<Axis> {
    if let Value::Axis(a) = v {
        if space.is_some_and(|s| s != a.space()) || snapshot.is_some_and(|s| s != a.snapshot()) {
            return Err(error("cannot relabel an existing axis"));
        }
        return Ok(a.as_ref().clone());
    }
    let keys = list(v)?
        .iter()
        .map(|k| {
            k.as_ground()
                .ok_or_else(|| error("axis keys must be RDF terms"))
        })
        .collect::<Checked<_>>()?;
    Axis::new(space.unwrap_or("rdf"), keys, snapshot.unwrap_or("local"))
}
pub(super) fn natural(v: &Value) -> Checked<u64> {
    match v.atom() {
        Some(Atom::Num(n)) if n.is_integer() => n
            .numer()
            .to_u64()
            .ok_or_else(|| error("expected a natural number in u64")),
        _ => Err(error("expected a natural weight")),
    }
}
pub(super) fn number(v: &Value) -> Checked<Number> {
    match v.atom() {
        Some(Atom::Num(n) | Atom::Decimal(n, _)) => Ok(n),
        _ => Err(error("expected an exact rational")),
    }
}
fn numbers(v: &Value) -> Checked<Vec<Number>> {
    list(v)?.iter().map(number).collect()
}
fn value(n: u64) -> Value {
    Value::from_atom(Atom::Num(exact::integer(n)))
}
fn tensor(t: Relation) -> Value {
    Value::Tensor(t.into())
}

pub(super) fn precision(name: &str) -> Checked<Precision> {
    match name {
        "Float32" => Ok(Precision::Float32),
        "Float64" => Ok(Precision::Float64),
        _ => Err(error("expected Float32 or Float64")),
    }
}
pub(super) fn cast(v: &Value, dtype: Precision) -> Checked<Float> {
    match v {
        Value::Float(x) => Float::new(dtype, x.value()),
        Value::Exact(atom) if matches!(**atom, Atom::Decimal(_, true)) => Float::new(dtype, -0.0),
        _ => Float::from_number(dtype, &number(v)?),
    }
}

pub(super) fn linear(dtype: Precision, op: LinearOp, values: &[Value]) -> Checked<Value> {
    match (op, values) {
        (LinearOp::Norm, [v]) => {
            let norm = match v {
                Value::Keyed(x) => dtype.norm(x.values())?,
                _ => match v.atom() {
                    Some(Atom::Vector(xs)) => dtype.norm(&xs)?,
                    _ => return Err(error("norm expects a real vector")),
                },
            };
            Ok(Value::Float(norm))
        }
        (LinearOp::Add, [a, b]) => {
            let x = cast(a, dtype)?.value();
            let y = cast(b, dtype)?.value();
            Ok(Value::Float(Float::new(dtype, x + y)?))
        }
        _ => Err(error("invalid linear algebra arguments")),
    }
}

fn matrix(rows: Axis, cols: Axis, algebra: Algebra, values: &Value) -> Checked<Relation> {
    let table = list(values)?;
    if table.len() != rows.keys().len() {
        return Err(error("expected one row per axis key"));
    }
    let mut entries = vec![];
    for (i, row) in table.iter().enumerate() {
        let row = list(row)?;
        if row.len() != cols.keys().len() {
            return Err(error("expected one cell per column"));
        }
        for (j, v) in row.iter().enumerate() {
            let n = match (algebra, v) {
                (Algebra::Boolean, Value::Bool(b)) => u64::from(*b),
                (Algebra::Natural, _) => natural(v)?,
                _ => return Err(error("expected Boolean cells or Natural weights")),
            };
            if n != 0 {
                entries.push(((i, j), n));
            }
        }
    }
    Relation::new(rows, Some(cols), algebra, entries)
}
fn vector(v: &Value, axis: &Axis) -> Checked<Relation> {
    if let Value::Tensor(t) = v {
        if t.columns().is_some() || t.rows() != axis {
            return Err(error("expected an aligned column vector"));
        }
        return Ok(t.as_ref().clone());
    }
    let Value::Keyed(v) = v else {
        return Err(error("applyMany expects keyed vectors"));
    };
    if v.axis() != axis {
        return Err(error("input vector and matrix use different axes"));
    }
    let mut entries = vec![];
    for (i, n) in v.values().iter().enumerate() {
        let n = natural(&Value::from_atom(Atom::Num(n.clone())))?;
        if n != 0 {
            entries.push(((i, 0), n));
        }
    }
    Relation::new(axis.clone(), None, Algebra::Natural, entries)
}
fn algebra(v: &Value) -> Checked<Algebra> {
    match text(Some(v), "")? {
        "Boolean" => Ok(Algebra::Boolean),
        "Natural" => Ok(Algebra::Natural),
        "Provenance" => Ok(Algebra::Provenance),
        _ => Err(error("expected Boolean, Natural or Provenance")),
    }
}
fn permission(opt: Option<&Value>) -> Checked<Permission> {
    match opt {
        None | Some(Value::Bool(true)) => Ok(Permission::Exact),
        Some(Value::Bool(false)) => Ok(Permission::ReferenceOnly),
        _ => Err(error("optimize expects a Boolean")),
    }
}

impl Engine<'_> {
    pub(super) fn tensor(
        &mut self,
        env: &Env,
        node: &Node,
        name: &str,
        args: &Args,
    ) -> Result<Value> {
        let mut pos = vec![];
        for (i, arg) in args.positional.iter().enumerate() {
            let key = arg.first_token().unwrap();
            let label = key.text();
            if ((name == "checkDot" && i == 2) || (name == "linearAlgebra" && i == 0))
                && let Some(ty) = self.native_name(env, arg)
                && matches!(ty.as_str(), "Float32" | "Float64")
            {
                pos.push(Value::String(ty.into()));
                continue;
            }
            if (((name == "tabulate" && i == 4)
                || (name == "weighted" && i == 3)
                || (matches!(name, "contract" | "comparePlans") && i == 2))
                && matches!(label, "Boolean" | "Natural" | "Provenance"))
                && arg.kind() == Kind::Reference
                && !env.locals.contains_key(label)
                && !self
                    .program
                    .module(self.module_of(env.instance))
                    .locals
                    .contains_key(label)
            {
                pos.push(Value::String(label.into()));
            } else {
                pos.push(self.eval(env, arg)?);
            }
        }
        if name == "transpose"
            && matches!(
                pos.first(),
                Some(Value::Relationship(_) | Value::Pattern(_))
            )
        {
            let r = self.relationship(env, node, pos.remove(0))?;
            return r
                .transpose()
                .map(Value::Relationship)
                .map_err(|e| self.error(env, node, "G002", e));
        }
        if name == "transpose" && super::ad::tracked(&pos) {
            return super::ad::apply(name, &pos).map_err(|e| self.error(env, node, "N003", e));
        }
        if name == "transpose"
            && let Some(t) = pos.first().and_then(super::integers::integers)
        {
            return super::integers::transpose(t).map_err(|e| self.error(env, node, "A003", e));
        }
        if name == "transpose" && matches!(&pos[0], Value::Dense(_) | Value::Labeled(_)) {
            return super::linalg::transpose(&pos[0], None)
                .map_err(|e| self.error(env, node, "A003", e));
        }
        if let ("dot", [Value::List(a), Value::List(b)]) = (name, pos.as_slice())
            && (super::neural::floats(a) || super::neural::floats(b))
        {
            return self.floating_dot(env, node, a, b);
        }
        let mut opts = BTreeMap::new();
        for (key, v) in &args.named {
            opts.insert(key.as_str(), self.eval(env, v)?);
        }
        if name == "contract"
            && matches!(opts.get("optimize"), None | Some(Value::Bool(true)))
            && let [Value::Tensor(left), Value::Tensor(right), kind] = pos.as_slice()
            && let Ok(kind) = algebra(kind)
            && kind != Algebra::Provenance
            && left.compatible(right, kind).is_ok()
            && let Some(kernel) = self.vm.as_mut().and_then(|vm| vm.kernel.as_mut())
        {
            // The device's own product is the result. Verification is linear in
            // the entries and never repeats the multiplication.
            let product = kernel(left, right).and_then(|counts| {
                counts
                    .map(|counts| left.with_counts(right, kind, &counts))
                    .transpose()
                    .map_err(|fault| fault.message)
            });
            if let Some(product) = product.map_err(|e| self.error(env, node, "M008", e))? {
                return Ok(tensor(product));
            }
        }
        evaluate(name, &pos, &opts).map_err(|e| self.fault(env, node, e))
    }
}

fn evaluate(name: &str, args: &[Value], opts: &BTreeMap<&str, Value>) -> Checked<Value> {
    let math = |r: std::result::Result<Atom, exact::Error>| {
        r.map(Value::from_atom)
            .map_err(|e| Fault::new(e.code(), e.message))
    };
    let atom = |v: &Value| {
        v.atom()
            .ok_or_else(|| error("expected an exact matrix or vector"))
    };
    let scoped = |a: Axis| match opts.get("snapshot") {
        Some(Value::Snapshot(v)) => a.in_view(v),
        _ => Ok(a),
    };
    match (name, args) {
        ("Float32" | "Float64", [v]) => Ok(Value::Float(cast(v, precision(name)?)?)),
        ("linearAlgebra", [v]) => {
            let dtype = precision(text(Some(v), "")?)?;
            Ok(Value::Namespace(
                [LinearOp::Norm, LinearOp::Add]
                    .into_iter()
                    .map(|op| {
                        Value::Single(Box::new(Named {
                            name: op.name().to_owned(),
                            value: Value::Linear(dtype, op).into(),
                            origin: format!("linearAlgebra({dtype:?})"),
                        }))
                    })
                    .collect::<Vec<_>>()
                    .into(),
            ))
        }
        ("axis", [space, v]) => Ok(Value::Axis(
            scoped(axis(
                v,
                Some(text(Some(space), "")?),
                Some(text(opts.get("snapshot"), "local")?),
            )?)?
            .into(),
        )),
        ("keyed", [ks, v]) => {
            let space = opts.get("space").map(|x| text(Some(x), "")).transpose()?;
            let snapshot = opts
                .get("snapshot")
                .map(|x| text(Some(x), ""))
                .transpose()?;
            Ok(Value::Keyed(
                Keyed::new(scoped(axis(ks, space, snapshot)?)?, numbers(v)?)?.into(),
            ))
        }
        ("keys", [Value::Frame(f)]) => Ok(Value::Axis(super::messages::axis(f, 0)?.into())),
        ("columnKeys", [Value::Frame(f)]) => Ok(Value::Axis(super::messages::axis(f, 1)?.into())),
        ("values", [Value::Frame(f)]) => super::messages::entries(f),
        ("keys", [Value::Keyed(v)]) => Ok(Value::Axis(v.axis().clone().into())),
        ("keys", [Value::Tensor(t)]) => Ok(Value::Axis(t.rows().clone().into())),
        ("columnKeys", [Value::Tensor(t)]) => Ok(Value::Axis(
            t.columns()
                .ok_or_else(|| error("expected a matrix"))?
                .clone()
                .into(),
        )),
        ("values", [Value::Shard(v)]) => Ok(super::neural::unpair(v)),
        ("values", [Value::Keyed(v)]) => Ok(Value::List(
            v.values()
                .iter()
                .map(|x| Value::from_atom(Atom::Num(x.clone())))
                .collect(),
        )),
        ("values", [Value::Axis(a)]) => Ok(Value::List(
            a.keys()
                .iter()
                .map(|k| Value::from_atom(Atom::Term(k.clone())))
                .collect(),
        )),
        ("values", [Value::Tensor(t)]) => {
            let (m, n) = t.dimensions();
            if m.saturating_mul(n.max(1)) > (1 << 20) {
                return Err(error("dense values exceed the materialization budget"));
            }
            let entry = |i, j| {
                let v = t.get(i, j).unwrap();
                if t.algebra() == Algebra::Boolean {
                    Value::Bool(v != 0)
                } else {
                    value(v)
                }
            };
            Ok(Value::List(
                (0..m)
                    .map(|i| {
                        if t.columns().is_some() {
                            Value::List((0..n).map(|j| entry(i, j)).collect())
                        } else {
                            entry(i, 0)
                        }
                    })
                    .collect(),
            ))
        }
        ("align", [Value::Keyed(v), Value::Axis(a)]) => Ok(Value::Keyed(v.align(a)?.into())),
        ("align", [Value::Tensor(v), Value::Axis(a)]) => Ok(tensor(v.align(a)?)),
        ("checkDot", [Value::Keyed(a), Value::Keyed(b), dtype]) => {
            let precision = precision(text(Some(dtype), "")?)?;
            let tol = |k: &str| {
                opts.get(k)
                    .map(number)
                    .transpose()
                    .map(Option::unwrap_or_default)
            };
            Ok(Value::DotCheck(
                a.check_dot(b, precision, &tol("absolute")?, &tol("relative")?)?
                    .into(),
            ))
        }
        ("dot", [Value::Keyed(a), Value::Keyed(b)]) => Ok(Value::from_atom(Atom::Num(a.dot(b)?))),
        ("dot", [a, b]) => Ok(Value::from_atom(Atom::Num(tensor::dot(
            &numbers(a)?,
            &numbers(b)?,
        )?))),
        ("tabulate", [Value::Snapshot(view), Value::Pattern(p), r, c, alg]) => {
            let axes = |v| axis(v, None, Some(view.identity()));
            Ok(tensor(Relation::lower(
                view,
                p,
                axes(r)?,
                axes(c)?,
                algebra(alg)?,
                permission(opts.get("optimize"))?,
            )?))
        }
        ("incidence", [Value::Snapshot(view), Value::Iri(p), r, c]) => {
            let axes = |v| axis(v, None, Some(view.identity()));
            Ok(tensor(Relation::incidence(
                view,
                p.as_str(),
                axes(r)?,
                axes(c)?,
            )?))
        }
        ("weighted", [r, c, v, alg]) => Ok(tensor(matrix(
            axis(r, None, None)?,
            axis(c, None, None)?,
            algebra(alg)?,
            v,
        )?)),
        ("transpose", [Value::Tensor(t)]) => Ok(tensor(t.transpose()?)),
        ("asNat", [Value::Tensor(t)]) => Ok(tensor(t.as_natural()?)),
        ("anyOver", [keys, Value::Tensor(t)]) => {
            let mut selected = axis(keys, None, Some(t.rows().snapshot()))?;
            if matches!(keys, Value::List(_)) {
                let col = t
                    .columns()
                    .ok_or_else(|| error("anyOver expects a matrix"))?;
                if col.space() != "rdf" {
                    return Err(error("specify a named axis explicitly"));
                }
                selected = col.for_keys(selected.keys().to_vec())?;
            }
            Ok(tensor(t.any_over(&selected)?))
        }
        ("rowSums", [Value::Tensor(t)]) => {
            Ok(Value::List(t.row_sums()?.into_iter().map(value).collect()))
        }
        ("contract", [Value::Tensor(a), Value::Tensor(b), alg]) => Ok(tensor(a.contract(
            b,
            algebra(alg)?,
            permission(opts.get("optimize"))?,
        )?)),
        ("comparePlans", [Value::Tensor(a), Value::Tensor(b), alg]) => {
            let repeats = opts.get("repeats").map(natural).transpose()?.unwrap_or(1);
            Ok(tensor(
                a.compare(
                    b,
                    algebra(alg)?,
                    usize::try_from(repeats).map_err(|_| error("repetition count too large"))?,
                )?
                .output,
            ))
        }
        ("applyMany", [Value::Tensor(a), Value::Tensor(b), v]) => {
            let axis = b.columns().ok_or_else(|| error("expected two matrices"))?;
            let vectors = list(v)?
                .iter()
                .map(|v| vector(v, axis))
                .collect::<Checked<Vec<_>>>()?;
            Ok(Value::Placement(
                a.apply_many(b, &vectors, permission(opts.get("optimize"))?)?
                    .into(),
            ))
        }
        ("transpose" | "adjoint", [m]) => math(exact::transpose(&atom(m)?, name == "adjoint")),
        ("inverse", [m]) => math(exact::inverse(&atom(m)?)),
        ("inner", [a, b]) => math(exact::inner(&atom(a)?, &atom(b)?)),
        ("pullback", [a, b]) => math(exact::pullback(&atom(a)?, &atom(b)?)),
        _ => Err(error(format!("incompatible arguments to {name}"))),
    }
}
