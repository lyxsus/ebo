use super::{
    Budget, Constraint, Result, SH, Shape, Shapes, Test, ill, objects, one,
    path::{Path, list},
};
use crate::{Ground, datatype, reason::Fault, view::View};
use oxrdf::{
    NamedNode,
    vocab::{rdf, rdfs, xsd},
};
use std::collections::{BTreeSet, HashMap, HashSet};

pub(super) fn iri(s: &str) -> Ground {
    Ground::Iri(NamedNode::new_unchecked(s).into())
}

fn require_iri(node: &Ground, local: &str, value: &Ground) -> Result<()> {
    if !matches!(value, Ground::Iri(_)) {
        return Err(ill(node, format!("sh:{local} requires an IRI")));
    }
    Ok(())
}

fn boolean(shapes: &View, n: &Ground, local: &str) -> Result<bool> {
    let Some((_, value)) = one(shapes, n, local)? else {
        return Ok(false);
    };
    if !datatype::accepts(&value, xsd::BOOLEAN.as_str()) {
        return Err(ill(n, format!("sh:{local} requires an xsd:boolean")));
    }
    Ok(matches!(
        datatype::literal(&value).unwrap().value(),
        "true" | "1"
    ))
}

fn limit(n: &Ground, local: &str, param: &Ground) -> Result<usize> {
    if let Some(v) = datatype::literal(param)
        && v.datatype() == xsd::INTEGER
        && let Ok(k) = v.value().parse::<usize>()
    {
        return Ok(k);
    }
    Err(ill(
        n,
        format!("sh:{local} requires a nonnegative xsd:integer fitting a count"),
    ))
}

fn qualified(
    shapes: &View,
    n: &Ground,
    rules: &mut Vec<Constraint>,
    property: bool,
    budget: &mut Budget,
) -> Result<()> {
    let qualified = one(shapes, n, "qualifiedValueShape")?;
    let disjoint = boolean(shapes, n, "qualifiedValueShapesDisjoint")?;
    let mut counts = Vec::new();
    for (local, component, min) in [
        (
            "qualifiedMinCount",
            "QualifiedMinCountConstraintComponent",
            true,
        ),
        (
            "qualifiedMaxCount",
            "QualifiedMaxCountConstraintComponent",
            false,
        ),
    ] {
        if let Some((id, param)) = one(shapes, n, local)? {
            counts.push((id, param.clone(), component, min, limit(n, local, &param)?));
        }
    }
    if qualified.is_none()
        && counts.is_empty()
        && one(shapes, n, "qualifiedValueShapesDisjoint")?.is_none()
    {
        return Ok(());
    }
    if !property || counts.is_empty() || qualified.is_none() {
        return Err(ill(
            n,
            "qualified counts require sh:path, sh:qualifiedValueShape and a qualified count",
        ));
    }
    let (shape_id, shape) = qualified.unwrap();
    let mut siblings = BTreeSet::new();
    let mut dependency = vec![shape_id];
    if let Some((id, _)) = one(shapes, n, "qualifiedValueShapesDisjoint")? {
        dependency.push(id);
    }
    if disjoint {
        for (id, parent) in shapes.edges(None, &format!("{SH}property"), Some(n)) {
            dependency.push(id);
            for (property_id, prop) in objects(shapes, &parent.triple[0], "property") {
                budget.charge(1)?;
                if let Some((sibling_id, other)) = one(shapes, &prop, "qualifiedValueShape")?
                    && other != shape
                {
                    dependency.extend([property_id, sibling_id]);
                    siblings.insert(other);
                }
            }
        }
    }
    for (id, parameter, component, min, limit) in counts {
        rules.push(Constraint {
            source: std::iter::once(id)
                .chain(dependency.iter().copied())
                .collect(),
            component,
            parameter,
            test: Test::Qualified {
                min,
                limit,
                shape: shape.clone(),
                siblings: siblings.iter().cloned().collect(),
            },
        });
    }
    Ok(())
}

