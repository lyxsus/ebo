//! Dense storage and indexing are orthogonal to keyed, weighted relations.
use super::{
    Engine, Env, Value,
    calls::Args,
    neural::{LIMIT, fits},
    tensor,
};
use crate::{
    exact::{self, Atom},
    tensor::{Float, Precision},
    types::{Check, Status},
};
use ebo_binary::{Bytes, DType, Scalar, Tensor};
use ebo_modules::Result;
use ebo_syntax::{Kind, Node};
use num_traits::{ToPrimitive, Zero};
use std::result::Result as StdResult;

type Checked<T> = StdResult<T, String>;

pub(super) fn signature(name: &str, n: usize) -> Option<(usize, &'static [&'static str])> {
    Some(match name {
        "binaryResource" | "fromBase64" | "fromHex" | "toBase64" | "toHex" | "tensorBytes"
        | "shapeOf" | "dtype" | "toList" | "byteLength" | "compress" => (1, &[]),
        "decompress" if n == 2 => (2, &[]),
        "decompress" => (1, &[]),
        "tensor" if n == 2 => (2, &[]),
        "reshape" => (2, &[]),
        "slice" if n == 4 => (4, &[]),
        "gather" if n == 3 => (3, &[]),
        "tensor" | "slice" => (3, &[]),
        _ => return None,
    })
}

pub(super) fn literal(text: &str) -> Checked<Bytes> {
    let (kind, _) = text.split_once('"').ok_or("expected binary literal")?;
    let s = serde_json::from_str::<String>(&ebo_syntax::normalize_string_continuations(
        &text[kind.len()..],
    ))
    .map_err(|e| e.to_string())?;
    if kind == "hex" {
        Bytes::from_hex(&s)
    } else {
        Bytes::from_base64(&s)
    }
}
pub(super) fn integer(v: &Value) -> Checked<usize> {
    usize::try_from(tensor::natural(v).map_err(|_| "expected a nonnegative integer")?)
        .map_err(|_| "index too large".into())
}
pub(super) fn indices(v: &Value) -> Checked<Vec<usize>> {
    match v {
        Value::List(v) if v.len() <= LIMIT => v.iter().map(integer).collect(),
        Value::Dense(t)
            if t.shape().len() == 1 && t.dtype().integer() && t.len() <= super::tensor_cells() =>
        {
            (0..t.len())
                .map(|i| {
                    let Scalar::Int(n) = t.get(i)? else {
                        unreachable!()
                    };
                    usize::try_from(n).map_err(|_| "expected nonnegative indices".into())
                })
                .collect()
        }
        _ => Err("expected a bounded vector of indices".into()),
    }
}

pub(super) fn scalar(v: &Value) -> Checked<Scalar> {
    match v {
        Value::Bool(b) => Ok(Scalar::Bool(*b)),
        Value::Integer(n) => Ok(Scalar::Int((*n).into())),
        Value::Float(x) => Ok(Scalar::Float(x.value())),
        Value::Exact(atom) if matches!(&**atom, Atom::Decimal(n, true) if n.is_zero()) => {
            Ok(Scalar::Float(-0.0))
        }
        _ => {
            let n = tensor::number(v).map_err(|_| "expected a binary scalar")?;
            if n.is_integer() {
                n.numer()
                    .to_i128()
                    .map(Scalar::Int)
                    .ok_or_else(|| "scalar out of integer range".into())
            } else {
                n.to_f64()
                    .map(Scalar::Float)
                    .ok_or_else(|| "scalar out of float range".into())
            }
        }
    }
}

pub(super) fn extract(t: &Tensor, i: usize) -> Checked<Value> {
    scalar_value(t.dtype(), t.get(i)?)
}
pub(super) fn scalar_value(dtype: DType, value: Scalar) -> Checked<Value> {
    Ok(match value {
        Scalar::Bool(b) => Value::Bool(b),
        Scalar::Int(n) => Value::from_atom(Atom::Num(exact::integer(n))),
        Scalar::Float(v) => {
            let p = if dtype.bits() == 64 {
                Precision::Float64
            } else {
                Precision::Float32
            };
            Value::Float(
                Float::new(p, v)
                    .map_err(|_| "nonfinite scalar, use tensorBytes for bit-preserving access")?,
            )
        }
    })
}

