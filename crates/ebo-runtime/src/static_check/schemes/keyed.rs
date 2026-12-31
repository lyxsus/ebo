//! The coordinate order is evidence distinct from the element type. Graph
//! snapshot identity and frame headers may require data unavailable to reflection.
use super::super::semantic::contracts;
use super::{Id, Kind, Node, Program, Result, Scope, Signature, Types, arithmetic};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub(super) struct Keyed {
    axes: BTreeMap<Id, Node>,
    frames: BTreeMap<Id, Node>,
}

impl Keyed {
    pub(super) fn merge(&mut self, a: Id, b: Id) {
        if self.axes.get(&a) != self.axes.get(&b) {
            self.axes.remove(&b);
        }
    }
}

impl Signature {
    pub(in crate::static_check) fn axis(&self, id: Id) -> Option<&Node> {
        self.types.keyed.axes.get(&id)
    }
    pub(in crate::static_check) fn frame_source(&self, name: &str) -> Option<&Node> {
        self.types
            .keyed
            .frames
            .get(&name.strip_prefix("frame:")?.parse::<usize>().ok()?)
    }
}

impl Types {
    pub(super) fn scalar_call(&mut self, op: &str, input: Id) -> Option<Id> {
        let policy = contracts::native(op)?;
        let result = policy.get("scalarResult")?;
        if policy.accepted.iter().any(|k| k == self.sort(input)) {
            Some(self.make(result, vec![]))
        } else {
            None
        }
    }

    fn length(&self, id: Id) -> Option<usize> {
        let origin = self.origins.get(&id).unwrap_or(&id);
        self.shapes
            .known_length(*origin)
            .or_else(|| self.positions.get(origin).map(Vec::len))
    }

    fn same_length(&mut self, a: Option<usize>, b: Option<usize>) -> Result<()> {
        match (a, b) {
            (Some(i), Some(j)) if i != j => Err(format!("incompatible lengths {i} and {j}")),
            (Some(_), Some(_)) => Ok(()),
            _ => {
                self.shapes
                    .residuals
                    .insert("sequences require equal lengths".into());
                Ok(())
            }
        }
    }

    // Compare resolved IRIs, never source spelling. Even equal literal keys
    // cannot establish that two dynamically scoped axes share a snapshot.
    fn axis_keys(&self, source: &Node) -> Option<Vec<&str>> {
        let plan = self.plan.as_ref()?;
        if source.kind() != Kind::List {
            return None;
        }
        source
            .children()
            .map(|item| plan.iris.get(&item).map(|iri| iri.as_str()))
            .collect()
    }

    fn check_axes(&mut self, left: Id, right: Id, reorder: bool) -> Result<()> {
        let known = |id| {
            self.keyed
                .axes
                .get(&self.root(id))
                .and_then(|n| self.axis_keys(n))
        };
        if let (Some(mut a), Some(mut b)) = (known(left), known(right)) {
            if reorder {
                a.sort_unstable();
                b.sort_unstable();
            }
            if a != b {
                return Err("incompatible axis keys or order".into());
            }
        }
        self.shapes.residuals.insert(
            if reorder {
                "alignment requires compatible spaces, snapshots and key sets"
            } else {
                "keyed dot requires identical spaces, snapshots and ordered keys"
            }
            .into(),
        );
        Ok(())
    }

    fn list_number(&self, list: Id) -> Result<super::Sort> {
        if let Some((name, args)) = &self.nodes[self.root(list)]
            && name == "List"
            && let [item] = args.as_slice()
        {
            let scalar = self.sort(*item);
            if matches!(scalar, "Int" | "Float" | "Decimal" | "Rational") {
                return Ok(scalar);
            }
        }
        Err("expected a numerical list".into())
    }