fn shape(
    shapes: &View,
    n: &Ground,
    operators: &HashMap<&Ground, Option<usize>>,
    budget: &mut Budget,
) -> Result<Shape> {
    if !matches!(n, Ground::Iri(_)) && !n.text().starts_with("_:") {
        return Err(ill(n, "a shape must be an IRI or blank node"));
    }
    let path = one(shapes, n, "path")?
        .map(|(id, p)| {
            let mut source = vec![id];
            let path = Path::parse(shapes, &p, operators, &mut source, 0, budget)?;
            Ok((source, p, path))
        })
        .transpose()?;
    let classes = Path::classes().walk(shapes, n, false, budget)?;
    let node_shape = classes.contains_key(&iri(&format!("{SH}NodeShape")));
    let property_shape = classes.contains_key(&iri(&format!("{SH}PropertyShape")));
    if (node_shape && path.is_some()) || (property_shape && path.is_none()) {
        return Err(ill(
            n,
            "sh:NodeShape forbids sh:path and sh:PropertyShape requires it",
        ));
    }
    let mut targets = Vec::new();
    if (node_shape || property_shape)
        && let Some(route) = classes.get(&iri(rdfs::CLASS.as_str()))
    {
        require_iri(n, "targetClass", n)?;
        let mut source = route.clone();
        for kind in ["NodeShape", "PropertyShape"] {
            if let Some(proof) = classes.get(&iri(&format!("{SH}{kind}"))) {
                source.extend_from_slice(proof);
            }
        }
        targets.push((source, "targetClass".to_owned(), n.clone()));
    }
    for name in [
        "targetNode",
        "targetClass",
        "targetSubjectsOf",
        "targetObjectsOf",
    ] {
        for (id, value) in objects(shapes, n, name) {
            if name != "targetNode" {
                require_iri(n, name, &value)?
            } else if value.text().starts_with("_:") {
                return Err(ill(n, "sh:targetNode cannot be blank"));
            }
            targets.push((vec![id], name.to_string(), value));
        }
    }
    let active = !boolean(shapes, n, "deactivated")?;
    let mut metadata = vec![];
    let severity = one(shapes, n, "severity")?.map_or_else(
        || iri(&format!("{SH}Violation")),
        |(id, v)| {
            metadata.push(id);
            v
        },
    );
    require_iri(n, "severity", &severity)?;
    let mut messages = Vec::new();
    for (id, v) in objects(shapes, n, "message") {
        let Some(lit) = datatype::literal(&v) else {
            return Err(ill(n, "sh:message requires a string"));
        };
        if !matches!(lit.datatype(), xsd::STRING | rdf::LANG_STRING) {
            return Err(ill(n, "sh:message requires a string"));
        }
        messages.push(v);
        metadata.push(id);
    }
    let mut rules = Vec::new();
    for (name, component, min) in [
        ("minCount", "MinCountConstraintComponent", true),
        ("maxCount", "MaxCountConstraintComponent", false),
    ] {
        if let Some((id, param)) = one(shapes, n, name)? {
            if path.is_none() {
                return Err(ill(n, format!("sh:{name} requires sh:path")));
            }
            let limit = limit(n, name, &param)?;
            rules.push(Constraint {
                source: vec![id],
                parameter: param,
                component,
                test: Test::Count { min, limit },
            });
        }
    }
    qualified(shapes, n, &mut rules, path.is_some(), budget)?;
    for (name, component) in [
        ("class", "ClassConstraintComponent"),
        ("minInclusive", "MinInclusiveConstraintComponent"),
        ("datatype", "DatatypeConstraintComponent"),
        ("nodeKind", "NodeKindConstraintComponent"),
        ("in", "InConstraintComponent"),
        ("hasValue", "HasValueConstraintComponent"),
        ("property", "PropertyConstraintComponent"),
        ("node", "NodeConstraintComponent"),
        ("not", "NotConstraintComponent"),
        ("and", "AndConstraintComponent"),
        ("or", "OrConstraintComponent"),
        ("xone", "XoneConstraintComponent"),
    ] {
        if matches!(name, "datatype" | "minInclusive" | "nodeKind" | "in") {
            one(shapes, n, name)?;
        }
        for (id, param) in objects(shapes, n, name) {
            let mut source = vec![id];
            let test = match name {
                "class" => {
                    require_iri(n, name, &param)?;
                    Test::Class
                }
                "minInclusive" => {
                    let n = datatype::literal(&param)
                        .filter(|l| l.datatype() == xsd::INTEGER)
                        .and_then(|l| l.value().parse::<i128>().ok())
                        .ok_or_else(|| {
                            Fault::new(
                                "V002",
                                "sh:minInclusive requires an integer in the i128 range",
                            )
                        })?;
                    Test::MinInclusive(n)
                }
                "datatype" => {
                    require_iri(n, name, &param)?;
                    if !datatype::supported(param.text()) {
                        return Err(Fault::new(
                            "V002",
                            format!("unsupported sh:datatype {} at {}", param.text(), n.text()),
                        ));
                    }
                    Test::Datatype
                }
                "nodeKind" => {
                    if !matches!(
                        param.text().strip_prefix(SH),
                        Some(
                            "IRI"
                                | "BlankNode"
                                | "Literal"
                                | "BlankNodeOrIRI"
                                | "BlankNodeOrLiteral"
                                | "IRIOrLiteral"
                        )
                    ) {
                        return Err(ill(n, "invalid sh:nodeKind"));
                    }
                    Test::Kind
                }
                "in" => Test::In(
                    list(shapes, &param, &mut source, budget)?
                        .into_iter()
                        .collect(),
                ),
                "hasValue" => Test::HasValue,
                "property" => {
                    if one(shapes, &param, "path")?.is_none() {
                        return Err(ill(
                            &param,
                            "sh:property requires a property shape with sh:path",
                        ));
                    }
                    Test::Property
                }
                "node" | "not" => {
                    if name == "node" && one(shapes, &param, "path")?.is_some() {
                        return Err(ill(&param, "sh:node requires a node shape"));
                    }
                    Test::Logical(name, vec![param.clone()])
                }
                _ => Test::Logical(name, list(shapes, &param, &mut source, budget)?),
            };
            rules.push(Constraint {
                source,
                parameter: param,
                component,
                test,
            });
        }
    }
    Ok(Shape {
        active,
        path,
        targets,
        severity,
        messages,
        metadata,
        rules,
    })
}

