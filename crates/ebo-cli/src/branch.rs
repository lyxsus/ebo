//! One immutable model and a topologically ordered investigation tree.
use ebo_runtime::program::{Engine, KvCache, Value, weights::ModelCache};
use serde::Deserialize;
use std::{collections::BTreeMap, fs};
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Step {
    parent: Option<usize>,
    tokens: Vec<i64>,
}
#[derive(Default, Clone)]
struct State {
    kv: KvCache,
    carry: Vec<Value>,
    position: usize,
}

fn portable(v: &Value) -> bool {
    match v {
        Value::Dense(_) | Value::Integer(_) | Value::Float(_) => true,
        Value::List(xs) => xs.iter().all(portable),
        _ => false,
    }
}
pub fn run(args: Vec<String>) -> Result<bool, String> {
    let [path, tree] = args.as_slice() else {
        return Err(crate::USAGE.into());
    };
    let steps: Vec<Step> =
        serde_json::from_reader(fs::File::open(tree).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    if steps.is_empty() || steps.len() > 4096 {
        return Err("expected 1..4096 steps".into());
    }
    let mut uses = vec![0; steps.len()];
    for (i, s) in steps.iter().enumerate() {
        if s.tokens.is_empty() || s.tokens.len() > 4096 || s.tokens.iter().any(|&x| x < 0) {
            return Err("expected 1..4096 nonnegative tokens".into());
        }
        if let Some(p) = s.parent {
            if p >= i {
                return Err("parent must precede child".into());
            }
            uses[p] += 1;
        }
    }
    let (host, source) = crate::host::Host::open(
        path,
        &fs::read_to_string(path).map_err(|e| e.to_string())?,
        false,
    )?;
    let program =
        ebo_modules::Program::link(source, |f, p| host.import(f, p)).map_err(|e| e.to_string())?;
    let pool = ModelCache::for_program(&program, 512 << 20);
    let policy = crate::kv::Policy::branch(steps.iter().map(|s| s.tokens.len()).sum())?;
    let mut states = BTreeMap::<usize, State>::new();
    let mut out = vec![];
    for (i, s) in steps.into_iter().enumerate() {
        let State {
            kv,
            carry,
            position,
        } = match s.parent {
            None => State {
                kv: policy.root(),
                ..State::default()
            },
            Some(p) => {
                uses[p] -= 1;
                if uses[p] == 0 {
                    states.remove(&p).ok_or("expired parent")?
                } else {
                    states[&p].clone()
                }
            }
        };
        let n = s.tokens.len();
        let inputs = BTreeMap::from([
            (
                "tokens".into(),
                Value::List(s.tokens.into_iter().map(Value::Integer).collect()),
            ),
            ("position".into(), Value::Integer(position as i64)),
            ("carry".into(), Value::List(carry.into())),
        ]);
        let mut deny = |_: &str, _: &str| Err("branch cannot read external graphs".to_string());
        let mut engine = Engine::inference(&program, &mut deny, inputs);
        engine.use_model_cache(&pool);
        engine.begin_decode(kv, n);
        let Value::List(next) = engine.select("nextState").map_err(|e| e.to_string())? else {
            return Err("nextState must be a list".into());
        };
        if !next.iter().all(portable) {
            return Err("only numeric data can cross a branch".into());
        }
        let answer = engine.select("answer").map_err(|e| e.to_string())?;
        let kv = engine.end_branch(false)?;
        out.push(serde_json::json!({"parent":s.parent,"reusedTokens":position,"evaluatedTokens":n,"answer":crate::results::json_value(&answer)}));
        if uses[i] > 0 {
            states.insert(
                i,
                State {
                    kv,
                    carry: next.into(),
                    position: position + n,
                },
            );
        }
    }
    println!("{}", serde_json::Value::Array(out));
    Ok(true)
}
