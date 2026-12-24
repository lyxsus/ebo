//! A demand-driven continuation represented by the entry, linked input pins
//! and a validated prefix of replies. No closures, handles or grants on wire.
mod resident;
use super::{Engine, Env, Reader, Value, binary, calls::Args, neural::LIMIT};
use crate::tensor::{Float, Precision};
use ebo_binary::{Bytes, DType, Scalar, Tensor};
use ebo_modules::{Program, content_id};
use ebo_syntax::Node;
pub use resident::{Accepted, Pause, Resident};
use serde::{Deserialize, Serialize};
use serde_json::{Value as Json, json};
use std::sync::Arc;

pub const MAX_BYTES: usize = 64 << 20;
const PROFILE: &str = "ebo-session/1:cpu-checked";
const METAL: &str = "ebo-session/1:metal-checked";
type Checked<T> = Result<T, String>;

pub(super) fn digest(x: &impl Serialize) -> Checked<String> {
    let bytes = serde_json::to_vec(x).map_err(|e| e.to_string())?;
    if bytes.len() > MAX_BYTES {
        return Err("checkpoint exceeds 64 MiB".into());
    }
    Ok(content_id(&bytes))
}

// Keep module sharing and import targets, but drop machine-local absolute paths.
pub(super) fn identity(program: &Program) -> Checked<String> {
    let mut pins = Vec::new();
    for m in program.modules() {
        let mut edges: Vec<_> = m
            .imports
            .iter()
            .map(|(span, id)| (u32::from(span.start()), id))
            .collect();
        edges.sort_unstable();
        pins.push((
            &m.digest,
            edges,
            m.explicit(),
            ebo_modules::standard::REVISION,
        ));
    }
    digest(&pins)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Contract {
    pub dtype: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shape: Option<Vec<usize>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub id: String,
    pub channel: String,
    pub contract: Contract,
    pub payload: Json,
    pub module: usize,
    pub offset: u32,
    pub ordinal: usize,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reply {
    pub id: String,
    pub value: Json,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    request: Request,
    value: Json,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Checkpoint {
    profile: String,
    session: String,
    target: String,
    program: String,
    datasets: Vec<(usize, String, String)>,
    receipts: Vec<Receipt>,
    pending: Option<Request>,
    result: Option<Json>,
    seal: String,
}

impl Checkpoint {
    pub fn session(&self) -> &str {
        &self.session
    }
    pub fn target(&self) -> &str {
        &self.target
    }
    pub fn accepted(&self) -> usize {
        self.receipts.len()
    }
    /// A duplicate is idempotent only with a matching value and live grant.
    pub fn duplicate(&self, reply: &Reply, permit: &str) -> Checked<bool> {
        duplicate(&self.receipts, reply, permit)
    }
    pub fn pending(&self) -> Option<&Request> {
        self.pending.as_ref()
    }
    pub fn result(&self) -> Option<&Json> {
        self.result.as_ref()
    }
    pub fn start(
        program: &Program,
        read: &mut Reader<'_>,
        target: &str,
        session: &str,
    ) -> Checked<Self> {
        Self::initial(identity(program)?, target, session, PROFILE)?.reduce(program, read)
    }
    fn initial(program: String, target: &str, session: &str, profile: &str) -> Checked<Self> {
        if session.trim().is_empty() || session.len() > 256 {
            return Err("expected 1–256 byte session identity".into());
        }
        Ok(Self {
            profile: profile.into(),
            session: session.into(),
            target: target.into(),
            program,
            datasets: vec![],
            receipts: vec![],
            pending: None,
            result: None,
            seal: String::new(),
        })
    }

    fn checksum(&self) -> Checked<String> {
        digest(&(
            &self.profile,
            &self.session,
            &self.target,
            &self.program,
            &self.datasets,
            &self.receipts,
            &self.pending,
            &self.result,
        ))
    }
    /// Tamper detection for trusted local storage. A digest cannot authenticate a sender.
    pub fn inspect(&self) -> Checked<()> {
        if !matches!(self.profile.as_str(), PROFILE | METAL)
            || self.pending.is_some() == self.result.is_some()
            || self.checksum()? != self.seal
        {
            return Err("invalid checkpoint profile, state or integrity digest".into());
        }
        Ok(())
    }
    pub fn replay(&self, program: &Program, read: &mut Reader<'_>) -> Checked<()> {
        self.inspect()?;
        if self.profile != PROFILE {
            return Err("Metal checkpoint requires a resident Metal evaluator".into());
        }
        if self.program != identity(program)? {
            return Err("stale checkpoint: source or import changed".into());
        }
        if self.clone().reduce(program, read)?.seal != self.seal {
            return Err("stale checkpoint: dataset, pending request or result changed".into());
        }
        Ok(())
    }
    /// The caller supplies a live channel grant for this operation only. Even
    /// a previously accepted reply cannot authorize a subsequent observation.
    pub fn resume(
        &self,
        program: &Program,
        read: &mut Reader<'_>,
        reply: Reply,
        permit: &str,
    ) -> Checked<Self> {
        self.replay(program, read)?;
        if self.duplicate(&reply, permit)? {
            return Ok(self.clone());
        }
        let request = self
            .pending
            .as_ref()
            .filter(|r| r.id == reply.id)
            .ok_or("stale or unknown request identity")?;
        if request.channel != permit {
            return Err("channel denied".into());
        }
        let mut next = self.clone();
        next.receipts.push(Receipt {
            request: request.clone(),
            value: reply.value,
        });
        next.reduce(program, read)
    }

    fn reduce(self, program: &Program, read: &mut Reader<'_>) -> Checked<Self> {
        let mut engine = Engine::new(program, read);
        self.evaluate(&mut engine, None)
    }
    fn evaluate<'e>(mut self, engine: &mut Engine<'e>, live: Option<Handler<'e>>) -> Checked<Self> {
        let bytes = if live.is_some() {
            serde_json::to_vec(&self.receipts)
                .map_err(|e| e.to_string())?
                .len()
        } else {
            0
        };
        engine.observations = Some(Journal {
            prefix: digest(&(&self.profile, &self.session, &self.target, &self.program))?,
            live,
            bytes,
            receipts: std::mem::take(&mut self.receipts),
            index: 0,
            pending: None,
            datasets: Vec::new(),
        });
        let result = engine.run_checked(Some(&self.target));
        let journal = engine.observations.take().unwrap();
        self.result = match result {
            Ok(report) if journal.pending.is_none() => Some(wire(&report.values[0].1)?),
            Err(e) if e.code == "S001" && journal.pending.is_some() => None,
            Err(e) => return Err(e.to_string()),
            Ok(_) => return Err("observation escaped a suspended context".into()),
        };
        if journal.index != journal.receipts.len() {
            return Err("unused observation receipt".into());
        }
        if !journal.datasets.starts_with(&self.datasets) {
            return Err("stale dataset revision".into());
        }
        self.datasets = journal.datasets;
        self.pending = journal.pending;
        self.receipts = journal.receipts;
        self.seal = self.checksum()?;
        Ok(self)
    }
}

fn duplicate(receipts: &[Receipt], reply: &Reply, permit: &str) -> Checked<bool> {
    let Some(old) = receipts.iter().find(|r| r.request.id == reply.id) else {
        return Ok(false);
    };
    if old.request.channel != permit {
        return Err("channel denied".into());
    }
    if digest(&old.value)? != digest(&reply.value)? {
        return Err("conflicting duplicate reply".into());
    }
    Ok(true)
}

type DatasetPin = (usize, String, String);
type Handler<'a> =
    &'a mut dyn FnMut(&Request, &[Receipt], &[DatasetPin], usize) -> Checked<Accepted>;
pub(super) struct Journal<'a> {
    prefix: String,
    live: Option<Handler<'a>>,
    bytes: usize,
    receipts: Vec<Receipt>,
    index: usize,
    pending: Option<Request>,
    datasets: Vec<(usize, String, String)>,
}
impl Journal<'_> {
    pub(super) fn record(&mut self, owner: usize, path: String, bytes: &[u8]) -> Checked<()> {
        let pin = (owner, path, content_id(bytes));
        self.prefix = digest(&(&self.prefix, "dataset", &pin))?;
        self.datasets.push(pin);
        Ok(())
    }
    fn demand(&mut self, mut req: Request) -> Checked<Option<Value>> {
        if self.index >= 65536 {
            return Err("observation limit reached".into());
        }
        req.ordinal = self.index;
        req.id = digest(&(&self.prefix, "request", &req))?;
        let value = if let Some(receipt) = self.receipts.get(self.index) {
            if req != receipt.request {
                return Err("receipt does not match request at this revision".into());
            }
            req.contract.decode(&receipt.value)?
        } else if let Some(live) = &mut self.live {
            let accepted = live(&req, &self.receipts, &self.datasets, self.bytes)?;
            if accepted.receipt.request != req {
                return Err("stale resident request".into());
            }
            self.bytes = accepted.bytes;
            self.receipts.push(accepted.receipt);
            accepted.value
        } else {
            self.pending = Some(req);
            return Ok(None);
        };
        self.prefix = digest(&("receipt", &self.receipts[self.index]))?;
        self.index += 1;
        Ok(Some(value))
    }
}

