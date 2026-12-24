use super::super::{calls::Args, session::Contract};
use super::{Cells, Checked, Engine, Env, Issue, Node, Rc, State, Value, labeled};
use ebo_modules::Result;
use serde_json::json;

impl Cells {
    pub(super) fn from(v: &Value) -> Checked<&Rc<Self>> {
        match v {
            Value::Cells(c) => Ok(c),
            Value::Labeled(t) => t
                .features
                .as_ref()
                .ok_or("tensor has no feature observations".into()),
            _ => Err("expected a keyed feature table".into()),
        }
    }
    fn mask(mut self) -> Checked<Value> {
        if self.dtype.is_none() {
            return Err("present requires an element contract".into());
        }
        for cell in &mut self.cells {
            if !matches!(cell.state, State::Pending(..)) {
                cell.state = State::Known(Value::Bool(
                    !cell.imputed() && !matches!(cell.state, State::Absent),
                ));
            }
        }
        self.dtype = Some("Bool".parse()?);
        self.computed = None;
        self.settle()
    }
    fn filled(mut self, defaults: Vec<(Option<crate::Ground>, &Value)>) -> Checked<Value> {
        let dtype = self.dtype.ok_or("fill requires an element contract")?;
        let columns = self.axes[1].keys();
        let mut replacements = vec![None; columns.len()];
        for (label, default) in defaults {
            let state = State::Known(default.clone()).cast(dtype);
            if let State::Pending(_, e) = state {
                return Err(e);
            }
            if let Some(key) = label {
                let index = columns
                    .iter()
                    .position(|k| *k == key)
                    .ok_or_else(|| format!("no feature column {} for default", key.text()))?;
                replacements[index] = Some(state);
            } else {
                replacements.fill(Some(state))
            }
        }
        for (i, cell) in self.cells.iter_mut().enumerate() {
            let j = i % columns.len();
            if matches!(cell.state, State::Absent)
                && let Some(fill) = &replacements[j]
            {
                cell.state = fill.clone();
                cell.origin = Some(super::Origin::Fill(format!(
                    "explicit fill for proven absence of {}",
                    columns[j].text()
                )));
            }
        }
        self.computed = None;
        self.settle()
    }
    fn complete_rows(mut self) -> Checked<Value> {
        let [_, width] = self.shape();
        let mut keys = Vec::new();
        let mut out = Vec::new();
        for (i, key) in self.axes[0].keys().iter().enumerate() {
            let row = &self.cells[i * width..(i + 1) * width];
            if row.iter().all(|c| matches!(c.state, State::Known(_))) {
                keys.push(key.clone());
                out.extend_from_slice(row)
            }
        }
        self.axes[0] = Rc::new(self.axes[0].for_keys(keys).map_err(|e| e.message)?);
        self.cells = out;
        self.dense()
    }
}
impl Engine<'_> {
    pub(in crate::program) fn feature_builtin(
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
        let program = self.program;
        let owner = self.module_of(env.instance);
        let bad = |e: String| program.error(owner, node, "F001", e);
        if name == "categorical" {
            let vocab = labeled::axis(&xs[1]).map_err(bad)?;
            let key = xs[0]
                .as_ground()
                .ok_or_else(|| bad("categorical requires one established RDF term".into()))?;
            let policy = args.named.get("unknown").ok_or_else(|| {
                bad("supply unknown: \"error\" or an explicit fallback key".into())
            })?;
            let unknown = self.eval(env, policy)?;
            let position = |k: &crate::Ground| vocab.keys().iter().position(|x| x == k);
            let fallback = if matches!(&unknown,Value::String(s) if s=="error") {
                None
            } else {
                Some(
                    unknown
                        .as_ground()
                        .as_ref()
                        .and_then(position)
                        .ok_or_else(|| bad("unknown fallback must be a vocabulary key".into()))?,
                )
            };
            let i = position(&key)
                .or(fallback)
                .ok_or_else(|| bad(format!("unknown category {}", key.text())))?;
            return Ok(Value::Integer(i as i64));
        }
        if name == "featurize" {
            return self.compute_columns(env, node, &xs[0], &xs[1], None);
        }
        let cells = Cells::from(&xs[0]).map_err(bad)?;
        if name == "refreshFeatures" {
            return self.compute_columns(env, node, &xs[1], &xs[2], Some(cells));
        }
        if name == "cellEvidence" {
            return cells.evidence(&xs[1..]).map_err(bad);
        }
        if name == "featureChanges" {
            return Ok(Value::List(
                cells
                    .changes
                    .iter()
                    .map(|(r, c)| {
                        Value::Tuple(vec![Value::Term(r.clone()), Value::Term(c.clone())].into())
                    })
                    .collect(),
            ));
        }
        let mut out = (**cells).clone();
        match name {
            "present" => out.mask().map_err(bad),
            "fill" => {
                let defaults = if let Value::Record(fields) = &xs[1] {
                    fields
                        .iter()
                        .map(|(label, val)| Ok((Some(self.feature_key(env, node, label)?), val)))
                        .collect::<Result<Vec<_>>>()?
                } else {
                    vec![(None, &xs[1])]
                };
                out.filled(defaults).map_err(bad)
            }
            "completeRows" => out.complete_rows().map_err(bad),
            "resolveCells" => {
                let Value::String(channel) = &xs[1] else {
                    return Err(bad("expected an observation channel".into()));
                };
                let dtype = out
                    .dtype
                    .ok_or_else(|| bad("resolveCells requires a tensor contract".into()))?;
                // Fail closed before making the first request. Replaying a
                // journal may supply a value, never permission or a repair.
                for (i, c) in out.cells.iter().enumerate() {
                    if let State::Pending(k @ (Issue::Denied | Issue::Invalid), msg) = &c.state {
                        use crate::capability::{Decision, Status};
                        let status = if *k == Issue::Denied {
                            Status::Blocked
                        } else {
                            Status::Contradictory
                        };
                        let can = Decision::ask("resolve cell")
                            .stop(status, out.describe(i, &format!("{}: {msg}", k.name())));
                        return Err(bad(can.reason()));
                    }
                }
                for i in 0..out.cells.len() {
                    let State::Pending(k, _) = &out.cells[i].state else {
                        continue;
                    };
                    let (row, field) = out.key(i);
                    let payload = json!({"snapshot":out.snapshot(),"row":row.text(),"field":field.text(),
                        "status":k.name(),"paths":out.cells[i].evidence.iter().map(|p|&p.label).collect::<Vec<_>>()});
                    let contract = Contract {
                        dtype: dtype.to_string(),
                        shape: Some(Vec::new()),
                    };
                    let receipt =
                        self.typed_request(env, node, channel.to_string(), contract, payload)?;
                    let Value::Dense(t) = receipt else {
                        unreachable!()
                    };
                    out.cells[i].state = State::Known(super::binary::extract(&t, 0).map_err(bad)?);
                    out.cells[i].origin =
                        Some(super::Origin::Observation(format!("observation {channel}")));
                }
                out.computed = None;
                out.settle().map_err(bad)
            }
            _ => unreachable!(),
        }
    }
}
