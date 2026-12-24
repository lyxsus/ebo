//! Bridge explicit finite axes and set-valued RDF query answers. Compiling
//! a lookup never rewrites the source rows or their proof lists.
use super::{
    packing::{self, Packing},
    routes,
};
use crate::{Ground, program::Value};
use ebo_binary::{Scalar, Tensor};
use ebo_skill::CheckedLayout;
use serde_json::{Value as Json, json};
use std::collections::BTreeMap;

type Result<T> = std::result::Result<T, String>;

struct Axis {
    values: Vec<Value>,
    ordinals: BTreeMap<Ground, usize>,
}
fn ordinal(n: i64) -> Result<usize> {
    usize::try_from(n).map_err(|_| "expected a natural index".into())
}
fn items(v: &Value) -> Result<&[Value]> {
    if let Value::List(items) = v {
        Ok(items)
    } else {
        Err("expected a list of finite coordinates".into())
    }
}
fn ground(v: &Value) -> Result<Ground> {
    v.as_ground()
        .ok_or_else(|| format!("expected an RDF term, got {}", v.kind()))
}
fn axes(domains: &Value, limit: usize) -> Result<Vec<Axis>> {
    let dims = items(domains)?;
    if dims.is_empty() || dims.len() > limit {
        return Err(format!("expected 1 to {limit} finite axes"));
    }
    let mut remaining = 1 << 17;
    dims.iter()
        .map(|domain| {
            let n = match domain {
                Value::Integer(n) => ordinal(*n)?,
                _ => items(domain)?.len(),
            };
            if !(1..=65536).contains(&n) || n > remaining {
                return Err("invalid or oversized finite domain".into());
            }
            remaining -= n;
            let values = if let Value::List(v) = domain {
                v.clone()
            } else {
                (0..n).map(|i| Value::Integer(i as i64)).collect()
            };
            let mut ordinals = BTreeMap::new();
            for (i, v) in values.iter().enumerate() {
                if ordinals.insert(ground(v)?, i).is_some() {
                    return Err("duplicate RDF term in a declared axis".into());
                }
            }
            Ok(Axis {
                values: values.into(),
                ordinals,
            })
        })
        .collect()
}
fn dims(axes: &[Axis]) -> Vec<usize> {
    axes.iter().map(|a| a.values.len()).collect()
}
fn encode(axis: &Axis, v: &Ground) -> Result<usize> {
    axis.ordinals
        .get(v)
        .copied()
        .ok_or_else(|| format!("{} outside declared axis", v.text()))
}
fn tensor_index(t: &Tensor, i: usize) -> Result<usize> {
    match t.get(i)? {
        Scalar::Int(n) => usize::try_from(n).map_err(|_| "expected a natural index".into()),
        _ => Err("expected an integer tensor".into()),
    }
}
fn normalize(relation: &Value, input: &[Axis], output: &[Axis]) -> Result<Vec<Vec<usize>>> {
    let shape = dims(input);
    let count = shape.iter().try_fold(1usize, |n, &k| {
        n.checked_mul(k)
            .filter(|&v| v <= 65536)
            .ok_or("finite product exceeds 65536 cases")
    })?;
    let mut rows: Vec<Option<Vec<usize>>> = vec![None; count];
    let arity = input.len() + output.len();
    let mut insert = |tuple: &[Ground]| -> Result<()> {
        if tuple.len() != arity {
            return Err(format!("expected {arity} columns, got {}", tuple.len()));
        }
        let mut k = 0;
        for (axis, term) in input.iter().zip(tuple) {
            k = k * axis.values.len() + encode(axis, term)?
        }
        let y = output
            .iter()
            .zip(&tuple[input.len()..])
            .map(|(axis, term)| encode(axis, term))
            .collect::<Result<Vec<_>>>()?;
        if let Some(old) = &rows[k]
            && *old != y
        {
            return Err(format!(
                "nonfunctional relation at {:?}, conflicting outputs {old:?} and {y:?}",
                packing::coordinates(k, &shape)
            ));
        }
        rows[k] = Some(y);
        Ok(())
    };
    match relation {
        Value::Rows(r) => {
            if !r.unproven().is_empty() {
                return Err("cannot lower rows with unresolved type obligations".into());
            }
            if r.columns.len() != arity {
                return Err("expected inputs followed by outputs in projection order".into());
            }
            for row in r.keys.keys() {
                insert(&row.to_vec())?
            }
        }
        Value::List(tuples) => {
            for tuple in tuples {
                let values = items(tuple)?;
                if values.len() != arity {
                    return Err("wrong relation tuple arity".into());
                }
                insert(&values.iter().map(ground).collect::<Result<Vec<_>>>()?)?;
            }
        }
        Value::Dense(t)
            if t.shape().len() == 2 && t.shape()[1] == arity && t.shape()[0] <= 1 << 20 =>
        {
            for row in 0..t.shape()[0] {
                let values = (0..arity)
                    .map(|j| {
                        let n = tensor_index(t, row * arity + j)?;
                        let i = i64::try_from(n).map_err(|_| "index is too large")?;
                        ground(&Value::Integer(i))
                    })
                    .collect::<Result<Vec<_>>>()?;
                insert(&values)?;
            }
        }
        _ => return Err("expected query rows, a list of tuples or an integer matrix".into()),
    }
    rows.into_iter()
        .enumerate()
        .map(|(i, r)| {
            r.ok_or_else(|| {
                format!(
                    "incomplete relation, missing input {:?}",
                    packing::coordinates(i, &shape)
                )
            })
        })
        .collect()
}

