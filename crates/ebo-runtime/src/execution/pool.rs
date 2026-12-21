//! Exact specialization of the discovered two-coordinate forward identity.
//! Inputs are positive rational weights (after exponentiation). Never cast
//! a floating-point logit to a weight or silently substitute for a gradient.
use super::{Json, Result, digest, json};
use crate::{
    discovery,
    exact::{Number, checked},
};
use num_traits::Zero;
use std::collections::BTreeSet;

#[derive(Clone, Debug)]
pub struct Token {
    pub id: String,
    pub weight: Number,
    pub value: Number,
}

pub struct PoolPlan {
    report: Json,
    scale: Option<Number>,
}

#[derive(Debug)]
pub struct PoolRun {
    answer: Number,
    report: Json,
}

impl PoolRun {
    pub fn report(&self) -> &Json {
        &self.report
    }
    pub fn answer(&self) -> &Number {
        &self.answer
    }
}

fn bound(n: Number) -> Result<Number> {
    checked(n).map_err(|e| e.message)
}

fn validate(pools: &[Vec<Token>]) -> Result<()> {
    if pools.is_empty() || pools.len() > 256 {
        return Err("expected 1..256 token pools".into());
    }
    let mut seen = BTreeSet::new();
    for pool in pools {
        if pool.is_empty() {
            return Err("each token pool must be nonempty".into());
        }
        for t in pool {
            if t.id.is_empty() || !seen.insert(t.id.as_str()) {
                return Err("token IDs must be distinct across all pools".into());
            }
            if seen.len() > 4096 {
                return Err("at most 4096 tokens".into());
            }
            if t.weight <= Number::zero() {
                return Err("expected strictly positive weights".into());
            }
            bound(t.weight.clone())?;
            bound(t.value.clone())?;
        }
    }
    Ok(())
}

impl PoolPlan {
    pub fn compile(depth: usize, budget: usize) -> Result<Self> {
        let (mut report, scale) = discovery::pool::search(depth, budget)?;
        if scale.is_some() {
            report["realization"] = json!("exact rational scaled numerator and mass");
        }
        report["fallback"] = json!("direct positive rational weighted mean");
        report["id"] = json!(digest(&report));
        Ok(Self { report, scale })
    }
    pub fn report(&self) -> &Json {
        &self.report
    }

    pub fn execute(&self, pools: &[Vec<Token>]) -> Result<PoolRun> {
        validate(pools)?;
        let mut coordinates = vec![];
        let answer = if let Some(scale) = &self.scale {
            let mut numerator = Number::zero();
            let mut mass = Number::zero();
            for pool in pools {
                let mut x = Number::zero();
                let mut y = Number::zero();
                for t in pool {
                    let w = bound(scale * &t.weight)?;
                    x = bound(x + bound(&w * &t.value)?)?;
                    y = bound(y + w)?;
                }
                coordinates.push([x.to_string(), y.to_string()]);
                numerator = bound(numerator + x)?;
                mass = bound(mass + y)?;
            }
            bound(numerator / mass)?
        } else {
            Self::direct(pools)?
        };
        let input = digest(
            &pools
                .iter()
                .map(|pool| {
                    pool.iter()
                        .map(|t| (&t.id, t.weight.to_string(), t.value.to_string()))
                        .collect::<Vec<_>>()
                })
                .collect::<Vec<_>>(),
        );
        let report = json!({"domain":"poolExecution","plan":self.report["id"],"input":input,
            "status":if self.scale.is_some() {"executed"}else{"fallback"},
            "pools":pools.len(),"coordinates":coordinates,"answer":answer.to_string()});
        Ok(PoolRun { answer, report })
    }

    fn direct(pools: &[Vec<Token>]) -> Result<Number> {
        let mut z = Number::zero();
        for t in pools.iter().flatten() {
            z = bound(z + &t.weight)?;
        }
        let mut mean = Number::zero();
        for t in pools.iter().flatten() {
            let p = bound(&t.weight / &z)?;
            mean = bound(mean + bound(p * &t.value)?)?;
        }
        Ok(mean)
    }

    pub fn verify(&self, pools: &[Vec<Token>], run: &PoolRun) -> Result<bool> {
        let replay = self.execute(pools)?;
        Ok(replay.report == run.report && run.answer == Self::direct(pools)?)
    }
}
