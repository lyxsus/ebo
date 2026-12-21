//! SHACL property paths over a selected view. A node reached by two routes
//! counts once. Keep one concrete route for each endpoint.
use super::{Budget, Result, SH, ill, objects};
use crate::{Ground, view::View};
use oxrdf::vocab::{rdf, rdfs};
use std::{
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    fmt,
};

pub(super) type Routes = BTreeMap<Ground, Vec<usize>>;

#[derive(Debug)]
pub(super) enum Path {
    Predicate(String),
    Sequence(Vec<Path>),
    Alternative(Vec<Path>),
    Inverse(Box<Path>),
    Repeat(Box<Path>, char),
}

impl fmt::Display for Path {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Predicate(p) => write!(f, "<{p}>"),
            Self::Inverse(p) => write!(f, "^{p}"),
            Self::Repeat(p, q) => write!(f, "{p}{q}"),
            Self::Sequence(ps) | Self::Alternative(ps) => {
                let sep = if matches!(self, Self::Sequence(_)) {
                    "/"
                } else {
                    "|"
                };
                write!(
                    f,
                    "({})",
                    ps.iter()
                        .map(ToString::to_string)
                        .collect::<Vec<_>>()
                        .join(sep)
                )
            }
        }
    }
}

// Capture the actual list cells during parsing. This also keeps the
// declared order of logical and alternative paths available to explanations.
pub(super) fn list(
    graph: &View,
    head: &Ground,
    source: &mut Vec<usize>,
    budget: &mut Budget,
) -> Result<Vec<Ground>> {
    let mut seen = HashSet::new();
    let mut items = Vec::new();
    let mut cur = head.clone();
    while cur.text() != rdf::NIL.as_str() {
        if !seen.insert(cur.clone()) {
            return Err(ill(&cur, "cyclic RDF list"));
        }
        for (p, is_item) in [(rdf::FIRST, true), (rdf::REST, false)] {
            let mut values = graph.edges(Some(&cur), p.as_str(), None);
            let Some((id, edge)) = values.next() else {
                return Err(ill(&cur, format!("missing {p} in RDF list")));
            };
            if values.next().is_some() {
                return Err(ill(&cur, format!("multiple {p} values in RDF list")));
            }
            budget.charge(1)?;
            source.push(id);
            let v = edge.triple[2].clone();
            if is_item { items.push(v) } else { cur = v }
        }
    }
    Ok(items)
}

impl Path {
    pub(super) fn classes() -> Self {
        Self::Sequence(vec![
            Self::Predicate(rdf::TYPE.as_str().into()),
            Self::Repeat(
                Box::new(Self::Predicate(rdfs::SUB_CLASS_OF.as_str().into())),
                '*',
            ),
        ])
    }

    pub(super) fn parse(
        shapes: &View,
        node: &Ground,
        operators: &HashMap<&Ground, Option<usize>>,
        source: &mut Vec<usize>,
        depth: usize,
        budget: &mut Budget,
    ) -> Result<Self> {
        if depth >= 32 {
            return Err(ill(node, "cyclic or too deeply nested path"));
        }
        budget.charge(1)?;
        if let Ground::Iri(p) = node {
            return Ok(Self::Predicate(p.as_str().into()));
        }
        if !node.text().starts_with("_:") {
            return Err(ill(node, "path requires an IRI or blank node"));
        }
        let mut parse_many = |head: &Ground, budget: &mut Budget| -> Result<Vec<Self>> {
            let items = list(shapes, head, source, budget)?;
            if items.len() < 2 {
                return Err(ill(node, "path list requires at least two items"));
            }
            items
                .iter()
                .map(|n| Self::parse(shapes, n, operators, source, depth + 1, budget))
                .collect()
        };
        if shapes
            .edges(Some(node), rdf::FIRST.as_str(), None)
            .next()
            .is_some()
        {
            for prop in [
                "inversePath",
                "alternativePath",
                "zeroOrMorePath",
                "oneOrMorePath",
                "zeroOrOnePath",
            ] {
                if !objects(shapes, node, prop).is_empty() {
                    return Err(ill(node, "ambiguous list and operator path"));
                }
            }
            return Ok(Self::Sequence(parse_many(node, budget)?));
        }
        let id = match operators.get(node) {
            Some(Some(id)) => *id,
            Some(None) => return Err(ill(node, "a path operator needs exactly one triple")),
            None => return Err(ill(node, "missing property path")),
        };
        let f = shapes.fact(id);
        let Some(op) = f.triple[1].text().strip_prefix(SH) else {
            return Err(ill(node, "invalid path operator"));
        };
        let inner = &f.triple[2];
        if op == "alternativePath" {
            let paths = parse_many(inner, budget)?;
            source.push(id);
            return Ok(Self::Alternative(paths));
        }
        source.push(id);
        let p = Box::new(Self::parse(
            shapes,
            inner,
            operators,
            source,
            depth + 1,
            budget,
        )?);
        match op {
            "inversePath" => Ok(Self::Inverse(p)),
            "zeroOrMorePath" => Ok(Self::Repeat(p, '*')),
            "oneOrMorePath" => Ok(Self::Repeat(p, '+')),
            "zeroOrOnePath" => Ok(Self::Repeat(p, '?')),
            _ => Err(ill(node, "invalid path operator")),
        }
    }

    pub(super) fn walk(
        &self,
        view: &View,
        start: &Ground,
        reverse: bool,
        budget: &mut Budget,
    ) -> Result<Routes> {
        let initials = || Routes::from([(start.clone(), Vec::new())]);
        budget.charge(1)?;
        let mut out = Routes::new();
        match self {
            Self::Predicate(p) => {
                let (s, o, key) = if reverse {
                    (None, Some(start), 0)
                } else {
                    (Some(start), None, 2)
                };
                for (id, f) in view.edges(s, p, o) {
                    budget.charge(1)?;
                    out.insert(f.triple[key].clone(), vec![id]);
                }
            }
            Self::Inverse(p) => return p.walk(view, start, !reverse, budget),
            Self::Alternative(ps) => {
                for p in ps {
                    for (k, v) in p.walk(view, start, reverse, budget)? {
                        out.entry(k).or_insert(v);
                    }
                }
            }
            Self::Sequence(ps) => {
                out = initials();
                for i in 0..ps.len() {
                    let p = &ps[if reverse { ps.len() - i - 1 } else { i }];
                    for (k, route) in std::mem::take(&mut out) {
                        for (end, step) in p.walk(view, &k, reverse, budget)? {
                            if let std::collections::btree_map::Entry::Vacant(e) = out.entry(end) {
                                budget.charge(route.len())?;
                                e.insert(route.iter().copied().chain(step).collect());
                            }
                        }
                    }
                }
            }
            Self::Repeat(p, q) => {
                if *q != '+' {
                    out = initials()
                }
                let mut pending = VecDeque::from([start.clone()]);
                while let Some(cur) = pending.pop_front() {
                    for (end, step) in p.walk(view, &cur, reverse, budget)? {
                        if out.contains_key(&end) {
                            continue;
                        }
                        let base = out.get(&cur).map_or(&[][..], Vec::as_slice);
                        budget.charge(base.len())?;
                        let path = base.iter().copied().chain(step).collect();
                        if *q != '?' && end != *start {
                            pending.push_back(end.clone())
                        }
                        out.insert(end, path);
                    }
                }
            }
        }
        Ok(out)
    }
}