// A malformed, recursive or unimplemented constraint must never be reported
// as a pass just because the shape currently has zero targets.
pub(super) fn compile(shapes: &View, budget: &mut Budget) -> Result<Shapes> {
    let mut todo = BTreeSet::new();
    // A shape can be an instance of a subclass of a shape class,
    // even if there are no explicit sh: parameters on it.
    for kind in ["NodeShape", "PropertyShape"] {
        todo.extend(
            Path::classes()
                .walk(shapes, &iri(&format!("{SH}{kind}")), true, budget)?
                .into_keys(),
        );
    }
    let mut operators = HashMap::new();
    for (id, fact) in shapes.indexed_facts() {
        budget.charge(1)?;
        let [s, p, o] = &fact.triple;
        if s.text().starts_with("_:") {
            // Path operators require a single outgoing arc. Index it once.
            operators
                .entry(s)
                .and_modify(|id| *id = None)
                .or_insert(Some(id));
        }
        if p.text() == rdf::TYPE.as_str()
            && matches!(
                o.text().strip_prefix(SH),
                Some(
                    "ConstraintComponent"
                        | "SPARQLConstraint"
                        | "SPARQLFunction"
                        | "SPARQLTarget"
                        | "SPARQLRule"
                        | "TripleRule"
                )
            )
        {
            return Err(Fault::new(
                "V002",
                format!("unsupported SHACL extension {}", o.text()),
            ));
        }
        let Some(local) = p.text().strip_prefix(SH) else {
            continue;
        };
        match local {
            "inversePath" | "alternativePath" | "zeroOrOnePath" | "zeroOrMorePath"
            | "oneOrMorePath" | "name" | "description" | "order" | "group" | "defaultValue" => {
                continue;
            }
            "targetNode"
            | "targetClass"
            | "targetSubjectsOf"
            | "targetObjectsOf"
            | "severity"
            | "deactivated"
            | "message"
            | "path"
            | "class"
            | "datatype"
            | "nodeKind"
            | "property"
            | "minInclusive"
            | "minCount"
            | "maxCount"
            | "qualifiedMinCount"
            | "qualifiedMaxCount"
            | "qualifiedValueShape"
            | "qualifiedValueShapesDisjoint"
            | "node"
            | "and"
            | "or"
            | "not"
            | "xone"
            | "hasValue"
            | "in" => {
                todo.insert(s.clone());
            }
            _ => {
                return Err(Fault::new(
                    "V002",
                    format!("unsupported SHACL parameter sh:{local} at {}", s.text()),
                ));
            }
        }
    }
    let mut result = Shapes::new();
    while let Some(n) = todo.pop_first() {
        if result.contains_key(&n) {
            continue;
        }
        let s = shape(shapes, &n, &operators, budget)?;
        for c in &s.rules {
            todo.extend(c.test.children(&c.parameter).into_iter().cloned())
        }
        result.insert(n, s);
    }
    let mut depths = HashMap::new();
    for n in result.keys() {
        depth(&result, n, &mut HashSet::new(), &mut depths)?;
    }
    Ok(result)
}

fn depth<'a>(
    all: &'a Shapes,
    n: &'a Ground,
    stack: &mut HashSet<&'a Ground>,
    memo: &mut HashMap<&'a Ground, usize>,
) -> Result<usize> {
    if let Some(d) = memo.get(n) {
        return Ok(*d);
    }
    if !stack.insert(n) {
        return Err(Fault::new(
            "V002",
            format!("recursive SHACL shape at {}", n.text()),
        ));
    }
    if stack.len() > 32 {
        return Err(Fault::new("V003", "shape nesting exceeds 32"));
    }
    let mut d = 1;
    for c in &all[n].rules {
        for child in c.test.children(&c.parameter) {
            d = d.max(1 + depth(all, child, stack, memo)?)
        }
    }
    if d > 32 {
        return Err(Fault::new("V003", "shape nesting exceeds 32"));
    }
    stack.remove(n);
    memo.insert(n, d);
    Ok(d)
}