pub struct LookupTable {
    input: Vec<Axis>,
    output: Vec<Axis>,
    packing: Packing,
    report: Json,
}
impl LookupTable {
    pub(crate) fn discover(rows: &Value, inputs: &Value, outputs: &Value) -> Result<Self> {
        let input = axes(inputs, 17)?;
        let output = axes(outputs, 80)?;
        let cells = normalize(rows, &input, &output)?;
        let packing = packing::derive(&dims(&input), &dims(&output), &cells)?;
        let source = match rows {
            Value::Rows(r) => {
                json!({"kind":"rows","columns":r.columns,"keys":r.keys.len(),"witnesses":r.witness_count()})
            }
            Value::Dense(t) => json!({"kind":"tensor","rows":t.shape()[0]}),
            Value::List(v) => json!({"kind":"list","rows":v.len()}),
            _ => unreachable!(),
        };
        let report = json!({"kind":"lookupTable","source":source,"layout":packing.summary,
            "scope":"value lookup on declared axes, with witnesses retained on the original rows"});
        Ok(Self {
            input,
            output,
            packing,
            report,
        })
    }
    pub fn report(&self) -> &Json {
        &self.report
    }
    pub fn bytes(&self) -> ebo_binary::Bytes {
        self.packing.checked.bytes()
    }
    pub fn lookup(&self, key: &Value) -> Result<Value> {
        let key = items(key)?;
        if key.len() != self.input.len() {
            return Err("lookup arity mismatch".into());
        }
        let ids = key
            .iter()
            .zip(&self.input)
            .map(|(v, d)| encode(d, &ground(v)?))
            .collect::<Result<Vec<_>>>()?;
        let result = self.packing.checked.lookup(&ids)?;
        Ok(Value::List(
            result
                .iter()
                .zip(&self.output)
                .map(|(&i, d)| d.values[i].clone())
                .collect(),
        ))
    }
    pub fn verify(&self, rows: &Value) -> Result<bool> {
        let cells = normalize(rows, &self.input, &self.output)?;
        Ok(CheckedLayout::verify(
            &dims(&self.input),
            &dims(&self.output),
            &cells,
            &self.packing.blocks,
        )
        .is_ok())
    }
}

fn vector(x: &Value) -> Result<Vec<usize>> {
    match x {
        Value::List(v) if v.len() <= 65536 => v
            .iter()
            .map(|e| {
                if let Value::Integer(i) = e {
                    ordinal(*i)
                } else {
                    Err("expected integer indices".into())
                }
            })
            .collect(),
        Value::Dense(t) if t.shape().len() == 1 && t.len() <= 65536 => {
            (0..t.len()).map(|i| tensor_index(t, i)).collect()
        }
        _ => Err("expected a finite vector of indices".into()),
    }
}

pub(crate) fn compose(bank: &Value, actions: &Value) -> Result<Value> {
    let maps: Vec<Vec<usize>> = match bank {
        Value::List(rows) if rows.len() <= 65536 => {
            rows.iter().map(vector).collect::<Result<_>>()?
        }
        Value::Dense(t) if t.shape().len() == 2 && t.shape()[0] <= 65536 && t.len() <= 1 << 20 => {
            (0..t.shape()[0])
                .map(|i| vector(&Value::Dense(Box::new(t.prefix(&[i])?))))
                .collect::<Result<_>>()?
        }
        _ => return Err("expected a matrix of gather indices".into()),
    };
    let route = routes::compose(&maps, &vector(actions)?)?;
    let bits = packing::width(route.len()).max(1);
    let values = route
        .iter()
        .map(|&i| Scalar::Int(i as i128))
        .collect::<Vec<_>>();
    Tensor::from_values(format!("UInt{bits}").parse()?, vec![route.len()], &values)
        .map(|v| Value::Dense(Box::new(v)))
}
