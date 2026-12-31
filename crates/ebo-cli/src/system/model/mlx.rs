//! Lower a linked decoder once and evaluate it in process.
mod lower;
#[cfg(ebo_mlx)]
mod native;
#[cfg(ebo_mlx)]
use super::{Engine, Source, Tensor, items, sampling};
use super::{Program, Result, Saved, Value, err, field, flag, generate, size};
use serde_json::{Value as Json, json};
use std::path::Path;

#[derive(Default)]
pub(super) enum Backend {
    #[default]
    Native,
    Running(Box<Session>),
}

impl Backend {
    pub(super) fn prepare(
        program: &Program,
        root: &Path,
        options: &Value,
        auto: bool,
        cached: &mut bool,
    ) -> Result<Self> {
        let config = generate::json_file(&root.join("config.json"))?;
        let mut graph = lower::graph(program, &config)?;
        let uses_cache = graph["code"]
            .as_array()
            .unwrap()
            .iter()
            .any(|op| op[0] == "cachedAttention");
        if auto && uses_cache {
            *cached = true;
        }
        if flag(options, "constrained")? || flag(options, "inspect")? {
            return Err(
                "constraints, traces, plans and --no-fusion require native execution".into(),
            );
        }
        if uses_cache != *cached {
            return Err("use --kv-cache exactly when the MLX graph uses cachedAttention".into());
        }
        graph["auto"] = json!(auto);
        graph["cached"] = json!(uses_cache);
        graph["context"] = json!(size(field(options, "context")?)?);
        graph["batch"] = json!(size(field(options, "batch")?)?);
        Ok(Self::Running(Box::new(Session::start(root, &graph)?)))
    }
}

#[cfg(not(ebo_mlx))]
pub(super) enum Session {}

#[cfg(not(ebo_mlx))]
impl Session {
    fn start(_: &Path, _: &Json) -> Result<Self> {
        Err("this build has no MLX support".into())
    }
    pub(super) fn truncate(&mut self, _: usize) -> Result<()> {
        match *self {}
    }
    pub(super) fn pass(&mut self, _: &Value, _: Option<&mut Saved>) -> Result<Value> {
        match *self {}
    }
}

#[cfg(ebo_mlx)]
struct Mode {
    prefill: bool,
    output: bool,
    sample: bool,
}

#[cfg(ebo_mlx)]
pub(super) struct Session {
    graph: native::Graph,
    sampler: Program,
}

#[cfg(ebo_mlx)]
impl Session {
    fn start(root: &Path, graph: &Json) -> Result<Self> {
        // Keep filtering and the seeded draw identical to other Ebo devices.
        let sampler = Program::link(
            Source::new(
                "mlx-selection",
                "next = sampleToken(row, eboTemp, eboK, eboP, eboSeed).",
            ),
            |_, _| Err("sampler has no imports".into()),
        )
        .map_err(err)?;
        Ok(Self {
            graph: native::Graph::open(root, graph)?,
            sampler,
        })
    }

    pub(super) fn truncate(&mut self, kept: usize) -> Result<()> {
        self.graph.truncate(kept)
    }

    pub(super) fn pass(&mut self, value: &Value, mut saved: Option<&mut Saved>) -> Result<Value> {
        let inputs = field(value, "inputs")?;
        let ids = items(field(inputs, "tokens")?)?
            .iter()
            .map(|id| i32::try_from(size(id)?).map_err(err))
            .collect::<Result<Vec<_>>>()?;
        let position = size(field(inputs, "position")?)?;
        let vocab = size(field(value, "vocab")?)?;
        let prefill = flag(value, "prefill")?;
        let output = saved.is_some() && flag(value, "first")? && flag(value, "output")?;
        let params = field(value, "sample")?;
        let sample = !prefill
            && !matches!(params, Value::Null)
            && !matches!(field(params,"temp")?,Value::Float(x) if x.value()==0.)
            && size(field(params, "k")?)? != 1;
        if !matches!(field(value, "allowed")?, Value::Null) {
            return Err("MLX cannot apply constrained selection".into());
        }
        let rows = if output {
            ids.len()
        } else if sample {
            1
        } else {
            0
        };
        let bytes = rows
            .checked_mul(vocab)
            .and_then(|n| n.checked_mul(4))
            .ok_or("MLX logits too large")?;
        let mut raw = vec![0; bytes];
        let next = self.graph.pass(
            position,
            &ids,
            vocab,
            Mode {
                prefill,
                output,
                sample,
            },
            &mut raw,
        )?;
        if output || sample {
            let tensor = Tensor::new("Float32".parse()?, vec![rows, vocab], raw.into())?;
            if output && let Some(s) = saved.take() {
                s.prompt.push(tensor.clone());
                if !prefill {
                    let parts = std::mem::take(&mut s.prompt);
                    s.tensors.insert(
                        "logits".into(),
                        Tensor::concat(&parts.iter().collect::<Vec<_>>())?,
                    );
                }
            }
            if sample {
                let row = tensor.slice(0, rows - 1..rows)?.reshape(vec![vocab])?;
                let mut inputs =
                    std::collections::BTreeMap::from([("row".into(), Value::Dense(Box::new(row)))]);
                sampling(params, &mut inputs)?;
                let mut deny = |_: &str, _: &str| Err("no graph access".into());
                let mut engine = Engine::inference(&self.sampler, &mut deny, inputs);
                return engine.select("next").map_err(err);
            }
        }
        match next {
            None if prefill => Ok(Value::Null),
            Some(id) if !prefill && id < vocab => Ok(Value::Integer(id as i64)),
            _ => Err("unexpected MLX prediction".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ebo_modules::Source;
    use serde_json::json;
    fn lower(body: &str) -> Result<Json> {
        let p = Program::link(Source::new("test", body), |_, _| Err("no imports".into()))
            .map_err(err)?;
        lower::graph(&p, &json!({"layers":3}))
    }
    #[test]
    fn specializes_loops_and_shares_parameters() {
        let g=lower("p(i)=weights::(format(\"w\",i)). twice(x)=x+x. f(x,i)=x @ p(i). logits=twice(iterate(tokens,config::layers,f)).").unwrap();
        let code = g["code"].as_array().unwrap();
        assert_eq!(code.iter().filter(|op| op[0] == "@").count(), 3);
        assert_eq!(code.last().unwrap()[1][0], code.last().unwrap()[1][1]);
        assert!(code.iter().any(|op| op[2] == "w2"));
    }
    #[test]
    fn packed_operands_are_named_and_checked() {
        let source = "w=quantizedWeight(weights::a,weights::b,groupSize:64,offsets:weights::c). logits=linear(tokens,w).";
        let g = lower(source).unwrap();
        let ops = g["code"].as_array().unwrap();
        let args = ops.iter().find(|op| op[0] == "quantizedWeight").unwrap()[1]
            .as_array()
            .unwrap();
        assert_eq!(ops[args[2].as_u64().unwrap() as usize][2], "c");
        assert_eq!(ops[args[3].as_u64().unwrap() as usize][2], 64);
        assert!(lower(&source.replace("64", "32")).is_err());
        assert!(lower(&source.replace("offsets", "unrecognized")).is_err());
    }
    #[test]
    fn rejects_unknown_operations_and_recursion() {
        assert!(lower("logits=unknown(tokens).").is_err());
        assert!(lower("f(x)=f(x). logits=f(tokens).").is_err());
    }
}
