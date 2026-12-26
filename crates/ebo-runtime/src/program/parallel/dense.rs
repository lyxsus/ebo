//! Eligibility only. Bind the original source digest, roles, descriptors and
//! actual payload digests in the host before using offline_call. No implicit
//! dispatch, JSON conversion or changes to strict value scheduling.
use super::{Plan, SOURCE_LIMIT, plan::link};
use ebo_binary::{Archive, Bytes, Scalar, Tensor};
use ebo_modules::{Binding, KindOfBinding, Program, Target};
use ebo_syntax::{Kind, Node};
use std::collections::BTreeMap;

type Result<T> = std::result::Result<T, String>;

/// One canonical SafeTensors activation, row-major little-endian Float64.
/// The shape comes from the linked plan, never from the incoming payload.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Activation([usize; 2]);

impl Activation {
    pub const MAX_BYTES: usize = 1024;
    pub const NAME: &'static str = "activation";

    pub fn shape(self) -> [usize; 2] {
        self.0
    }

    fn bounded(rows: usize, cols: usize) -> Result<Self> {
        let cells = rows
            .checked_mul(cols)
            .filter(|n| (1..=Self::MAX_BYTES / 8).contains(n))
            .ok_or("invalid activation size")?;
        let spec = Self([rows, cols]);
        // Include the exact canonical header in the admission budget.
        let zero = Tensor::from_values(
            "Float64".parse()?,
            spec.0.to_vec(),
            &vec![Scalar::Float(0.0); cells],
        )?;
        spec.encode(&zero)?;
        Ok(spec)
    }

    pub fn encode(self, tensor: &Tensor) -> Result<Bytes> {
        if tensor.shape() != self.0 || tensor.dtype() != "Float64".parse()? {
            return Err("expected planned Float64 matrix".into());
        }
        for i in 0..tensor.len() {
            if !matches!(tensor.get(i)?, Scalar::Float(x) if x.is_finite()) {
                return Err("nonfinite activation".into());
            }
        }
        let bytes = Archive::encode(
            &BTreeMap::from([(Self::NAME.into(), tensor.clone())]),
            BTreeMap::new(),
        )?;
        if bytes.len() > Self::MAX_BYTES {
            return Err("activation archive exceeds budget".into());
        }
        Ok(bytes)
    }

    pub fn decode(self, raw: &[u8]) -> Result<Tensor> {
        if raw.is_empty() || raw.len() > Self::MAX_BYTES {
            return Err("invalid activation length".into());
        }
        let archive = Archive::decode(raw.to_vec().into())?;
        if archive.tensors().len() != 1 || !archive.metadata().is_empty() {
            return Err("unexpected archive fields".into());
        }
        let tensor = archive
            .tensors()
            .get(Self::NAME)
            .ok_or("missing activation")?;
        if self.encode(tensor)?.as_slice() != raw {
            return Err("noncanonical activation".into());
        }
        Ok(tensor.clone())
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct DenseCut {
    pub source_sha256: String,
    pub entry: String,
    pub producer: String,
    pub consumer: String,
    pub activation: Activation,
    pub output: Activation,
}

impl Plan {
    /// Recognize entry() = consumer(producer()) with public local functions.
    /// The producer is relu(linear(X,W)), the consumer is linear(h,V).
    /// All constants must be rectangular Float64 literals. Values and numeric
    /// agreement still require checks at execution and receipt time.
    pub fn dense_cut(location: &str, text: &str, entry: &str) -> Result<DenseCut> {
        if text.len() > SOURCE_LIMIT {
            return Err("dense source exceeds 64 KiB".into());
        }
        let p = link(location, text)?;
        let m = p.module(0);
        for node in m.root.children() {
            match node.kind() {
                Kind::Definition => (),
                Kind::Open
                    if node.first_child().is_some_and(|n| {
                        n.kind() == Kind::Reference
                            && n.first_token()
                                .is_some_and(|t| matches!(t.text(), "std::nn" | "std::tensor"))
                    }) =>
                {
                    ()
                }
                _ => return Err("unsupported dense module statement".into()),
            }
        }
        if m.locals.len() != 3 {
            return Err("expected exactly three local functions".into());
        }
        let root = function(&p, entry, 0)?;
        let (outer, [inner]) = call(&root.body().unwrap())?;
        let (inner, []) = call(&inner)?;
        let consumer = local(&p, &outer, 1)?;
        let producer = local(&p, &inner, 0)?;
        if producer.key() == entry || consumer.key() == entry || producer.key() == consumer.key() {
            return Err("recursive dense cut".into());
        }
        let [linear] = native(&p, &producer.body().unwrap(), "relu")?;
        let [x, w] = native(&p, &linear, "linear")?;
        let [h, v] = native(&p, &consumer.body().unwrap(), "linear")?;
        if h.kind() != Kind::Reference
            || h.first_token().unwrap().text() != consumer.parameters()[0].text()
        {
            return Err("consumer must read the activation directly".into());
        }
        let [rows, k] = matrix(&p, &x)?;
        let [width, wk] = matrix(&p, &w)?;
        let [out, vk] = matrix(&p, &v)?;
        if k != wk || width != vk {
            return Err("linear input and weight widths differ".into());
        }
        Ok(DenseCut {
            source_sha256: m.digest.clone(),
            entry: entry.into(),
            producer: producer.key().into(),
            consumer: consumer.key().into(),
            activation: Activation::bounded(rows, width)?,
            output: Activation::bounded(rows, out)?,
        })
    }
}

fn function<'a>(p: &'a Program, name: &str, arity: usize) -> Result<&'a Binding> {
    let m = p.module(0);
    let id = *m.locals.get(name).ok_or("missing local function")?;
    let b = p.binding(id);
    if p.public_id(0, name, 0, &m.root)
        .map_err(|e| e.to_string())?
        != Some(id)
        || b.kind != KindOfBinding::Function
        || b.annotation().is_some()
        || b.parameters().len() != arity
        || b.statement.first_child().is_none_or(|params| {
            params.kind() != Kind::Parameters
                || params.children().any(|n| {
                    n.kind() != Kind::Parameter
                        || n.first_child().is_some()
                        || n.first_token().unwrap().kind() != Kind::Name
                })
        })
    {
        return Err("expected public function with plain parameters".into());
    }
    Ok(b)
}

