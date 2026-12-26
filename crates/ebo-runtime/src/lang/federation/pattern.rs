//! Read the Service node emitted by sparql.ebo. Serialize only closed,
//! validated syntax. Never splice query text or an outer row into the body.
use super::{Error, Request};
use oxiri::Iri;
use oxrdf::{Literal, NamedNode, Variable, vocab::rdf};
use serde_json::Value as Json;

type Check<T> = Result<T, Error>;
fn word(v: &Json) -> Check<&str> {
    v.as_str().ok_or(Error::Syntax)
}
fn list(v: &Json) -> Check<&[Json]> {
    v.as_array().map(Vec::as_slice).ok_or(Error::Syntax)
}

#[derive(Default)]
struct Names {
    base: Option<Iri<String>>,
    bases: Vec<Iri<String>>,
    prefixes: Vec<Iri<String>>,
}

impl Names {
    fn resolve(&self, text: &Json, index: &Json) -> Check<Iri<String>> {
        let text = word(text)?;
        let base = match index.as_i64() {
            Some(-1) => self.base.as_ref(),
            Some(n) if n >= 0 => Some(self.bases.get(n as usize).ok_or(Error::Syntax)?),
            _ => return Err(Error::Syntax),
        };
        match base {
            None => Iri::parse(text.to_owned()),
            Some(base) => base.resolve(text),
        }
        .map_err(|_| Error::Syntax)
    }

    fn iri(&self, t: &Json) -> Check<NamedNode> {
        let name = match word(&t[0])? {
            "I" if list(t)?.len() == 2 => word(&t[1])?.to_owned(),
            "I" => self.resolve(&t[1], &t[2])?.into_inner(),
            "P" => {
                let i = t[1].as_u64().ok_or(Error::Syntax)? as usize;
                let prefix = self.prefixes.get(i).ok_or(Error::Syntax)?;
                format!("{}{}", prefix, word(&t[2])?)
            }
            "R" if t[1] == "type" => return Ok(rdf::TYPE.into_owned()),
            _ => return Err(Error::Unsupported),
        };
        NamedNode::new(name).map_err(|_| Error::Syntax)
    }

    fn term(&self, t: &Json, vars: &mut Vec<Variable>) -> Check<String> {
        let literal = match word(&t[0])? {
            "V" => {
                let v = Variable::new(word(&t[1])?).map_err(|_| Error::Syntax)?;
                if !vars.contains(&v) {
                    vars.push(v.clone());
                }
                return Ok(v.to_string());
            }
            "S" => Literal::new_simple_literal(word(&t[1])?),
            "L" => Literal::new_language_tagged_literal(
                word(&t[1])?,
                word(&t[2])?.trim_start_matches('@'),
            )
            .map_err(|_| Error::Syntax)?,
            "D" => Literal::new_typed_literal(word(&t[1])?, self.iri(&t[2])?),
            "N" => {
                let datatype =
                    NamedNode::new(format!("http://www.w3.org/2001/XMLSchema#{}", word(&t[2])?))
                        .map_err(|_| Error::Syntax)?;
                Literal::new_typed_literal(word(&t[1])?, datatype)
            }
            _ => return Ok(self.iri(t)?.to_string()),
        };
        Ok(literal.to_string())
    }

    fn body(&self, node: &Json, vars: &mut Vec<Variable>) -> Check<String> {
        match word(&node[0])? {
            "Service" => Err(Error::Nested),
            "Bgp" => {
                let mut out = Vec::new();
                for triple in list(&node[1])? {
                    let [s, p, o] = list(triple)? else {
                        return Err(Error::Syntax);
                    };
                    out.push(format!(
                        "{} {} {} .",
                        self.term(s, vars)?,
                        self.term(p, vars)?,
                        self.term(o, vars)?
                    ));
                }
                Ok(out.join(" "))
            }
            "Graph" => Ok(format!(
                "GRAPH {} {{ {} }}",
                self.term(&node[1], vars)?,
                self.body(&node[2], vars)?
            )),
            "LeftJoin" if list(&node[3])?.is_empty() => Ok(format!(
                "{} OPTIONAL {{ {} }}",
                self.body(&node[1], vars)?,
                self.body(&node[2], vars)?
            )),
            "Join" | "Union" => {
                let op = if node[0] == "Union" { "UNION " } else { "" };
                Ok(format!(
                    "{{ {} }} {op}{{ {} }}",
                    self.body(&node[1], vars)?,
                    self.body(&node[2], vars)?
                ))
            }
            _ => Err(Error::Unsupported),
        }
    }

    fn walk(&self, tree: &Json, out: &mut Vec<Request>) -> Check<()> {
        let Some(items) = tree.as_array() else {
            return Ok(());
        };
        if tree[0] == "Service" {
            if tree[1][0] == "V" {
                return Err(Error::Variable);
            }
            let service = self.iri(&tree[1])?;
            let mut variables = Vec::new();
            let body = self.body(&tree[2], &mut variables)?;
            out.push(Request {
                service,
                variables,
                select: format!("SELECT * WHERE {{ {body} }}"),
                silent: tree[3].as_bool().ok_or(Error::Syntax)?,
            });
        } else {
            for item in items {
                self.walk(item, out)?;
            }
        }
        Ok(())
    }
}

pub(super) fn collect(tree: &Json, context: Option<(&Json, Option<&str>)>) -> Check<Vec<Request>> {
    let mut names = Names::default();
    if let Some((doc, base)) = context {
        names.base = base
            .map(|b| Iri::parse(b.to_owned()))
            .transpose()
            .map_err(|_| Error::Syntax)?;
        for item in list(&doc["bases"])? {
            names.bases.push(names.resolve(&item[0], &item[1])?);
        }
        for item in list(&doc["prefixes"])? {
            names.prefixes.push(names.resolve(&item[0], &item[1])?);
        }
    }
    let mut out = Vec::new();
    names.walk(tree, &mut out)?;
    Ok(out)
}

// Values in plan.ebo use an empty list for UNDEF. A B node there is
// existential syntax, not an RDF result blank. Fail closed for that case.
fn cell(term: &Option<oxrdf::Term>) -> Check<Json> {
    use oxrdf::{Term, vocab::xsd};
    use serde_json::json;
    Ok(match term {
        None => json!([]),
        Some(Term::NamedNode(i)) => json!(["I", i.as_str()]),
        Some(Term::BlankNode(_)) => return Err(Error::ScopedBlank),
        Some(Term::Triple(_)) => return Err(Error::Unsupported),
        Some(Term::Literal(l)) => match l.language() {
            Some(tag) => json!(["L", l.value(), format!("@{tag}")]),
            None if l.datatype() == xsd::STRING => json!(["S", l.value()]),
            None => json!(["D", l.value(), ["I", l.datatype().as_str()]]),
        },
    })
}

pub(super) fn lower(
    tree: &mut Json,
    leaves: &mut std::slice::Iter<'_, super::Observation>,
) -> Check<()> {
    use serde_json::json;
    if tree[0] == "Service" {
        let result = leaves.next().ok_or(Error::Syntax)?;
        let vars = result
            .request
            .variables
            .iter()
            .map(|v| json!(["V", v.as_str()]))
            .collect::<Vec<_>>();
        let rows = result
            .rows
            .iter()
            .map(|row| row.iter().map(cell).collect::<Check<Vec<_>>>())
            .collect::<Check<Vec<_>>>()?;
        *tree = json!(["Values", vars, rows]);
    } else if let Some(children) = tree.as_array_mut() {
        for child in children {
            lower(child, leaves)?;
        }
    }
    Ok(())
}
