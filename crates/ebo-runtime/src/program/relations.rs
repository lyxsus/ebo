//! Query answers as tensors, and tensors back as triples. Neither direction
//! builds a list or a record per row.
use super::{Value, collections::digest, values::Fields};
use crate::{Ground, datatype, exact::Atom, memory};
use ebo_binary::{Scalar, Tensor};
use oxrdf::{NamedOrBlankNode, Term, vocab::xsd};
use std::rc::Rc;

type Result<T> = std::result::Result<T, String>;

enum Number {
    Whole(i64),
    Real(f64),
}

fn number(term: &Ground) -> Option<Number> {
    let literal = datatype::literal(term)?;
    let kind = literal.datatype();
    if kind == xsd::DECIMAL || kind == xsd::DOUBLE || kind == xsd::FLOAT {
        let x: f64 = literal.value().parse().ok()?;
        x.is_finite().then_some(Number::Real(x))
    } else if [
        xsd::INTEGER,
        xsd::LONG,
        xsd::INT,
        xsd::SHORT,
        xsd::BYTE,
        xsd::UNSIGNED_LONG,
        xsd::UNSIGNED_INT,
        xsd::UNSIGNED_SHORT,
        xsd::UNSIGNED_BYTE,
        xsd::POSITIVE_INTEGER,
        xsd::NEGATIVE_INTEGER,
        xsd::NON_NEGATIVE_INTEGER,
        xsd::NON_POSITIVE_INTEGER,
    ]
    .contains(&kind)
    {
        literal.value().parse().ok().map(Number::Whole)
    } else {
        None
    }
}

fn vector(dtype: &str, cells: Vec<[u8; 8]>) -> Result<Value> {
    let n = cells.len();
    Tensor::new(dtype.parse()?, vec![n], cells.into_flattened().into())
        .map(|t| Value::Dense(Box::new(t)))
}

/// The column as Int64 or Float64, if every term in it is such a number.
fn numbers(terms: &[Ground], ids: impl Iterator<Item = u32>) -> Result<Option<Value>> {
    let mut whole = Vec::new();
    let mut real = Vec::new();
    for id in ids {
        match number(&terms[id as usize]) {
            Some(Number::Whole(x)) if real.is_empty() => whole.push(x),
            Some(Number::Whole(x)) => real.push(x as f64),
            Some(Number::Real(x)) => {
                real.extend(whole.drain(..).map(|x| x as f64));
                real.push(x)
            }
            None => return Ok(None),
        }
    }
    if real.is_empty() {
        vector("Int64", whole.into_iter().map(i64::to_le_bytes).collect()).map(Some)
    } else {
        vector("Float64", real.into_iter().map(f64::to_le_bytes).collect()).map(Some)
    }
}

pub(super) fn tensors(rows: &crate::algebra::Rows) -> Result<Value> {
    let (count, width) = (rows.keys.len(), rows.columns.len());
    if let Some(e) = memory::lacks(count.saturating_mul(width + 1).saturating_mul(8)) {
        return Err(e);
    }
    let terms = rows.keys.terms();
    let column = |j| (0..count).map(move |i| rows.keys.cells(i)[j]);
    let mut columns: Vec<Option<Value>> = Vec::with_capacity(width);
    // Mark the terms that the remaining columns name, then number them in order.
    let mut place = vec![u32::MAX; terms.len()];
    for j in 0..width {
        let values = numbers(terms, column(j))?;
        if values.is_none() {
            column(j).for_each(|id| place[id as usize] = 0);
        }
        columns.push(values);
    }
    let mut named = Vec::new();
    for (place, term) in place.iter_mut().zip(terms.iter()) {
        if *place == 0 {
            super::ordered::stable(term)?;
            *place = named.len() as u32;
            named.push(Value::from_atom(Atom::Term(term.clone())));
        }
    }
    let mut fields = std::collections::BTreeMap::new();
    for (j, (name, values)) in rows.columns.iter().zip(columns).enumerate() {
        let values = match values {
            Some(v) => v,
            None => vector(
                "Int64",
                column(j)
                    .map(|id| i64::from(place[id as usize]).to_le_bytes())
                    .collect(),
            )?,
        };
        fields.insert(name.trim_start_matches('?').to_owned(), values);
    }
    let witnesses = rows.keys.values();
    let witnesses = vector(
        "Int64",
        witnesses.map(|p| (p.len() as i64).to_le_bytes()).collect(),
    )?;
    Ok(Value::Record(Fields::few([
        ("columns", Value::Record(fields.into())),
        ("terms", Value::List(named.into())),
        ("witnesses", witnesses),
    ])))
}

pub(super) fn graph(
    terms: &[Value],
    subjects: &Tensor,
    predicate: &Ground,
    objects: &Tensor,
) -> Result<Value> {
    let rows = subjects.len();
    if subjects.shape().len() != 1
        || !subjects.dtype().integer()
        || objects.shape() != subjects.shape()
    {
        return Err("tensorGraph expects an integer vector of subjects and as many objects".into());
    }
    let Ground::Iri(predicate) = predicate else {
        return Err("tensorGraph expects an IRI predicate".into());
    };
    if let Some(e) = memory::lacks(rows.saturating_mul(256)) {
        return Err(e);
    }
    let terms = terms
        .iter()
        .map(|v| {
            let term = v.as_ground().ok_or("expected a list of RDF terms")?;
            super::ordered::stable(&term)?;
            match term {
                Ground::Iri(n) => Ok(Term::NamedNode(n.as_ref().clone())),
                Ground::Other(s) => s.parse::<Term>().map_err(|e| e.to_string()),
            }
        })
        .collect::<Result<Vec<_>>>()?;
    let term = |t: &Tensor, i| match t.get(i)? {
        Scalar::Int(at) => usize::try_from(at)
            .ok()
            .and_then(|at| terms.get(at))
            .cloned()
            .ok_or_else(|| "term position out of bounds".to_string()),
        _ => Err("expected term positions".into()),
    };
    let mut triples = Vec::with_capacity(rows);
    for i in 0..rows {
        let subject = match term(subjects, i)? {
            Term::NamedNode(n) => NamedOrBlankNode::NamedNode(n),
            Term::BlankNode(n) => NamedOrBlankNode::BlankNode(n),
            _ => return Err("a subject must be an IRI or a blank node".into()),
        };
        let object = if objects.dtype().integer() {
            term(objects, i)?
        } else {
            let Scalar::Float(x) = objects.get(i)? else {
                return Err("expected numbers or term positions".into());
            };
            oxrdf::Literal::from(x).into()
        };
        triples.push(oxrdf::Triple::new(
            subject,
            predicate.as_ref().clone(),
            object,
        ));
    }
    let data = crate::view::Data::new("tensors".into(), ebo_data::Dataset::from_triples(triples));
    let source = format!("tensors@{}", digest(&data)?);
    Ok(Value::Graph(Rc::new(crate::view::Data::new(
        source,
        data.dataset,
    ))))
}
