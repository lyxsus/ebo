//! The fast path is deliberately narrow. A function whose entire body is
//! p::field without guards or annotations has exactly one path dependency.
//! General closures are re-evaluated, including reductions over other rows.
use super::super::{Instance, neural};
use super::{
    Axis, Cell, Cells, Engine, Env, Ground, Kind, Node, Rc, State, Traversal, Value, capacity,
};
use ebo_modules::{BindingId, Result};
use std::collections::BTreeMap;

pub(super) type Columns = BTreeMap<Ground, (Instance, BindingId)>;

struct Column {
    key: Ground,
    function: Value,
    direct: Option<(Instance, Node, String)>,
}
impl Engine<'_> {
    fn direct_column(&self, f: &Value) -> Option<(Instance, Node, String)> {
        if !self.fusion {
            return None;
        }
        let &Value::Function(instance, id) = f else {
            return None;
        };
        let b = self.program.binding(id);
        let p = b.parameters();
        if b.annotation().is_some()
            || p.len() != 1
            || p[0].parent()?.first_child().is_some()
            || b.statement
                .children()
                .filter(|n| n.kind() == Kind::Parameters)
                .count()
                != 1
        {
            return None;
        }
        let body = b.body()?;
        if body.kind() != Kind::Reference {
            return None;
        }
        let token = body.first_token()?;
        let (base, field) = token.text().split_once("::")?;
        if base != p[0].text() || field.contains("::") {
            return None;
        }
        Some((instance, body, field.into()))
    }
    fn compute_cell(
        &mut self,
        env: &Env,
        site: &Node,
        subject: &Traversal,
        column: &Column,
        previous: Option<&Cell>,
    ) -> Result<(Cell, bool)> {
        if let Some((instance, body, field)) = &column.direct {
            let scope = Env {
                instance: *instance,
                ..Default::default()
            };
            let path = self.path_member(&scope, body, subject, field, None)?;
            let Value::Traversal(current) = &path else {
                unreachable!()
            };
            if let Some(old) = previous
                && let [last] = old.evidence.as_slice()
                && old.origin.is_none()
                && last.valid()
                && last.complete()
                && current.valid()
                && current.complete()
                && current.keys.keys().eq(last.keys.keys())
                && !matches!(old.state, State::Pending(..))
            {
                // The numerical answer can be reused. Proofs MUST come from
                // the new view even if only the witness set changed.
                return Ok((
                    Cell {
                        state: old.state.clone(),
                        origin: None,
                        evidence: vec![current.clone()],
                    },
                    true,
                ));
            }
            return Ok((Cell::observed(path, vec![]), false));
        }
        self.feature_reads.push(Vec::new());
        let result = self.applied(
            env,
            site,
            &column.function,
            Value::Traversal(Rc::new(subject.clone())),
        );
        let reads = self.feature_reads.pop().unwrap();
        if let Some(outer) = self.feature_reads.last_mut() {
            outer.extend(reads.iter().cloned())
        }
        Ok((Cell::observed(result?, reads), false))
    }

    pub(in crate::program) fn map_subjects(
        &mut self,
        env: &Env,
        node: &Node,
        f: &Value,
        path: &Traversal,
    ) -> Result<Value> {
        let axis = path.axis().map_err(|e| self.error(env, node, "F001", e))?;
        let rows = axis
            .keys()
            .iter()
            .map(|k| Value::Traversal(Rc::new(path.restrict(k))))
            .collect();
        let values = self.mapped(env, node, f, rows)?;
        Ok(Value::Mapped(axis, Rc::new(values)))
    }

    pub(super) fn compute_columns(
        &mut self,
        env: &Env,
        node: &Node,
        driving: &Value,
        features: &Value,
        previous: Option<&Cells>,
    ) -> Result<Value> {
        let program = self.program;
        let owner = self.module_of(env.instance);
        let bad = |msg: String| program.error(owner, node, "F003", msg);
        let Value::Traversal(source) = driving else {
            return Err(bad("bind driving keys using subjects(graph, keys)".into()));
        };
        if source.projection.is_some() {
            return Err(bad(
                "pass graph-bound subjects before field projection".into()
            ));
        }
        let Value::Projection(_, names) = features else {
            return Err(bad(
                "use a closed projection of public feature functions".into()
            ));
        };
        let mut columns = vec![];
        let mut identities = BTreeMap::new();
        for name in names.iter() {
            let key = self.feature_key(env, node, name)?;
            let function = self.member(env, node, features.clone(), name)?;
            let function = self.call_target(env, node, function)?;
            if !neural::callable(&function) {
                return Err(bad(format!("feature {name} is not callable")));
            }
            if let Value::Function(i, b) = &function {
                identities.insert(key.clone(), (*i, *b));
            }
            let direct = if source.shape.is_none() {
                self.direct_column(&function)
            } else {
                None
            };
            columns.push(Column {
                key,
                function,
                direct,
            })
        }
        let axes = [
            source.axis().map_err(bad)?,
            Rc::new(
                Axis::new(
                    "rdf",
                    columns.iter().map(|c| c.key.clone()).collect(),
                    "local",
                )
                .map_err(|e| bad(e.message))?,
            ),
        ];
        let size = capacity(&axes).map_err(bad)?;
        let left = (self.mapping_remaining.get())
            .checked_sub(size)
            .ok_or_else(|| bad("feature call budget exceeded".into()))?;
        self.mapping_remaining.set(left);
        let mut old = BTreeMap::new();
        if let Some(table) = previous {
            let Some(prev) = table.computed.as_deref() else {
                return Err(bad("refreshFeatures needs a computed table".into()));
            };
            for (i, cell) in table.cells.iter().enumerate() {
                let (r, c) = table.key(i);
                if identities.contains_key(c) && prev.get(c) == identities.get(c) {
                    old.insert((r, c), cell);
                }
            }
        }
        let mut values = Vec::with_capacity(size);
        let mut changes = Vec::new();
        let dtype = previous.and_then(|c| c.dtype);
        for r in axes[0].keys() {
            let subject = source.restrict(r);
            for column in &columns {
                let key = (r, &column.key);
                let (mut cell, reused) = self
                    .compute_cell(env, node, &subject, column, old.get(&key).copied())
                    .map_err(|mut e| {
                        e.notes.push(format!(
                            "row {}, field {} at {}",
                            r.text(),
                            column.key.text(),
                            source.view.identity()
                        ));
                        e
                    })?;
                if !reused {
                    changes.push((r.clone(), column.key.clone()));
                    if let Some(dtype) = dtype {
                        cell.state = cell.state.cast(dtype)
                    }
                }
                values.push(cell)
            }
        }
        let mut table = Cells::new(axes, source.view.clone(), values).map_err(bad)?;
        table.computed = Some(Rc::new(identities));
        table.changes = changes;
        table.dtype = dtype;
        if dtype.is_some() {
            table.settle().map_err(bad)
        } else {
            Ok(Value::Cells(Rc::new(table)))
        }
    }
}
