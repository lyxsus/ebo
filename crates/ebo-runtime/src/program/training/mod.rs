//! Immutable optimizer states with template-checked binary restart.
pub mod artifact;
mod params;
use super::{Engine, Env, Value, ad, array::Result, calls::Args, session, stream::Stream, tensor};
use crate::tensor::{Float, Precision};
use ebo_binary::Bytes;
use ebo_modules::content_id;
use ebo_syntax::Node;
use params::Params;
use serde::Serialize;
use serde_json::{Value as Json, json};
use std::{collections::BTreeMap, rc::Rc};

const PROFILE: &[u8] = b"ebo-opt/1/cpu-le\0";
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
enum Algorithm {
    Sgd,
    Adamw,
}

#[derive(Clone, Serialize)]
struct Config {
    kind: Algorithm,
    rate: f64,
    decay: f64,
    momentum: f64,
    beta1: f64,
    beta2: f64,
    epsilon: f64,
}

#[derive(Clone)]
pub struct State {
    config: Config,
    params: Params,
    step: u32,
    seed: Stream,
    pin: String,
    data_pin: Option<String>,
}

pub(super) fn signature(name: &str, n: usize) -> Option<(usize, &'static [&'static str])> {
    Some(match name {
        "sgd" | "adamw" if n == 2 => (2, &[]),
        "sgd" => (1, &["rate", "momentum", "decay", "rng", "model", "data"]),
        "adamw" => (
            1,
            &[
                "rate", "beta1", "beta2", "epsilon", "decay", "rng", "model", "data",
            ],
        ),
        "crossEntropy" | "restoreTraining" => (2, &[]),
        "trainingCheckpoint" | "modelInfo" | "moduleRevision" => (1, &[]),
        "modelBundle" => (2, &["provenance"]),
        "restoreModel" => (3, &[]),
        _ => return None,
    })
}

fn take<const N: usize>(input: &mut &[u8]) -> Result<[u8; N]> {
    let (field, rest) = input
        .split_first_chunk()
        .ok_or("truncated optimizer state")?;
    *input = rest;
    Ok(*field)
}

impl State {
    fn new(
        program: &ebo_modules::Program,
        kind: Algorithm,
        parameters: &Value,
        opts: &BTreeMap<String, Value>,
    ) -> Result<Self> {
        let read = |key: &str, default: f64| -> Result<f64> {
            let Some(v) = opts.get(key) else {
                return Ok(default);
            };
            tensor::cast(v, Precision::Float64)
                .map(|x| x.value())
                .map_err(|e| e.message)
        };
        let config = Config {
            kind,
            rate: read("rate", if kind == Algorithm::Sgd { 0.01 } else { 0.001 })?,
            decay: read("decay", 0.)?,
            momentum: read("momentum", 0.)?,
            beta1: read("beta1", 0.9)?,
            beta2: read("beta2", 0.999)?,
            epsilon: read("epsilon", 1e-8)?,
        };
        if config.rate <= 0.
            || config.decay < 0.
            || config.epsilon <= 0.
            || [config.momentum, config.beta1, config.beta2]
                .iter()
                .any(|b| !(0.0..1.0).contains(b))
        {
            return Err(
                "invalid optimizer configuration. Check rate, decay, epsilon and moments".into(),
            );
        }
        let seed = match opts.get("rng") {
            None => Stream::seed(0),
            Some(Value::Stream(s)) => **s,
            _ => return Err("rng expects a random stream".into()),
        };
        let params = Params::new(parameters)?;
        fn revision(value: &Value) -> Result<Json> {
            match value {
                Value::Labeled(t) if t.features.is_some() => {
                    let features = t.features.as_ref().unwrap();
                    let data = t.positional()?;
                    Ok(
                        json!({"features":features.input_revision()?, "dtype":data.dtype().to_string(),
                        "shape":data.shape(), "bytes":data.bytes().sha256()}),
                    )
                }
                Value::Float(f) => {
                    Ok(json!({"float":format!("{:?}",f.precision()),"bits":f.value().to_bits()}))
                }
                Value::Record(fields) => {
                    let tree = fields
                        .iter()
                        .map(|(key, value)| Ok((key.clone(), revision(value)?)))
                        .collect::<Result<BTreeMap<_, _>>>()?;
                    Ok(json!({"record":tree}))
                }
                Value::List(values) => values
                    .iter()
                    .map(revision)
                    .collect::<Result<_>>()
                    .map(Json::Array),
                _ => session::wire(value),
            }
        }
        let external = |key: &str| opts.get(key).map(revision).transpose();
        let data = external("data")?;
        let data_pin = data.as_ref().map(session::digest).transpose()?;
        let pin = session::digest(&(
            PROFILE,
            session::identity(program)?,
            &config,
            seed.id(),
            params.descriptor()?,
            external("model")?,
            data,
        ))?;
        Ok(Self {
            config,
            params,
            seed,
            pin,
            data_pin,
            step: 0,
        })
    }
    fn update(&self, kind: Algorithm, gradient: &Value) -> Result<Self> {
        if kind != self.config.kind {
            return Err("optimizer kind mismatch".into());
        }
        let step = self
            .step
            .checked_add(1)
            .ok_or("optimizer step budget exhausted")?;
        let params = self.params.update(gradient, &self.config, step)?;
        Ok(Self {
            params,
            step,
            ..self.clone()
        })
    }
    pub(super) fn member(&self, name: &str) -> Result<Option<Value>> {
        Ok(Some(match name {
            "params" => self.params.value(0)?,
            "first" => self.params.value(1)?,
            "second" => self.params.value(2)?,
            "step" => Value::Integer(self.step.into()),
            "rate" => Value::Float(
                Float::new(Precision::Float64, self.config.rate).map_err(|e| e.message)?,
            ),
            "rng" => Value::Stream(Box::new(
                self.seed.substream(&Value::Integer(self.step.into()))?,
            )),
            "pin" => Value::String(self.pin.clone().into()),
            "dataPin" => Value::String(
                self.data_pin
                    .clone()
                    .ok_or("this optimizer has no declared data input")?
                    .into(),
            ),
            "algorithm" => Value::String(
                match self.config.kind {
                    Algorithm::Sgd => "sgd",
                    Algorithm::Adamw => "adamw",
                }
                .into(),
            ),
            _ => return Ok(None),
        }))
    }
    pub fn describe(&self) -> Json {
        json!({"kind":"optimizer","config":self.config,"step":self.step,"pin":self.pin,"rootStream":self.seed.id()})
    }
    pub(super) fn checkpoint(&self) -> Bytes {
        let mut bytes = PROFILE.to_vec();
        bytes.extend(self.pin.as_bytes());
        bytes.extend(self.step.to_le_bytes());
        self.params.encode(&mut bytes, true);
        bytes.extend(content_id(&bytes).as_bytes());
        bytes.into()
    }
    fn restore(&self, b: &Bytes) -> Result<Self> {
        if self.step != 0 {
            return Err("restoreTraining expects the initial optimizer state".into());
        }
        if b.len() > session::MAX_BYTES || b.len() < PROFILE.len() + 132 {
            return Err("invalid checkpoint length".into());
        }
        let (body, checksum) = b.as_slice().split_at(b.len() - 64);
        if content_id(body).as_bytes() != checksum {
            return Err("training checkpoint checksum mismatch".into());
        }
        let mut rest = body
            .strip_prefix(PROFILE)
            .ok_or("unknown training checkpoint profile")?;
        if take::<64>(&mut rest)? != self.pin.as_bytes() {
            return Err("training checkpoint does not match the program, parameters, optimizer, stream, model or data".into());
        }
        let step = u32::from_le_bytes(take(&mut rest)?);
        let params = self.params.decode(&mut rest, Some(&self.config))?;
        if !rest.is_empty() {
            return Err("extra training checkpoint bytes".into());
        }
        if step == 0 && self.checkpoint() != *b {
            return Err("invalid initial optimizer values".into());
        }
        Ok(Self {
            params,
            step,
            ..self.clone()
        })
    }
}

