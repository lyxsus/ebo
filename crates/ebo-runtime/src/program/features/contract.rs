use super::{
    Axis, Cell, Cells, Checked, DType, Engine, Env, Ground, Issue, Node, Rc, State, Traversal,
    Value, capacity, labeled, optional,
};
use crate::types::{Check, Status};
use ebo_modules::Result;
use std::collections::{BTreeMap, BTreeSet};

impl Cells {
    fn projected(path: &Traversal) -> Checked<Self> {
        let rows = path
            .projection
            .as_ref()
            .ok_or("a subject collection needs an explicit field projection")?;
        let columns: BTreeMap<_, _> = path
            .fields
            .iter()
            .map(|(name, k)| (k.clone(), name))
            .collect();
        let axes = [
            path.axis()?,
            Rc::new(
                Axis::new("rdf", columns.keys().cloned().collect(), "local")
                    .map_err(|e| e.message)?,
            ),
        ];
        let mut cells = Vec::with_capacity(capacity(&axes)?);
        for term in axes[0].keys() {
            let fields = rows.get(term).ok_or("missing projection row")?;
            for key in columns.values() {
                let item = fields.get(*key).ok_or("missing projected field")?;
                cells.push(Cell::observed(item.clone(), vec![]))
            }
        }
        Self::new(axes, path.view.clone(), cells)
    }
    fn align(&mut self, requested: [Option<Rc<Axis>>; 2]) -> Checked<()> {
        let [mut rows, mut fields] = [vec![], vec![]];
        for (i, (target, order)) in requested
            .into_iter()
            .zip([&mut rows, &mut fields])
            .enumerate()
        {
            let source = &self.axes[i];
            let Some(target) = target else {
                order.extend(0..source.keys().len());
                continue;
            };
            let dimension = if i == 0 { "row" } else { "field" };
            let a = source.keys().iter().collect::<BTreeSet<_>>();
            let b = target.keys().iter().collect::<BTreeSet<_>>();
            if let Some(missing) = b.difference(&a).next() {
                return Err(format!(
                    "missing {dimension} key {} at {}",
                    missing.text(),
                    self.snapshot()
                ));
            }
            if let Some(extra) = a.difference(&b).next() {
                return Err(format!(
                    "extra {dimension} key {} at {}",
                    extra.text(),
                    self.snapshot()
                ));
            }
            // A plain list orders the already identified keys. It cannot
            // supply or replace a graph revision.
            let target = if target.snapshot() == "local" && source.belongs_to(&self.view) {
                Rc::new(
                    source
                        .for_keys(target.keys().to_vec())
                        .map_err(|e| e.message)?,
                )
            } else {
                target
            };
            *order = source
                .permutation(&target)
                .map_err(|e| format!("{dimension} {}", e.message))?;
            self.axes[i] = target;
        }
        if rows.iter().enumerate().any(|(i, k)| i != *k)
            || fields.iter().enumerate().any(|(i, k)| i != *k)
        {
            let mut cells = Vec::with_capacity(self.cells.len());
            for i in rows {
                for &j in &fields {
                    cells.push(self.cells[i * fields.len() + j].clone())
                }
            }
            self.cells = cells;
        }
        Ok(())
    }
}