    pub(super) fn keyed_call(
        &mut self,
        p: &Program,
        m: usize,
        n: &Node,
        s: &Scope,
        d: usize,
        parts: &[Node],
    ) -> Option<Result<Id>> {
        let plan = self.plan.clone()?;
        let rule = plan.transfers.get(n)?.as_str();
        if !matches!(rule, "axis" | "align" | "keyed" | "values" | "dot")
            || parts
                .iter()
                .any(|v| matches!(v.kind(), Kind::Spread | Kind::NamedArgument))
        {
            return None;
        }
        Some((|| {
            let arg = parts.first().ok_or("missing vector or keys")?;
            let first = self.expr(p, m, arg, s, d + 1)?;
            let (kind, _) = self.nodes[self.root(first)]
                .clone()
                .ok_or("unknown axis or vector type")?;
            let source = self
                .keyed
                .axes
                .get(&self.root(first))
                .unwrap_or(arg)
                .clone();
            match (rule, parts) {
                ("axis", [_]) if matches!(kind.as_str(), "Frame" | "Keyed" | "Tensor") => {
                    let result = self.make("Axis", vec![]);
                    self.keyed.axes.insert(result, source);
                    Ok(result)
                }
                ("keyed", [_, data]) if matches!(kind.as_str(), "List" | "Axis") => {
                    let values = self.expr(p, m, data, s, d + 1)?;
                    self.list_number(values)?;
                    let keys = self.axis_keys(&source);
                    if let Some(ref keys) = keys
                        && keys.iter().collect::<BTreeSet<_>>().len() != keys.len()
                    {
                        return Err("an axis requires distinct keys".into());
                    }
                    let len = keys.map(|v| v.len()).or_else(|| self.length(first));
                    self.same_length(len, self.length(values))?;
                    let result = self.make("Keyed", vec![]);
                    self.keyed.axes.insert(result, source);
                    if let Some(n) = len {
                        self.shapes.remember_length(result, n);
                    }
                    Ok(result)
                }
                ("align", [_, axis]) if matches!(kind.as_str(), "Keyed" | "Tensor") => {
                    let other = self.expr(p, m, axis, s, d + 1)?;
                    if !matches!(&self.nodes[self.root(other)],Some((n,_)) if n=="Axis") {
                        return Err("expected target axis".into());
                    }
                    self.check_axes(first, other, true)?;
                    let source = self
                        .keyed
                        .axes
                        .get(&self.root(other))
                        .unwrap_or(axis)
                        .clone();
                    let result = self.make(&kind, vec![]);
                    self.keyed.axes.insert(result, source);
                    if let Some(n) = self.length(first) {
                        self.shapes.remember_length(result, n);
                    }
                    Ok(result)
                }
                ("dot", [_, rhs]) => {
                    let other = self.expr(p, m, rhs, s, d + 1)?;
                    let value = if kind == "Keyed"
                        && matches!(&self.nodes[self.root(other)],Some((n,_)) if n=="Keyed")
                    {
                        self.check_axes(first, other, false)?;
                        contracts::native(&kind)
                            .and_then(|c| c.get("valuesKind"))
                            .ok_or("missing keyed element contract")?
                    } else {
                        self.same_length(self.length(first), self.length(other))?;
                        arithmetic(
                            Kind::Star,
                            self.list_number(first)?,
                            self.list_number(other)?,
                        )
                    };
                    Ok(self.make(value, vec![]))
                }
                ("values", [_]) => {
                    let c = contracts::native(&kind).ok_or("unresolved values input")?;
                    self.contracts.insert(kind.clone());
                    let elem = if let Some(name) = c.get("valuesKind") {
                        self.make(name, vec![])
                    } else if kind == "Frame" && !c.outputs.is_empty() {
                        let origin = *self.origins.get(&first).unwrap_or(&first);
                        let node = self.parameters.get(&origin).unwrap_or(arg);
                        self.keyed.frames.insert(origin, node.clone());
                        let mut labels = c.outputs.clone();
                        labels.sort();
                        let choices = labels.iter().map(|v| self.make(v, vec![])).collect();
                        let scalar = self.make(&format!("frame:{origin}"), choices);
                        self.shapes
                            .residuals
                            .insert("element type depends on the frame header".into());
                        self.make("List", vec![scalar])
                    } else {
                        return Err("unresolved element type".into());
                    };
                    let result = self.make("List", vec![elem]);
                    if let Some(n) = self.length(first) {
                        self.shapes.remember_length(result, n);
                    }
                    Ok(result)
                }
                _ => Err(format!("unsupported {rule} input {kind}")),
            }
        })())
    }
}