impl Engine<'_> {
    pub(super) fn training_builtin(
        &mut self,
        env: &Env,
        node: &Node,
        name: &str,
        args: &Args,
    ) -> ebo_modules::Result<Value> {
        let xs = args
            .positional
            .iter()
            .map(|x| self.eval(env, x))
            .collect::<ebo_modules::Result<Vec<_>>>()?;
        let opts = args
            .named
            .iter()
            .map(|(k, x)| Ok((k.clone(), self.eval(env, x)?)))
            .collect::<ebo_modules::Result<BTreeMap<_, _>>>()?;
        let opt = |s| Value::Optimizer(Rc::new(s));
        let kind = if name == "sgd" {
            Algorithm::Sgd
        } else {
            Algorithm::Adamw
        };
        let result = match (name, xs.as_slice()) {
            ("modelBundle", [params, contract]) => {
                artifact::bundle(params, contract, opts.get("provenance"))
                    .map(|b| Value::Bytes(b.into()))
            }
            ("restoreModel", [template, contract, Value::Bytes(bytes)]) => {
                artifact::restore(template, contract, bytes)
            }
            ("modelInfo", [Value::Bytes(bytes)]) => {
                artifact::inspect(bytes).map(|j| Value::Interaction(j.into()))
            }
            ("moduleRevision", [Value::Module(instance)]) => {
                artifact::revision(self.program, self.module_of(*instance))
                    .map(|s| Value::String(s.into()))
            }
            ("crossEntropy", _) => ad::loss(&xs),
            ("trainingCheckpoint", [Value::Optimizer(s)]) => {
                Ok(Value::Bytes(s.checkpoint().into()))
            }
            ("restoreTraining", [Value::Optimizer(s), Value::Bytes(b)]) => s.restore(b).map(opt),
            ("sgd" | "adamw", [x]) => State::new(self.program, kind, x, &opts).map(opt),
            ("sgd" | "adamw", [Value::Optimizer(s), g]) => s.update(kind, g).map(opt),
            _ => Err(format!("invalid optimizer arguments for {name}")),
        };
        result.map_err(|e| self.error(env, node, "N004", e))
    }
}