/// A whole number too wide for any integer dtype, which a float one still holds.
fn large(v: &Value) -> Option<Scalar> {
    let x = tensor::number(v).ok()?.to_f64()?;
    x.is_finite().then_some(Scalar::Float(x))
}

fn infer(v: &Value, flat: &mut Vec<Scalar>, depth: usize) -> Checked<Vec<usize>> {
    if depth > 128 {
        return Err("nested literal rank exceeds 128".into());
    }
    if let Value::List(list) = v {
        let mut shape = vec![list.len()];
        for (i, item) in list.iter().enumerate() {
            let row = infer(item, flat, depth + 1)?;
            if i == 0 {
                shape.extend(row)
            } else if shape[1..] != row {
                return Err(format!("ragged tensor at axis {depth}, item {i}"));
            }
        }
        Ok(shape)
    } else {
        flat.push(scalar(v).or_else(|e| large(v).ok_or(e))?);
        Ok(Vec::new())
    }
}

pub(super) fn tensor(dtype: DType, shape: Option<Vec<usize>>, v: &Value) -> Checked<Tensor> {
    if let Value::Bytes(b) = v {
        let shape = shape.ok_or("binary construction requires explicit dimensions")?;
        return Tensor::new(dtype, shape, (**b).clone());
    }
    if let Value::Dense(t) = v {
        if dtype != t.dtype() || shape.as_ref().is_some_and(|s| s != t.shape()) {
            return Err(format!(
                "tensor contract mismatch, got {}{:?}",
                t.dtype(),
                t.shape()
            ));
        }
        return Ok(*t.clone());
    }
    let mut flat = Vec::new();
    let inferred = infer(v, &mut flat, 0)?;
    if let Some(shape) = shape {
        // Empty lists cannot encode any trailing dimensions.
        if inferred != shape && !(inferred.last() == Some(&0) && shape.starts_with(&inferred)) {
            return Err(format!(
                "expected tensor shape {shape:?}, inferred {inferred:?}"
            ));
        }
        Tensor::from_values(dtype, shape, &flat)
    } else {
        Tensor::from_values(dtype, inferred, &flat)
    }
}

fn to_list(t: &Tensor) -> Checked<Value> {
    // A zero-sized tensor can still expand into millions of nested lists.
    // Charge every prefix that will actually be materialized, stopping at
    // the first empty axis. Dimensions after it do not allocate children.
    if t.shape().len() > 128 {
        return Err("tensor exceeds list materialization budget".into());
    }
    let mut remaining = LIMIT;
    let mut prefix = 1usize;
    for &n in t.shape() {
        prefix = prefix
            .checked_mul(n)
            .ok_or("tensor exceeds list materialization budget")?;
        remaining = remaining
            .checked_sub(prefix)
            .ok_or("tensor exceeds list materialization budget")?;
    }
    fn nest(t: &Tensor, shape: &[usize], i: &mut usize) -> Checked<Value> {
        if let Some((&d, rest)) = shape.split_first() {
            return (0..d)
                .map(|_| nest(t, rest, i))
                .collect::<Checked<_>>()
                .map(Value::List);
        }
        let v = extract(t, *i)?;
        *i += 1;
        Ok(v)
    }
    nest(t, t.shape(), &mut 0)
}

