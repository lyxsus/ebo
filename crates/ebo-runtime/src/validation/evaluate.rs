use super::{
    Branch, Budget, Constraint, Report, Result, SH, Shape, Shapes, Target, Test, Violation,
    path::{Path, Routes},
};
use crate::{Ground, datatype, view::View};
use std::collections::BTreeMap;

struct Validator<'a> {
    view: &'a View,
    shapes: &'a View,
    program: &'a Shapes,
}

#[derive(Default)]
struct Outcome {
    issues: Vec<Violation>,
    roots: Vec<usize>,
}

struct Scope<'a> {
    id: &'a Ground,
    shape: &'a Shape,
    focus: &'a Ground,
    values: &'a Routes,
    incoming: &'a [usize],
}

pub(super) fn run(
    view: &View,
    shapes: &View,
    program: &Shapes,
    requested: Option<&std::collections::BTreeSet<Ground>>,
    budget: &mut Budget,
) -> Result<Report> {
    let v = Validator {
        view,
        shapes,
        program,
    };
    let mut report = Report {
        view: view.identity().to_owned(),
        shapes: shapes.identity().to_owned(),
        targets: Vec::new(),
        results: Vec::new(),
    };
    for (id, shape) in program {
        if !shape.active {
            continue;
        }
        // Deduplicate by shape and focus, even when multiple declarations
        // or several subclasses select the same node.
        let mut focus = BTreeMap::new();
        for (source, name, value) in &shape.targets {
            let selected = match name.as_str() {
                "targetNode" => Routes::from([(value.clone(), Vec::new())]),
                "targetClass" => Path::classes().walk(view, value, true, budget)?,
                "targetSubjectsOf" | "targetObjectsOf" => {
                    let slot = if name == "targetSubjectsOf" { 0 } else { 2 };
                    let mut selected = Routes::new();
                    for (k, f) in view.edges(None, value.text(), None) {
                        budget.charge(1)?;
                        selected
                            .entry(f.triple[slot].clone())
                            .or_insert_with(|| vec![k]);
                    }
                    selected
                }
                _ => unreachable!(),
            };
            for (node, steps) in selected {
                if requested.is_some_and(|keys| !keys.contains(&node)) {
                    continue;
                }
                focus.entry(node).or_insert((source, steps));
            }
        }
        for (node, (declaration, steps)) in focus {
            let outcome = v.apply(id, &node, &steps, budget)?;
            report.targets.push(Target {
                shape: id.clone(),
                focus: node,
                conforms: outcome.issues.is_empty(),
                selection: shapes.trace(declaration.clone()),
                evidence: view.trace(outcome.roots),
            });
            report.results.extend(outcome.issues);
        }
    }
    Ok(report)
}