pub(super) fn wire(v: &Value) -> Checked<Json> {
    Ok(match v {
        Value::Cells(c) => {
            let states = c
                .entries()
                .map(|(status, v, reason)| {
                    let value = v.map(wire).transpose()?;
                    Ok(json!({"status":status,"value":value,"reason":reason}))
                })
                .collect::<Checked<Vec<_>>>()?;
            json!({"axes":wire(&c.axis_values())?,"dtype":c.dtype().map(|d|d.to_string()),"snapshot":c.snapshot(),"cells":states})
        }
        Value::Labeled(x) => {
            json!({"tensor":wire(&Value::Dense(Box::new(x.positional()?)))?,"axes":wire(&x.axis_values())?})
        }
        Value::Axis(a) => {
            json!({"space":a.space(),"snapshot":a.snapshot(),"keys":a.keys().iter().map(|k|k.text()).collect::<Vec<_>>()})
        }
        Value::Quantized(q) => q.wire()?,
        Value::Optimizer(s) => {
            json!({"optimizer":s.describe(),"checkpoint":s.checkpoint().base64()})
        }
        Value::Stream(s) => json!({"stream":s.id()}),
        Value::Integer(n) => json!(n),
        Value::Null => Json::Null,
        Value::Bool(b) => json!(b),
        Value::String(s) => json!(**s),
        Value::Iri(i) => json!({"iri":i.as_str()}),
        Value::Rows(rows) => {
            let keys = rows
                .keys
                .keys()
                .map(|key| {
                    key.iter()
                        .map(|v| match v {
                            crate::Ground::Iri(i) => Ok(json!({"iri":i.as_str()})),
                            _ => Err("session rows currently require IRI bindings".to_owned()),
                        })
                        .collect::<Checked<Vec<_>>>()
                })
                .collect::<Checked<Vec<_>>>()?;
            json!({"columns":rows.columns,"rows":keys})
        }
        Value::Float(f) => json!(f.value()),
        Value::Bytes(b) => json!({"base64":b.base64()}),
        Value::Dense(t) => {
            json!({"dtype":t.dtype().to_string(),"shape":t.shape(),"base64":t.bytes().base64()})
        }
        Value::Exact(n) => json!({"exact":n.to_string()}),
        Value::Record(fields) => {
            let tree = fields
                .iter()
                .map(|(k, v)| Ok((k.clone(), wire(v)?)))
                .collect::<Checked<std::collections::BTreeMap<_, _>>>()?;
            json!({"record":tree})
        }
        Value::Tuple(xs) => json!({"tuple":xs.iter().map(wire).collect::<Checked<Vec<_>>>()?}),
        Value::Mapped(axis, values) => {
            json!({"axis":wire(&Value::Axis(axis.clone()))?,"mapped": values.iter().map(wire).collect::<Checked<Vec<_>>>()?})
        }
        Value::List(xs) => Json::Array(xs.iter().map(wire).collect::<Checked<_>>()?),
        _ => return Err(format!("{} cannot cross a session boundary", v.kind())),
    })
}