pub(super) fn gather(x: &Value, route: &Value, axis: usize) -> Checked<Value> {
    if axis == 0
        && let Some(rows) = super::columns::gather(x, route)
    {
        return rows;
    }
    let ids = indices(route)?;
    match x {
        Value::Quantized(q) if axis == 0 => q.gather(&ids),
        Value::Dense(t) => {
            let n = t.shape().get(axis).ok_or("gather axis out of bounds")?;
            if t.len() / (*n).max(1) > super::tensor_cells() / ids.len().max(1) && !ids.is_empty() {
                return Err("gather exceeds element budget".into());
            }
            t.gather(axis, &ids).map(|v| Value::Dense(Box::new(v)))
        }
        Value::List(xs) if axis == 0 => {
            let mut remaining = LIMIT;
            ids.iter()
                .map(|&i| {
                    let v = xs.get(i).ok_or("gather index out of bounds")?;
                    if !fits(v, &mut remaining) {
                        return Err("gather exceeds element budget".into());
                    }
                    Ok(v.clone())
                })
                .collect::<Checked<_>>()
                .map(Value::List)
        }
        Value::Bytes(b) if axis == 0 => ids
            .iter()
            .map(|&i| {
                b.as_slice()
                    .get(i)
                    .copied()
                    .ok_or_else(|| "gather index out of bounds".into())
            })
            .collect::<Checked<Vec<_>>>()
            .map(|v| Value::Bytes(Bytes::from(v).into())),
        _ => Err("gather needs a tensor, list or byte vector and a valid axis".into()),
    }
}

pub(super) fn index(x: &Value, key: &Value) -> Checked<Value> {
    if let Value::Tracked(v) = x {
        return super::ad::index(v, key);
    }
    if let Value::Mapped(axis, values) = x {
        return Ok(values[super::labeled::slot(axis, key)?].clone());
    }
    if let Value::Labeled(t) = x {
        return t.index(key);
    }
    if matches!(
        x,
        Value::Rows(_) | Value::Graph(_) | Value::Axis(_) | Value::Fixed(_)
    ) || matches!(x, Value::Exact(atom) if matches!(**atom, Atom::Set(_)))
    {
        return super::ordered::nth(x, integer(key)?);
    }
    if matches!(key, Value::List(_) | Value::Dense(_)) {
        return gather(x, key, 0);
    }
    let i = integer(key)?;
    match x {
        Value::List(xs) | Value::Tuple(xs) => xs
            .get(i)
            .cloned()
            .ok_or_else(|| format!("list index {i} out of bounds")),
        Value::Bytes(b) => b
            .as_slice()
            .get(i)
            .map(|&v| Value::Integer(v.into()))
            .ok_or_else(|| format!("byte index {i} out of bounds")),
        Value::Dense(t) => {
            let view = t.prefix(&[i])?;
            if view.shape().is_empty() {
                extract(&view, 0)
            } else {
                Ok(Value::Dense(Box::new(view)))
            }
        }
        _ => Err(format!("cannot index {}", x.kind())),
    }
}

pub(super) fn concat(parts: &[Value]) -> Checked<Value> {
    if matches!(parts.first(), Some(Value::Bytes(_))) {
        let mut out = vec![];
        for p in parts {
            let Value::Bytes(b) = p else {
                return Err("concat requires all bytes".into());
            };
            out.try_reserve(b.len())
                .map_err(|_| "byte length overflow")?;
            out.extend_from_slice(b.as_slice())
        }
        return Ok(Value::Bytes(Bytes::from(out).into()));
    }
    let ts = parts
        .iter()
        .map(|x| {
            if let Value::Dense(t) = x {
                Ok(&**t)
            } else {
                Err("concat requires all tensors")
            }
        })
        .collect::<StdResult<Vec<_>, _>>()?;
    Tensor::concat(&ts).map(|v| Value::Dense(Box::new(v)))
}

// The low level decoder distinguishes a complete stream (including Adler-32)
// from EOF while waiting for more bytes. Read::read_to_end alone cannot.
fn inflate_zlib(bytes: &[u8], limit: usize) -> Checked<Vec<u8>> {
    use flate2::{Decompress, FlushDecompress, Status as Stream};

    let mut decoder = Decompress::new(true);
    let mut output = Vec::new();
    let mut chunk = [0u8; 32 * 1024];
    loop {
        let start = decoder.total_in() as usize;
        let capacity = chunk.len().min((limit - output.len()).saturating_add(1));
        let status = decoder
            .decompress(
                &bytes[start..],
                &mut chunk[..capacity],
                FlushDecompress::None,
            )
            .map_err(|e| format!("invalid zlib stream: {e}"))?;
        let n = decoder.total_out() as usize - output.len();
        if n > limit - output.len() {
            return Err("zlib output exceeds maxBytes".into());
        }
        if let Some(reason) = ebo_memory::lacks(n) {
            return Err(reason);
        }
        output.try_reserve(n).map_err(|_| "zlib output too large")?;
        output.extend_from_slice(&chunk[..n]);
        let used = decoder.total_in() as usize;
        if status == Stream::StreamEnd {
            return if used == bytes.len() {
                Ok(output)
            } else {
                Err("trailing bytes after zlib stream".into())
            };
        }
        if used == start && n == 0 {
            return Err("incomplete zlib stream".into());
        }
    }
}