impl Engine<'_> {
    pub(in crate::program) fn feature_key(
        &mut self,
        env: &Env,
        node: &Node,
        label: &str,
    ) -> Result<Ground> {
        let value = if self
            .program
            .module(self.module_of(env.instance))
            .vocabulary("")
            .is_some()
        {
            self.reference(env, node, &format!("::{label}"), true)?
        } else {
            Value::String(label.into())
        };
        Ok(value.as_ground().unwrap())
    }
    fn feature_axis(&mut self, env: &Env, node: &Node, v: &Value) -> Result<Rc<Axis>> {
        if let Value::Projection(_, keys) = v {
            let keys = keys
                .iter()
                .map(|label| self.feature_key(env, node, label))
                .collect::<Result<Vec<_>>>()?;
            return Axis::new("rdf", keys, "local")
                .map(Rc::new)
                .map_err(|e| self.error(env, node, "F001", e.message));
        }
        labeled::axis(v).map_err(|e| self.error(env, node, "F001", e))
    }

    fn incidence(
        &mut self,
        env: &Env,
        site: &Node,
        source: &Traversal,
        target: &Traversal,
        value: Value,
    ) -> Result<Cells> {
        let program = self.program;
        let owner = self.module_of(env.instance);
        let bad = |msg: String| program.error(owner, site, "F002", msg);
        let rel = self.relationship(env, site, value)?;
        if !Rc::ptr_eq(&source.view, &target.view) {
            return Err(bad("incidence axes require the same graph snapshot".into()));
        }
        let axes = [source.axis().map_err(bad)?, target.axis().map_err(bad)?];
        let mut cells = Vec::with_capacity(capacity(&axes).map_err(bad)?);
        for r in axes[0].keys() {
            let Value::Traversal(path) = self.apply_relation(
                env,
                site,
                &rel,
                Value::Traversal(Rc::new(source.restrict(r))),
            )?
            else {
                unreachable!()
            };
            if let Some(extra) = path.keys.keys().find(|k| !target.keys.contains_key(*k)) {
                return Err(bad(format!(
                    "row {} has an extra endpoint {} outside the requested columns at {}",
                    r.text(),
                    extra.text(),
                    source.view.identity()
                )));
            }
            for key in axes[1].keys() {
                let (state, proof) = if path.keys.contains_key(key) {
                    (State::Known(Value::Bool(true)), Rc::new(path.restrict(key)))
                } else {
                    let state = if path.complete() && path.valid() {
                        State::Known(Value::Bool(false))
                    } else {
                        let issue = path
                            .obligations
                            .keys()
                            .next_back()
                            .copied()
                            .unwrap_or(Issue::Open);
                        State::Pending(issue, format!("no exclusion evidence for {}", rel.label))
                    };
                    (state, path.clone())
                };
                cells.push(Cell {
                    state,
                    evidence: vec![proof],
                    origin: Some(super::Origin::Relation(rel.label.clone())),
                })
            }
        }
        Cells::new(axes, source.view.clone(), cells).map_err(bad)
    }

    pub(in crate::program) fn feature_contract(
        &mut self,
        env: &Env,
        site: &Node,
        dtype: DType,
        v: &Value,
    ) -> Result<Option<Value>> {
        let opt = optional(site);
        let dims = site.children().skip(1).collect::<Vec<_>>();
        let relational = matches!(
            v,
            Value::Traversal(_) | Value::Cells(_) | Value::Relationship(_) | Value::Pattern(_)
        );
        if !relational && !opt && !dims.iter().any(|d| d.text() == "_") {
            return Ok(None);
        }
        let program = self.program;
        let owner = self.module_of(env.instance);
        let bad = |e: String| program.error(owner, site, "F001", e);
        if !relational {
            if opt {
                return Err(bad(
                    "optional cells require a graph projection or a keyed feature table".into(),
                ));
            }
            let actual = match v {
                Value::Labeled(t) => t.axis_values(),
                Value::Dense(t) => Value::List(
                    t.shape()
                        .iter()
                        .map(|n| Value::Integer(*n as i64))
                        .collect(),
                ),
                _ => {
                    return Err(bad(
                        "cannot infer axes without tensor or projection keys".into()
                    ));
                }
            };
            let Value::List(mut values) = actual else {
                unreachable!()
            };
            if values.len() != dims.len() {
                return Err(bad("tensor rank mismatch".into()));
            }
            for (dim, x) in dims.iter().zip(&mut values) {
                if dim.text() != "_" {
                    *x = self.eval(env, dim)?
                }
            }
            let (shape, axes) = labeled::dimensions(&values).map_err(bad)?;
            return labeled::contract(v, dtype, shape, axes)
                .map(Some)
                .map_err(bad);
        }
        if dims.len() != 2 {
            return Err(bad("a keyed feature table requires two axes".into()));
        }
        let mut requested = [None, None];
        let mut arguments = [None, None];
        for (i, dim) in dims.iter().enumerate() {
            if dim.text() == "_" {
                continue;
            }
            let value = self.eval(env, dim)?;
            requested[i] = Some(self.feature_axis(env, dim, &value)?);
            arguments[i] = Some(value)
        }
        let mut cells = match v {
            Value::Traversal(path) => Cells::projected(path).map_err(bad)?,
            Value::Cells(c) => (**c).clone(),
            _ => {
                let [
                    Some(Value::Traversal(source)),
                    Some(Value::Traversal(target)),
                ] = &arguments
                else {
                    return Err(bad("relationship incidence requires two graph-bound axes. Use subjects(snapshot, keys)".into()));
                };
                if dtype.to_string() != "Bool" {
                    return Err(bad("relationship incidence requires Bool cells".into()));
                }
                self.incidence(env, site, source, target, v.clone())?
            }
        };
        cells.align(requested).map_err(bad)?;
        if let Some(actual) = cells.dtype
            && actual != dtype
        {
            return Err(bad(format!("expected {dtype} cells, got {actual}")));
        }
        if cells.dtype.is_none() {
            for cell in &mut cells.cells {
                cell.state = cell.state.cast(dtype)
            }
            cells.dtype = Some(dtype)
        }
        let unresolved = cells
            .cells
            .iter()
            .filter(|c| matches!(c.state, State::Pending(..)))
            .count();
        let check = Check {
            site: self.site(env, site),
            variable: site.text().to_string(),
            value: format!("{dtype}{:?}", cells.shape()),
            expected: site.text().to_string(),
            snapshot: Some(cells.snapshot().to_owned()),
            status: if unresolved == 0 {
                Status::Established
            } else {
                Status::Unknown
            },
            reason: format!("verified key coverage, {unresolved} unresolved cells"),
            evidence: None,
        };
        let out = if opt {
            Value::Cells(Rc::new(cells))
        } else {
            cells.dense().map_err(bad)?
        };
        self.evidence.checks.insert(self.next_check, check.into());
        self.next_check += 1;
        Ok(Some(out))
    }
}