fn flatten(value: &Json, shape: &[usize], dtype: DType, flat: &mut Vec<Scalar>) -> Checked<()> {
    if let Some((&n, rest)) = shape.split_first() {
        let row = value
            .as_array()
            .filter(|xs| xs.len() == n)
            .ok_or("tensor shape mismatch")?;
        for x in row {
            flatten(x, rest, dtype, flat)?
        }
    } else {
        flat.push(if dtype.float() {
            Scalar::Float(value.as_f64().ok_or("expected numeric tensor element")?)
        } else if dtype.integer() {
            Scalar::Int(
                value
                    .as_i64()
                    .map(i128::from)
                    .or_else(|| value.as_u64().map(i128::from))
                    .ok_or("expected integer tensor element")?,
            )
        } else {
            Scalar::Bool(value.as_bool().ok_or("expected Bool tensor element")?)
        });
    }
    Ok(())
}
impl Contract {
    fn decode(&self, v: &Json) -> Checked<Value> {
        if let Some(shape) = &self.shape {
            let dtype = self.dtype.parse()?;
            let tensor = if let Some(bytes) = v.get("base64").and_then(Json::as_str) {
                if v.get("dtype") != Some(&json!(self.dtype))
                    || v.get("shape") != Some(&json!(shape))
                    || v.as_object().unwrap().len() != 3
                {
                    return Err("tensor contract mismatch".into());
                }
                Tensor::new(dtype, shape.clone(), Bytes::from_base64(bytes)?)?
            } else {
                if ebo_binary::elements(shape)? > LIMIT {
                    return Err("use binary tensor reply above the list limit".into());
                }
                let mut flat = vec![];
                flatten(v, shape, dtype, &mut flat)?;
                Tensor::from_values(dtype, shape.clone(), &flat)?
            };
            if dtype.float() {
                for i in 0..tensor.len() {
                    if matches!(tensor.get(i)?,Scalar::Float(f) if !f.is_finite()) {
                        return Err("nonfinite observation".into());
                    }
                }
            }
            return Ok(Value::Dense(Box::new(tensor)));
        }
        let bad = || format!("observation expected {}", self.dtype);
        Ok(match self.dtype.as_str() {
            "Int" => Value::Integer(v.as_i64().ok_or_else(bad)?),
            "String" => Value::String(v.as_str().ok_or_else(bad)?.into()),
            "Bool" => Value::Bool(v.as_bool().ok_or_else(bad)?),
            "Bytes" => Value::Bytes(Bytes::from_base64(v.as_str().ok_or_else(bad)?)?.into()),
            "IRI" => Value::Iri(Arc::new(
                oxrdf::NamedNode::new(v.as_str().ok_or_else(bad)?).map_err(|e| e.to_string())?,
            )),
            "Float32" | "Float64" => Value::Float(
                Float::new(
                    if self.dtype == "Float32" {
                        Precision::Float32
                    } else {
                        Precision::Float64
                    },
                    v.as_f64().ok_or_else(bad)?,
                )
                .map_err(|_| bad())?,
            ),
            _ => return Err(bad()),
        })
    }
}