#[cfg(test)]
mod zlib_tests {
    use super::*;

    fn encoded(data: &[u8]) -> Vec<u8> {
        let input = Value::Bytes(Bytes::from(data.to_vec()).into());
        let Value::Bytes(bytes) = apply("compress", &[input]).unwrap() else {
            panic!("expected bytes");
        };
        bytes.as_slice().to_vec()
    }

    #[test]
    fn round_trip_and_inclusive_limit() {
        for size in [0, 1, 32767, 32768, 32769, 196608] {
            let input = vec![0x8a; size];
            let bytes = encoded(&input);
            assert_eq!(inflate_zlib(&bytes, size).unwrap(), input);
            if size > 0 {
                assert!(inflate_zlib(&bytes, size - 1).is_err());
            }
        }
    }

    #[test]
    fn rejects_corruption_short_inputs_and_trailing_data() {
        let mut bytes = encoded(b"first stream");
        for end in 0..bytes.len() {
            assert!(inflate_zlib(&bytes[..end], usize::MAX).is_err());
        }
        let both = [bytes.as_slice(), bytes.as_slice()].concat();
        assert!(inflate_zlib(&both, usize::MAX).is_err());
        *bytes.last_mut().unwrap() ^= 1;
        assert!(inflate_zlib(&bytes, usize::MAX).is_err());
    }
}

fn apply(name: &str, args: &[Value]) -> Checked<Value> {
    if let [Value::Labeled(t)] = args
        && matches!(
            name,
            "shapeOf" | "dtype" | "toList" | "byteLength" | "tensorBytes"
        )
    {
        return apply(name, &[Value::Dense(Box::new(t.positional()?))]);
    }
    match (name, args) {
        ("shapeOf", [Value::Cells(t)]) => Ok(Value::List(
            t.shape()
                .iter()
                .map(|n| Value::Integer(*n as i64))
                .collect(),
        )),
        ("dtype", [Value::Cells(t)]) => Ok(Value::String(
            t.dtype().ok_or("untyped feature cells")?.to_string().into(),
        )),
        ("fromBase64", [Value::String(s)]) => Bytes::from_base64(s).map(|b| Value::Bytes(b.into())),
        ("fromHex", [Value::String(s)]) => Bytes::from_hex(s).map(|b| Value::Bytes(b.into())),
        ("toHex", [Value::Bytes(b)]) => Ok(Value::String(b.hex().into())),
        ("compress", [Value::Bytes(b)]) => {
            use std::io::Write;
            let mut encoder =
                flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
            encoder.write_all(b.as_slice()).map_err(|e| e.to_string())?;
            let bytes = encoder.finish().map_err(|e| e.to_string())?;
            Ok(Value::Bytes(Bytes::from(bytes).into()))
        }
        ("decompress", [Value::Bytes(b), rest @ ..]) if rest.len() <= 1 => {
            let limit = rest.first().map(integer).transpose()?.unwrap_or(usize::MAX);
            let bytes = inflate_zlib(b.as_slice(), limit)?;
            Ok(Value::Bytes(Bytes::from(bytes).into()))
        }
        ("toBase64", [Value::Bytes(b)]) => Ok(Value::String(b.base64().into())),
        ("byteLength", [Value::Bytes(b)]) => Ok(Value::Integer(b.len() as i64)),
        ("byteLength", [Value::Dense(t)]) => Ok(Value::Integer(t.byte_len() as i64)),
        ("tensor", [Value::String(s), x]) => {
            tensor(s.parse()?, None, x).map(|v| Value::Dense(Box::new(v)))
        }
        ("tensor", [Value::String(s), shape, x]) => {
            tensor(s.parse()?, Some(indices(shape)?), x).map(|v| Value::Dense(Box::new(v)))
        }
        ("tensorBytes", [Value::Dense(t)]) => Ok(Value::Bytes(t.bytes().into())),
        ("shapeOf", [Value::Dense(t)]) => Ok(Value::List(
            t.shape()
                .iter()
                .map(|n| Value::Integer(*n as i64))
                .collect(),
        )),
        ("dtype", [Value::Dense(t)]) => Ok(Value::String(t.dtype().to_string().into())),
        ("toList", [Value::Dense(t)]) => to_list(t),
        ("toList", [Value::Bytes(b)]) if b.len() <= LIMIT => Ok(Value::List(
            b.as_slice()
                .iter()
                .map(|v| Value::Integer(i64::from(*v)))
                .collect(),
        )),
        ("reshape", [Value::Dense(t), shape]) => t
            .reshape(indices(shape)?)
            .map(|v| Value::Dense(Box::new(v))),
        ("slice", [Value::Bytes(b), a, z]) => b
            .slice(integer(a)?..integer(z)?)
            .map(|b| Value::Bytes(b.into())),
        ("slice", [Value::Dense(t), a, z]) => t
            .slice(0, integer(a)?..integer(z)?)
            .map(|v| Value::Dense(Box::new(v))),
        ("slice", [Value::Dense(t), axis, a, z]) => t
            .slice(integer(axis)?, integer(a)?..integer(z)?)
            .map(|v| Value::Dense(Box::new(v))),
        ("gather", [x, route, axis]) => gather(x, route, integer(axis)?),
        _ => Err(format!("invalid binary arguments to {name}")),
    }
}

