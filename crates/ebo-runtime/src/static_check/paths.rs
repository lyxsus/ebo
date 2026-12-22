//! Reject impossible local contracts without reading a graph. Named field
//! references can be recursive. Inspect only the requested path.
use super::{Checker, Kind, ModuleId, Node, Params, Target, operator};
use std::collections::BTreeSet;

type Axes = [Option<String>; 2];

impl Checker<'_> {
    pub(super) fn inspect_shape(&mut self, m: ModuleId, n: &Node, args: &Params) {
        let mut labels = BTreeSet::new();
        let mut properties = BTreeSet::new();
        for item in n.children() {
            let mut children = item.children();
            let pred = children.next().unwrap();
            let label = pred.first_token().unwrap();
            let local = label.text().rsplit("::").next().unwrap();
            if !labels.insert(local.to_string())
                || self
                    .program
                    .module(m)
                    .vocabularies
                    .resolve(&pred)
                    .ok()
                    .is_some_and(|p| !properties.insert(p.value))
            {
                self.diagnostic(m, &pred, "G003", format!("duplicate shape field {local}"))
            }
            if label.kind() == Kind::Name && self.program.module(m).vocabulary("").is_none() {
                self.diagnostic(
                    m,
                    &pred,
                    "R002",
                    "a bare shape field requires a default vocabulary".into(),
                )
            }
            let mut expected = children.next().unwrap();
            if expected.kind() == Kind::Call && self.named_call(m, &expected, args, "Cardinality") {
                let sub = expected.children().skip(1).collect::<Vec<_>>();
                if sub.len() != 3 {
                    continue;
                }
                if item
                    .children_with_tokens()
                    .any(|e| matches!(e.kind(), Kind::Plus | Kind::Star | Kind::Question))
                {
                    self.diagnostic(m, &item, "G003", "multiple cardinality modifiers".into())
                }
                let bounds = sub[1..]
                    .iter()
                    .map(|n| n.to_string().parse::<usize>())
                    .collect::<Result<Vec<_>, _>>();
                match bounds {
                    Ok(b) if b[0] <= b[1] => (),
                    _ => self.diagnostic(
                        m,
                        &expected,
                        "G003",
                        "expected nonnegative cardinalities with minimum <= maximum".into(),
                    ),
                }
                expected = sub[0].clone();
            }
            if expected.kind() == Kind::Call && self.named_call(m, &expected, args, "List") {
                if expected.children().count() != 2 {
                    self.diagnostic(m, &expected, "G003", "List requires one item type".into());
                    continue;
                }
                expected = expected.last_child().unwrap();
            }
            self.inspect_type(m, &expected, args);
            if let Some(relation) = children.next() {
                self.require(
                    m,
                    &relation,
                    args,
                    "derived field",
                    &["Relationship", "Pattern"],
                );
            }
        }
    }

    fn axes(&self, m: ModuleId, n: &Node, fuel: &mut usize) -> Option<Axes> {
        *fuel = fuel.checked_sub(1)?;
        let label = |ty: &Node| {
            self.program.native(m, ty).or_else(|| {
                self.program
                    .module(m)
                    .vocabularies
                    .resolve(ty)
                    .ok()
                    .map(|v| v.value.as_str().into())
            })
        };
        match n.kind() {
            Kind::Group => self.axes(m, &n.first_child()?, fuel),
            Kind::Call => {
                let name = self.program.native(m, &n.first_child()?)?;
                if name == "edge" {
                    let mut axes = [None, None];
                    for a in n.children().filter(|a| a.kind() == Kind::NamedArgument) {
                        let idx = match a.first_token()?.text() {
                            "source" => 0,
                            "target" => 1,
                            _ => continue,
                        };
                        axes[idx] = label(&a.first_child()?);
                    }
                    Some(axes)
                } else if matches!(name.as_str(), "transpose" | "transitive" | "closure") {
                    let mut axes = self.axes(m, &n.children().nth(1)?, fuel)?;
                    if name == "transpose" {
                        axes.swap(0, 1)
                    }
                    Some(axes)
                } else {
                    None
                }
            }
            Kind::Pattern => n
                .children()
                .filter(|k| k.kind() == Kind::Output)
                .map(|k| {
                    k.first_child()
                        .and_then(|a| a.first_child())
                        .and_then(|t| label(&t))
                })
                .collect::<Vec<_>>()
                .try_into()
                .ok(),
            Kind::Binary if operator(n).kind() == Kind::At => {
                let [x, _] = self.axes(m, &n.first_child()?, fuel)?;
                let [_, y] = self.axes(m, &n.last_child()?, fuel)?;
                Some([x, y])
            }
            Kind::Reference | Kind::Lookup | Kind::Select => {
                let Target::Declaration(id) = self.program.resolve_expr(m, n).ok()? else {
                    return None;
                };
                let b = self.program.binding(id);
                self.axes(b.owner, &b.body()?, fuel)
            }
            _ => None,
        }
    }
    pub(super) fn inspect_relation(&mut self, m: ModuleId, n: &Node) {
        let (left, right) = if n.kind() == Kind::Binary {
            let Some([_, a]) = self.axes(m, &n.first_child().unwrap(), &mut 48) else {
                return;
            };
            let Some([b, _]) = self.axes(m, &n.last_child().unwrap(), &mut 48) else {
                return;
            };
            (a, b)
        } else {
            let Some(expr) = n.children().nth(1) else {
                return;
            };
            let Some([a, b]) = self.axes(m, &expr, &mut 48) else {
                return;
            };
            (a, b)
        };
        if let (Some(a), Some(b)) = (left, right)
            && a != b
            && a != "Term"
            && b != "Term"
        {
            self.diagnostic(
                m,
                n,
                "G002",
                format!("incompatible relationship axes {a} and {b}"),
            )
        }
    }
}