impl Engine<'_> {
    fn observation_contract(
        &mut self,
        env: &Env,
        ty: &Node,
    ) -> ebo_modules::Result<Option<Contract>> {
        if let Some(dtype) = self.dtype_head(env, ty) {
            let mut shape = Vec::new();
            for axis in ty.children().skip(1) {
                let dim = binary::integer(&self.eval(env, &axis)?)
                    .map_err(|e| self.error(env, &axis, "S002", e))?;
                shape.push(dim);
            }
            if shape.len() > 64
                || !ebo_binary::elements(&shape)
                    .and_then(|n| dtype.byte_len(n))
                    .is_ok_and(|len| len <= MAX_BYTES / 2)
            {
                return Err(self.error(env, ty, "S002", "observation exceeds tensor limits"));
            }
            return Ok(Some(Contract {
                dtype: dtype.to_string(),
                shape: Some(shape),
            }));
        }
        let Some(name) = self.native_name(env, ty) else {
            return Ok(None);
        };
        let dtype = match name.as_str() {
            "IRI" | "Iri" => "IRI",
            "Bytes" | "Buffer" => "Bytes",
            n @ ("Bool" | "Int" | "String" | "Float32" | "Float64") => n,
            _ => return Ok(None),
        };
        Ok(Some(Contract {
            dtype: dtype.into(),
            shape: None,
        }))
    }
    pub(super) fn observe(
        &mut self,
        env: &Env,
        node: &Node,
        args: &Args,
    ) -> ebo_modules::Result<Value> {
        let bad = |s: &Self, msg: &str| s.error(env, node, "S002", msg);
        if self.observations.is_none() {
            return Err(bad(self, "observe requires an explicit session"));
        }
        if self.suspended > 0 || self.differentiating || self.ad_depth > 0 {
            return Err(bad(
                self,
                "resolve the branch and acquire observations outside differentiation",
            ));
        }
        let pos = &args.positional;
        let Value::String(channel) = self.eval(env, &pos[0])? else {
            return Err(bad(self, "expected an observation channel string"));
        };
        if channel.trim().is_empty() || channel.len() > 256 {
            return Err(bad(self, "invalid observation channel"));
        }
        let explicit = pos
            .get(1)
            .map(|n| self.observation_contract(env, n))
            .transpose()?
            .flatten();
        let (contract, payload) = if let Some(ty) = explicit {
            (ty, pos.get(2))
        } else {
            let ty = self
                .active
                .last()
                .map(|(_, id)| self.program.binding(*id))
                .filter(|b| b.body().as_ref() == Some(node))
                .and_then(|b| b.annotation()?.first_child());
            let ty = ty.filter(|_| pos.len() <= 2).ok_or_else(|| {
                bad(
                    self,
                    "provide an observation contract or a direct annotation",
                )
            })?;
            (
                self.observation_contract(env, &ty)?
                    .ok_or_else(|| bad(self, "unsupported observation contract"))?,
                pos.get(1),
            )
        };
        let payload = match payload {
            Some(n) => wire(&self.eval(env, n)?).map_err(|e| bad(self, &e))?,
            None => Json::Null,
        };
        self.typed_request(env, node, channel.to_string(), contract, payload)
    }

    pub(super) fn typed_request(
        &mut self,
        env: &Env,
        node: &Node,
        channel: String,
        contract: Contract,
        payload: Json,
    ) -> ebo_modules::Result<Value> {
        let bad = |s: &Self, msg: &str| s.error(env, node, "S002", msg);
        if self.observations.is_none()
            || self.suspended > 0
            || self.differentiating
            || self.ad_depth > 0
        {
            return Err(bad(
                self,
                "observations require an explicit session outside differentiation and unresolved branches",
            ));
        }
        if channel.trim().is_empty() || channel.len() > 256 {
            return Err(bad(self, "invalid observation channel"));
        }
        let req = Request {
            id: String::new(),
            ordinal: 0,
            channel,
            contract,
            payload,
            module: self.module_of(env.instance),
            offset: node.text_range().start().into(),
        };
        self.observations
            .as_mut()
            .unwrap()
            .demand(req)
            .map_err(|e| bad(self, &e))?
            .ok_or_else(|| self.error(env, node, "S001", "waiting for a typed observation"))
    }
}