impl Engine<'_> {
    pub(super) fn dtype_head(&self, env: &Env, node: &Node) -> Option<DType> {
        let head = node.first_child()?;
        if node.kind() != Kind::Index {
            return None;
        }
        self.native_name(env, &head)?.parse().ok()
    }

    pub(super) fn index_expr(&mut self, env: &Env, node: &Node) -> Result<Value> {
        let mut args = node.children();
        let head = args.next().unwrap();
        if super::features::optional(node) {
            return Err(self.error(
                env,
                node,
                "T001",
                "optional cells are a tensor contract, not an indexing operation",
            ));
        }
        if let Some(dtype) = self.dtype_head(env, node) {
            let elements = args
                .map(|arg| self.eval(env, &arg))
                .collect::<Result<_>>()?;
            return tensor(dtype, None, &Value::List(elements))
                .map(|v| Value::Dense(Box::new(v)))
                .map_err(|e| self.error(env, node, "B001", e));
        }
        let mut value = self.eval(env, &head)?;
        if let Value::Cells(c) = &value {
            let keys = args
                .map(|k| self.eval(env, &k))
                .collect::<Result<Vec<_>>>()?;
            return c.index(&keys).map_err(|e| self.error(env, node, "F001", e));
        }
        for arg in args {
            let key = self.eval(env, &arg)?;
            value = self.at_key(env, node, &arg, value, key)?;
        }
        Ok(value)
    }

    /// The part of a value that a key at `arg` selects.
    pub(super) fn at_key(
        &mut self,
        env: &Env,
        node: &Node,
        arg: &Node,
        value: Value,
        key: Value,
    ) -> Result<Value> {
        if matches!(value, Value::Snapshot(_) | Value::Module(_))
            || (matches!(value, Value::Graph(_)) && matches!(key, Value::Iri(_) | Value::Term(_)))
            || matches!(&value, Value::Question(q) if matches!(q.kind(), "graph" | "snapshot"))
        {
            return self.bind_subject(env, arg, value, key);
        }
        if let Value::Question(q) = &value {
            return Err(self.error(
                env,
                node,
                "K001",
                format!("a value inside a {} has no proof replay", q.kind()),
            ));
        }
        index(&value, &key).map_err(|e| self.error(env, arg, "B001", e))
    }

    pub(super) fn dense_contract(
        &mut self,
        env: &Env,
        target: &Node,
        value: &mut Value,
        name: &str,
    ) -> Result<bool> {
        let Some(dtype) = self.dtype_head(env, target) else {
            return Ok(false);
        };
        if let Some(checked) = self.feature_contract(env, target, dtype, value)? {
            *value = checked;
            return Ok(true);
        }
        let dims = target
            .children()
            .skip(1)
            .map(|dim| self.eval(env, &dim))
            .collect::<Result<Vec<_>>>()?;
        let (shape, axes) =
            super::labeled::dimensions(&dims).map_err(|e| self.error(env, target, "T001", e))?;
        let bytes = ebo_binary::elements(&shape)
            .and_then(|n| dtype.byte_len(n))
            .map_err(|e| self.error(env, target, "T001", e))?;
        let checked = super::labeled::contract(value, dtype, shape.clone(), axes)
            .map_err(|e| self.error(env, target, "T001", format!("{name}: {e}")))?;
        let check = Check {
            site: self.site(env, target),
            variable: name.into(),
            value: format!("{dtype}{shape:?} ({bytes} bytes)"),
            expected: target.text().to_string(),
            snapshot: None,
            status: Status::Established,
            reason: "validated row-major shape, element representation and byte length".into(),
            evidence: None,
        };
        self.checked(check);
        *value = checked;
        Ok(true)
    }

    pub(super) fn binary_builtin(
        &mut self,
        env: &Env,
        node: &Node,
        name: &str,
        args: &Args,
    ) -> Result<Value> {
        let xs = args
            .positional
            .iter()
            .map(|n| self.eval(env, n))
            .collect::<Result<Vec<_>>>()?;
        if name == "shapeOf"
            && let [Value::Iri(class)] = xs.as_slice()
        {
            let (_, shape) = self.class_shape(env, &args.positional[0], class)?;
            return Ok(Value::Shape(shape));
        }
        if super::ad::tracked(&xs) {
            return super::ad::apply(name, &xs).map_err(|e| self.error(env, node, "N003", e));
        }
        apply(name, &xs).map_err(|e| self.error(env, node, "B001", e))
    }
}

