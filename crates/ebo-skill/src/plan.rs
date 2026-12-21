//! Replay a physical plan against a verified package and an exact host bank.
//! No search or Ebo evaluation is linked into this checker.
use crate::{
    Bank, Bound, Domain, Input, Package, Result, Spec, Step,
    layout::{Block, CheckedLayout, bits, read, unpack},
};
use ebo_binary::{Bytes, digest};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum Dispatch {
    Sequential {},
    Direct {
        routes: String,
    },
    Dictionary {
        count: usize,
        routes: String,
        codes: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    pub format: String,
    pub package: String,
    pub bank: String,
    pub blocks: Vec<Block>,
    pub dispatch: Dispatch,
}
impl Plan {
    pub fn parse(data: &[u8]) -> Result<Self> {
        crate::json(data)
    }
    pub fn encode(&self) -> Result<Vec<u8>> {
        serde_json::to_vec(self).map_err(|e| e.to_string())
    }
}

enum Routes {
    Sequential(Bound),
    Packed {
        routes: Bytes,
        codes: Option<(Bytes, usize)>,
    },
}

/// Only full replay produces this handle. It does not retain an expanded
/// table or the original Ebo program.
pub struct CheckedPlan {
    layout: CheckedLayout,
    routes: Routes,
    spec: Spec,
    receipt: serde_json::Value,
}

impl CheckedPlan {
    pub fn verify(package: &Package, pin: &str, bank: &Bank, plan: &Plan) -> Result<Self> {
        let spec = package.spec();
        if pin != package.id()
            || plan.format != "ebo-plan/1"
            || plan.package != pin
            || plan.bank != spec.bank.digest()
        {
            return Err("plan format, package pin or bank identity mismatch".into());
        }
        let bound = spec.bank.bind(bank)?;
        let d = &spec.domain;
        let cases = d.size()?;
        let width = spec.bank.width;
        let route_bits = bits(width);
        let mut shape = d.states.clone();
        shape.push(d.events);
        let mut ranges = d.states.clone();
        ranges.extend(std::iter::repeat_n(bound.rows().len(), d.actions));
        let outputs: Vec<Vec<_>> = package
            .table()
            .rows
            .iter()
            .map(|r| r.next.iter().chain(&r.actions).copied().collect())
            .collect();
        let layout = CheckedLayout::verify(&shape, &ranges, &outputs, &plan.blocks)?;
        let (routes, policy, route_bytes) = match &plan.dispatch {
            Dispatch::Sequential {} => (Routes::Sequential(bound.clone()), "sequential", 0),
            Dispatch::Direct { routes } => {
                let routes = unpack(routes, cases * width * route_bits)?;
                let len = routes.len();
                (
                    Routes::Packed {
                        routes,
                        codes: None,
                    },
                    "direct",
                    len,
                )
            }
            Dispatch::Dictionary {
                count,
                routes,
                codes,
            } => {
                if !(1..=cases).contains(count) {
                    return Err("invalid route dictionary size".into());
                }
                let n = bits(*count);
                let codes = unpack(codes, cases * n)?;
                let mut seen = BTreeSet::new();
                for i in 0..cases {
                    let code = read(&codes, i * n, n);
                    if code >= *count {
                        return Err(format!("unknown dispatch code at case {i}"));
                    }
                    seen.insert(code);
                }
                if seen.len() != *count {
                    return Err("unused route in dictionary".into());
                }
                let routes = unpack(routes, count * width * route_bits)?;
                let len = routes.len() + codes.len();
                (
                    Routes::Packed {
                        routes,
                        codes: Some((codes, n)),
                    },
                    "dictionary",
                    len,
                )
            }
        };
        let bytes = plan.encode()?;
        let mut checked = Self {
            layout,
            routes,
            spec: spec.clone(),
            receipt: serde_json::Value::Null,
        };
        // Compare the entire index function with a sequential gather of
        // distinct position tags. The verified decoder can only gather.
        let tags = (0..width as i64).collect::<Vec<_>>();
        for (id, record) in package.table().rows.iter().enumerate() {
            let expected = bound.apply(tags.clone(), &record.actions)?;
            let actual = checked.dispatch(id, &record.actions, &tags)?;
            if actual != expected {
                let (state, event) = d.coords(id)?;
                return Err(format!(
                    "dispatch mismatch at state {state:?} event {event}"
                ));
            }
        }
        checked.receipt = serde_json::json!({
            "format":plan.format,"package":pin,"bank":plan.bank,"plan":digest(&bytes),
            "dispatch":policy,"recordBytes":checked.layout.byte_len(),"routeBytes":route_bytes,
            "payloadBytes":checked.layout.byte_len()+route_bytes,"certificateBytes":bytes.len(),
            "recordsChecked":cases,"coordinatesChecked":width*cases,
            "scope":"complete finite transition evidence and fixed gather maps",
        });
        Ok(checked)
    }

    fn dispatch(&self, case: usize, actions: &[usize], payload: &[i64]) -> Result<Vec<i64>> {
        let width = self.spec.bank.width;
        match &self.routes {
            Routes::Sequential(bound) => bound.apply(payload.to_vec(), actions),
            Routes::Packed { routes, codes } => {
                let row = match codes {
                    Some((c, n)) => read(c, case * n, *n),
                    None => case,
                };
                let bits = bits(width);
                (0..width)
                    .map(|j| {
                        let i = read(routes, (row * width + j) * bits, bits);
                        payload
                            .get(i)
                            .copied()
                            .ok_or_else(|| format!("invalid route index at case {case}"))
                    })
                    .collect()
            }
        }
    }
    pub fn receipt(&self) -> &serde_json::Value {
        &self.receipt
    }
    pub fn domain(&self) -> &Domain {
        &self.spec.domain
    }
    pub fn transition(&self, state: &[usize], event: usize) -> Result<Step> {
        let mut key = state.to_vec();
        key.push(event);
        let mut next = self.layout.lookup(&key)?;
        let actions = next.split_off(state.len());
        Ok(Step { next, actions })
    }
    pub fn run(&self, input: &Input) -> Result<Vec<(Vec<usize>, Vec<i64>)>> {
        input.validate(&self.spec)?;
        let mut state = input.state.clone();
        let mut payload = input.payload.clone();
        let mut trace = Vec::with_capacity(input.events.len());
        for &event in &input.events {
            let case = self.spec.domain.id(&state, event)?;
            let step = self.transition(&state, event)?;
            payload = self.dispatch(case, &step.actions, &payload)?;
            state = step.next;
            trace.push((state.clone(), payload.clone()));
        }
        Ok(trace)
    }
}