fn local<'a>(p: &'a Program, node: &Node, arity: usize) -> Result<&'a Binding> {
    let name = node.first_token().unwrap();
    let b = function(p, name.text(), arity)?;
    if !matches!(p.resolve_expr(0,node),Ok(Target::Declaration(id)) if Some(&id)==p.module(0).locals.get(name.text()))
    {
        return Err("indirect dense call".into());
    }
    Ok(b)
}

fn call<const N: usize>(node: &Node) -> Result<(Node, [Node; N])> {
    if node.kind() != Kind::Call {
        return Err("expected direct call".into());
    }
    let mut args = node.children();
    let callee = args.next().ok_or("missing function")?;
    if callee.kind() != Kind::Reference || callee.first_token().unwrap().kind() != Kind::Name {
        return Err("expected direct name".into());
    }
    Ok((
        callee,
        args.collect::<Vec<_>>()
            .try_into()
            .map_err(|_| "wrong dense arity")?,
    ))
}

fn native<const N: usize>(p: &Program, node: &Node, name: &str) -> Result<[Node; N]> {
    let (callee, args) = call(node)?;
    if p.native(0, &callee).as_deref() != Some(name) {
        return Err(format!("expected native {name}"));
    }
    Ok(args)
}

fn matrix(p: &Program, node: &Node) -> Result<[usize; 2]> {
    let [dtype, rows] = native(p, node, "tensor")?;
    if dtype.kind() != Kind::Literal
        || dtype.first_token().unwrap().text() != r#""Float64""#
        || rows.kind() != Kind::List
    {
        return Err("expected Float64 matrix literal".into());
    }
    let height = rows.children().count();
    let width = rows.first_child().ok_or("empty matrix")?.children().count();
    for row in rows.children() {
        if row.kind() != Kind::List || width == 0 || row.children().count() != width {
            return Err("ragged or empty matrix".into());
        }
        for n in row.children() {
            let literal =
                if n.kind() == Kind::Unary && n.first_token().unwrap().kind() == Kind::Minus {
                    n.first_child().ok_or("missing operand")?
                } else {
                    n
                };
            let token = literal.first_token().ok_or("missing cell")?;
            if literal.kind() != Kind::Literal
                || literal.first_child().is_some()
                || token.kind() != Kind::Number
                || !token.text().parse::<f64>().is_ok_and(f64::is_finite)
            {
                return Err("expected finite numeric literal".into());
            }
        }
    }
    Ok([height, width])
}