/// Recognize just literal trees. Never invoke arbitrary code during a static
/// check, including a function that happens to have a familiar spelling.
fn closed(node: &Node) -> Option<Checked<Value>> {
    let first = node.first_token()?;
    match node.kind() {
        Kind::Group => closed(&node.first_child()?),
        Kind::List => Some(
            node.children()
                .map(|n| closed(&n))
                .collect::<Option<Vec<_>>>()?
                .into_iter()
                .collect::<Checked<_>>()
                .map(Value::List),
        ),
        Kind::Literal if node.first_child().is_none() => Some(match first.kind() {
            Kind::ByteLiteral => literal(first.text()).map(|b| Value::Bytes(b.into())),
            Kind::Bool => Ok(Value::Bool(first.text() == "true")),
            Kind::Number => exact::parse_number(first.text())
                .map(Value::from_atom)
                .map_err(|e| e.message),
            _ => return None,
        }),
        Kind::Unary if first.kind() == Kind::Minus => {
            let n = node.first_child()?;
            if n.kind() != Kind::Literal || n.first_token()?.kind() != Kind::Number {
                return None;
            }
            let atom = exact::parse_number(n.first_token()?.text()).ok()?;
            Some(Ok(Value::from_atom(match atom {
                Atom::Num(n) => Atom::Num(-n),
                Atom::Decimal(n, _) => Atom::Decimal(-n, true),
                _ => return None,
            })))
        }
        _ => None,
    }
}
pub(crate) fn static_tensor(dtype: DType, annotation: &Node, n: &Node) -> Option<Checked<Tensor>> {
    let dims = annotation
        .children()
        .skip(1)
        .map(|n| closed(&n))
        .collect::<Option<Vec<_>>>()?;
    let value = closed(n)?;
    Some((|| {
        let shape = dims
            .into_iter()
            .map(|v| match v? {
                Value::List(xs) => Ok(xs.len()),
                v => integer(&v),
            })
            .collect::<Checked<Vec<_>>>()?;
        tensor(dtype, Some(shape), &value?)
    })())
}