impl Validator<'_> {
    fn apply(
        &self,
        id: &Ground,
        focus: &Ground,
        incoming: &[usize],
        budget: &mut Budget,
    ) -> Result<Outcome> {
        budget.charge(incoming.len() + 1)?;
        let shape = &self.program[id];
        let mut out = Outcome {
            issues: Vec::new(),
            roots: incoming.to_vec(),
        };
        if !shape.active {
            return Ok(out);
        }
        let values = match &shape.path {
            None => Routes::from([(focus.clone(), Vec::new())]),
            Some((_, _, p)) => p.walk(self.view, focus, false, budget)?,
        };
        out.roots.extend(values.values().flatten().copied());
        let scope = Scope {
            id,
            shape,
            focus,
            values: &values,
            incoming,
        };
        for rule in &shape.rules {
            budget.charge(values.len() + 1)?;
            self.test(&scope, rule, &mut out, budget)?;
        }
        out.roots.sort_unstable();
        out.roots.dedup();
        Ok(out)
    }

    fn branch(&self, id: &Ground, node: &Ground, budget: &mut Budget) -> Result<Branch> {
        let r = self.apply(id, node, &[], budget)?;
        Ok(Branch {
            shape: id.clone(),
            value: node.clone(),
            conforms: r.issues.is_empty(),
            evidence: self.view.trace(r.roots),
            problems: r.issues.into_iter().map(|e| e.message).collect(),
        })
    }

    fn test(
        &self,
        s: &Scope<'_>,
        c: &Constraint,
        out: &mut Outcome,
        budget: &mut Budget,
    ) -> Result<()> {
        let param = &c.parameter;
        let values = s.values;
        let mut roots: Vec<_> = s
            .incoming
            .iter()
            .copied()
            .chain(values.values().flatten().copied())
            .collect();
        let issue = |value: Option<&Ground>,
                     msg: String,
                     count: Option<usize>,
                     branches: Vec<Branch>,
                     roots: &[usize],
                     budget: &mut Budget|
         -> Result<Violation> {
            budget.charge(roots.len() + values.len() + 1)?;
            budget.charge(c.source.len() + s.shape.metadata.len())?;
            let mut source = c.source.clone();
            source.extend_from_slice(&s.shape.metadata);
            if let Some((ids, _, _)) = &s.shape.path {
                budget.charge(ids.len())?;
                source.extend(ids);
            }
            let message = if s.shape.messages.is_empty() {
                msg
            } else {
                let custom = s
                    .shape
                    .messages
                    .iter()
                    .filter_map(datatype::literal)
                    .map(|lit| lit.value().to_owned())
                    .collect::<Vec<_>>()
                    .join(" · ");
                format!("{custom} ({msg})")
            };
            Ok(Violation {
                shape: s.id.clone(),
                focus: s.focus.clone(),
                component: format!("{SH}{}", c.component),
                path: s.shape.path.as_ref().map(|p| p.1.clone()),
                path_text: s.shape.path.as_ref().map(|p| p.2.to_string()),
                path_definition: s
                    .shape
                    .path
                    .as_ref()
                    .map(|(ids, _, _)| self.shapes.trace(ids[1..].to_vec())),
                severity: s.shape.severity.clone(),
                parameter: param.clone(),
                message,
                messages: s.shape.messages.clone(),
                values: values.keys().cloned().collect(),
                value: value.cloned(),
                count,
                branches,
                source: self.shapes.trace(source),
                evidence: self.view.trace(roots.to_vec()),
            })
        };

        match &c.test {
            Test::Property => {
                for (v, path) in values {
                    let route = s.incoming.iter().chain(path).copied().collect::<Vec<_>>();
                    let nested = self.apply(param, v, &route, budget)?;
                    out.issues.extend(nested.issues);
                    out.roots.extend(nested.roots);
                }
            }
            Test::HasValue => {
                if !values.contains_key(param) {
                    out.issues.push(issue(
                        None,
                        format!("missing required value {}", param.text()),
                        None,
                        vec![],
                        &roots,
                        budget,
                    )?);
                }
            }
            Test::Count { min, limit } | Test::Qualified { min, limit, .. } => {
                let mut branches = Vec::new();
                let count = if let Test::Qualified {
                    shape, siblings, ..
                } = &c.test
                {
                    let mut n = 0;
                    for v in values.keys() {
                        let check = self.branch(shape, v, budget)?;
                        let mut qualifies = check.conforms;
                        branches.push(check);
                        for other in siblings {
                            let check = self.branch(other, v, budget)?;
                            qualifies &= !check.conforms;
                            branches.push(check);
                        }
                        n += usize::from(qualifies);
                    }
                    roots.extend(branches.iter().flat_map(|b| b.evidence.roots()).copied());
                    out.roots.extend(roots.iter().copied());
                    n
                } else {
                    values.len()
                };
                if (*min && count < *limit) || (!*min && count > *limit) {
                    let bound = if *min { "at least" } else { "at most" };
                    let what = if matches!(c.test, Test::Qualified { .. }) {
                        "qualifying"
                    } else {
                        "distinct"
                    };
                    let noun = if *limit == 1 { "value" } else { "values" };
                    let msg = format!("expected {bound} {limit} {what} {noun}, found {count}");
                    out.issues
                        .push(issue(None, msg, Some(count), branches, &roots, budget)?);
                }
            }
            Test::Logical(op, children) => {
                for node in values.keys() {
                    let branches = children
                        .iter()
                        .map(|id| self.branch(id, node, budget))
                        .collect::<Result<Vec<_>>>()?;
                    let n = branches.iter().filter(|b| b.conforms).count();
                    let ok = match *op {
                        "and" | "node" => n == children.len(),
                        "not" => n == 0,
                        "or" => n != 0,
                        "xone" => n == 1,
                        _ => unreachable!(),
                    };
                    let base = roots.len();
                    roots.extend(branches.iter().flat_map(|b| b.evidence.roots()).copied());
                    out.roots.extend_from_slice(&roots[base..]);
                    if !ok {
                        let msg = match *op {
                            "node" => "sh:node did not match the required shape".to_owned(),
                            "not" => "sh:not matched the excluded shape".to_owned(),
                            _ => {
                                let noun = if children.len() == 1 {
                                    "branch"
                                } else {
                                    "branches"
                                };
                                format!("sh:{op} matched {n} of {} {noun}", children.len())
                            }
                        };
                        out.issues
                            .push(issue(Some(node), msg, Some(n), branches, &roots, budget)?);
                    }
                    roots.truncate(base);
                }
            }
            _ => {
                for node in values.keys() {
                    let msg = match &c.test {
                        Test::Class => {
                            let classes = Path::classes().walk(self.view, node, false, budget)?;
                            if let Some(proof) = classes.get(param) {
                                out.roots.extend(proof);
                                continue;
                            }
                            format!("no class evidence for {} as {}", node.text(), param.text())
                        }
                        Test::MinInclusive(bound) => {
                            if let Some(l) = datatype::literal(node)
                                && l.datatype() == oxrdf::vocab::xsd::INTEGER
                            {
                                let n = l.value().parse::<i128>().map_err(|_| {
                                    crate::reason::Fault::new(
                                        "V002",
                                        "sh:minInclusive needs an integer in the i128 range",
                                    )
                                })?;
                                if n >= *bound {
                                    continue;
                                }
                            }
                            format!("{} must be an integer at least {bound}", node.text())
                        }
                        Test::Datatype => {
                            if datatype::accepts(node, param.text()) {
                                continue;
                            }
                            format!(
                                "expected a well-formed {} literal, found {}",
                                param.text(),
                                node.text()
                            )
                        }
                        Test::Kind => {
                            if matches_kind(node, param) {
                                continue;
                            }
                            format!("{} does not have node kind {}", node.text(), param.text())
                        }
                        Test::In(options) => {
                            if options.contains(node) {
                                continue;
                            }
                            format!("{} is outside the permitted set", node.text())
                        }
                        _ => unreachable!(),
                    };
                    out.issues
                        .push(issue(Some(node), msg, None, Vec::new(), &roots, budget)?);
                }
            }
        }
        Ok(())
    }
}

fn matches_kind(node: &Ground, kind: &Ground) -> bool {
    let iri = matches!(node, Ground::Iri(_));
    let blank = node.text().starts_with("_:");
    let literal = node.text().starts_with('"');
    match kind.text().strip_prefix(SH) {
        Some("IRI") => iri,
        Some("BlankNode") => blank,
        Some("Literal") => literal,
        Some("BlankNodeOrIRI") => blank || iri,
        Some("BlankNodeOrLiteral") => blank || literal,
        Some("IRIOrLiteral") => iri || literal,
        _ => false,
    }
}
