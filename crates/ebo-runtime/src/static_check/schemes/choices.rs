//! Keep the functions in a finite distribution separate until a callback
//! consumes a draw. Within one callback every use shares the same actual.
//! Nested expectations introduce a fresh choice under their parent case.
use super::super::semantic::contracts;
use super::{Id, Kind, Node, Program, Result, Scope, Signature, Target, Types};
use std::{collections::BTreeMap, rc::Rc};

#[derive(Default)]
pub(super) struct Choices {
    sources: BTreeMap<Id, Rc<(usize, Scope, Vec<Node>)>>,
    draws: Vec<Draw>,
    parent: Option<usize>,
}

pub(in crate::static_check) struct Draw {
    pub parent: Option<usize>,
    pub site: Node,
    pub source: Node,
    pub input: Id,
    pub output: Id,
}

impl Signature {
    pub(in crate::static_check) fn draws(&self) -> impl Iterator<Item = Draw> + '_ {
        self.types.choices.draws.iter().map(|d| Draw {
            parent: d.parent,
            site: d.site.clone(),
            source: d.source.clone(),
            input: self.types.root(d.input),
            output: self.types.root(d.output),
        })
    }
}

impl Types {
    pub(super) fn finite_choices(
        &mut self,
        p: &Program,
        m: usize,
        n: &Node,
        s: &Scope,
        d: usize,
        parts: &[Node],
    ) -> Option<Result<Id>> {
        let plan = self.plan.clone()?;
        let policy = plan.transfers.get(n)?.as_str();
        if !matches!(policy, "uniform" | "expectation") {
            return None;
        }
        let op = p.native(m, &n.first_child()?)?;
        let contract = contracts::native(&op)?;
        let arg = |key: &str| parts.get(contract.get(key)?.parse::<usize>().ok()?);
        if policy == "uniform" && parts.len() == 1 {
            let xs = arg("choicesPosition")?;
            let (module, scope, items) = if xs.kind() == Kind::Reference
                && !s.contains_key(xs.first_token()?.text())
                && let Ok(Target::Declaration(id)) = p.resolve_expr(m, xs)
                && p.binding(id).kind != ebo_modules::KindOfBinding::Function
            {
                let b = p.binding(id);
                (
                    b.owner,
                    self.environments.get(&b.owner).cloned().unwrap_or_default(),
                    b.body()?,
                )
            } else {
                (m, s.clone(), xs.clone())
            };
            if items.kind() != Kind::List
                || items
                    .children()
                    .any(|v| matches!(v.kind(), Kind::Spread | Kind::Generator | Kind::Guard))
            {
                return None;
            }
            let values = items.children().collect::<Vec<_>>();
            if !(1..=4096).contains(&values.len()) {
                return Some(Err("invalid uniform distribution length".into()));
            }
            let ty = self.make(contract.get("unaryResult")?, vec![]);
            self.choices
                .sources
                .insert(ty, Rc::new((module, scope, values)));
            return Some(Ok(ty));
        }
        if policy != "expectation" || parts.len() != 2 {
            return None;
        }
        let domain = arg("drawPosition")?;
        let f = parts.get(contract.callback()?)?;
        Some((|| {
            let value = self.expr(p, m, domain, s, d + 1)?;
            let id = self.origins.get(&value).copied().unwrap_or(value);
            let choices = self
                .choices
                .sources
                .get(&id)
                .cloned()
                .ok_or("unknown finite distribution")?;
            let mut total = self.make("Int", vec![]);
            for actual in &choices.2 {
                if self.choices.draws.len() >= 4096 {
                    return Err("finite choice analysis budget exceeded".into());
                }
                // The same lambda occurrence is specialized under distinct
                // draws. Do not publish its local types as unconditional.
                let start = self.trace.as_ref().map_or(0, Vec::len);
                let input = self.expr(p, choices.0, actual, &choices.1, d + 1)?;
                let index = self.choices.draws.len();
                let parent = self.choices.parent.replace(index);
                self.choices.draws.push(Draw {
                    parent,
                    site: n.clone(),
                    source: actual.clone(),
                    input,
                    output: input,
                });
                let output = self.callback(p, m, f, s, d + 1, &[input])?;
                self.choices.parent = parent;
                self.choices.draws[index].output = output;
                if let Some(trace) = &mut self.trace {
                    trace.truncate(start);
                }
                total = self.operation(Kind::Plus, total, output)?;
            }
            let count = self.make("Int", vec![]);
            self.operation(Kind::Slash, total, count)
        })())
    }
}
