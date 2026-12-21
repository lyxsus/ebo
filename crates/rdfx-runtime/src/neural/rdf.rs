//! The readable feature profile is an ordinary RDFx dataset. Require one
//! closed default graph so extra fields cannot be hidden from validation.
use super::{Dtype, Frame, Header, Result, Role, Route, frame::AXIS, invalid};
use oxrdf::{
    NamedNode, NamedOrBlankNode, Term,
    vocab::{rdf, xsd},
};
use rdfx_data::Dataset;
use std::collections::HashMap;

pub const VOCABULARY: &str = "https://example.org/neural/";
fn nn(local: &str) -> NamedNode {
    NamedNode::new_unchecked(format!("{VOCABULARY}{local}"))
}
fn iri(v: Term) -> Result<String> {
    if let Term::NamedNode(n) = v {
        Ok(n.into_string())
    } else {
        Err(invalid("expected a named frame identifier or key"))
    }
}
fn integer(v: Term) -> Result<usize> {
    if let Term::Literal(l) = v
        && l.datatype() == xsd::INTEGER
    {
        return l.value().parse().map_err(invalid);
    }
    Err(invalid("expected a nonnegative xsd:integer"))
}
fn mask(v: Term) -> Result<bool> {
    if let Term::Literal(l) = v
        && l.datatype() == xsd::BOOLEAN
    {
        match l.value() {
            "true" | "1" => return Ok(true),
            "false" | "0" => return Ok(false),
            _ => (),
        }
    }
    Err(invalid("expected an xsd:boolean mask entry"))
}
fn number(v: Term, dtype: Dtype) -> Result<f64> {
    if let Term::Literal(l) = v {
        if dtype == Dtype::Int32 && l.datatype() == xsd::INTEGER {
            return l.value().parse::<i32>().map(f64::from).map_err(invalid);
        }
        if dtype != Dtype::Int32
            && [xsd::INTEGER, xsd::DECIMAL, xsd::DOUBLE, xsd::FLOAT].contains(&l.datatype())
        {
            if l.datatype() == xsd::INTEGER && l.value().parse::<num_bigint::BigInt>().is_err() {
                return Err(invalid("ill-formed integer"));
            }
            if l.datatype() == xsd::DECIMAL && l.value().contains(['e', 'E']) {
                return Err(invalid("ill-formed decimal"));
            }
            let x = if l.datatype() == xsd::FLOAT {
                f64::from(l.value().parse::<f32>().map_err(invalid)?)
            } else {
                l.value().parse::<f64>().map_err(invalid)?
            };
            return dtype.cast(x);
        }
    }
    Err(invalid("expected a numeric literal compatible with dtype"))
}

#[derive(Default)]
struct Reader(HashMap<Term, HashMap<NamedNode, Term>>);
impl Reader {
    fn property(&mut self, s: &Term, p: NamedNode) -> Result<Term> {
        self.0
            .get_mut(s)
            .and_then(|x| x.remove(&p))
            .ok_or_else(|| invalid(format!("missing {p} on {s} or reused list cell")))
    }
    fn get(&mut self, s: &Term, local: &str) -> Result<Term> {
        self.property(s, nn(local))
    }
    fn list(&mut self, mut cell: Term, size: usize) -> Result<Vec<Term>> {
        let mut items = Vec::with_capacity(size);
        for _ in 0..size {
            if cell == rdf::NIL.into() {
                return Err(invalid("missing key or short RDF list"));
            }
            items.push(self.property(&cell, rdf::FIRST.into_owned())?);
            cell = self.property(&cell, rdf::REST.into_owned())?;
        }
        if cell != rdf::NIL.into() {
            return Err(invalid("oversized or cyclic RDF list"));
        }
        Ok(items)
    }
    fn list_field(&mut self, s: &Term, p: &str, size: usize) -> Result<Vec<Term>> {
        let cell = self.get(s, p)?;
        self.list(cell, size)
    }
    fn axis(&mut self, cell: Term, size: usize) -> Result<Vec<String>> {
        self.list(cell, size)?.into_iter().map(iri).collect()
    }
}

impl Frame {
    pub fn from_dataset(data: &Dataset) -> Result<Self> {
        if data.named_graphs().len() != 0 || data.triple_count() > 300_000 {
            return Err(invalid(
                "expected one default frame graph within 300000 triples",
            ));
        }
        let mut root = None;
        let mut r = Reader::default();
        for t in data.default_graph().triples() {
            let s = match &t.subject {
                NamedOrBlankNode::NamedNode(x) => Term::NamedNode(x.clone()),
                NamedOrBlankNode::BlankNode(x) => Term::BlankNode(x.clone()),
            };
            if t.predicate == rdf::TYPE
                && t.object == Term::NamedNode(nn("Frame"))
                && root.replace(s.clone()).is_some()
            {
                return Err(invalid("multiple feature frame roots"));
            }
            if r.0
                .entry(s)
                .or_default()
                .insert(t.predicate.clone(), t.object.clone())
                .is_some()
            {
                return Err(invalid(format!("ambiguous frame property {}", t.predicate)));
            }
        }
        let s = root.ok_or_else(|| invalid("missing nn::Frame"))?;
        r.property(&s, rdf::TYPE.into_owned())?;
        let version = integer(r.get(&s, "version")?)?
            .try_into()
            .map_err(invalid)?;
        let dims = r.list_field(&s, "dimensions", 2)?;
        let (m, n) = (integer(dims[0].clone())?, integer(dims[1].clone())?);
        if m > AXIS || n > AXIS {
            return Err(invalid("axis exceeds key budget"));
        }
        let axes = r.list_field(&s, "axes", 2)?;
        let dtype = match iri(r.get(&s, "dtype")?)?.strip_prefix(VOCABULARY) {
            Some("Int32") => Dtype::Int32,
            Some("Float32") => Dtype::Float32,
            Some("Float64") => Dtype::Float64,
            _ => return Err(invalid("unsupported frame dtype")),
        };
        let return_path = if let Some(t) = r.0.get_mut(&s).and_then(|p| p.remove(&nn("returnPath")))
        {
            if r.property(&t, rdf::TYPE.into_owned())? != Term::NamedNode(nn("GradientRoute")) {
                return Err(invalid("expected nn::GradientRoute"));
            }
            Some(Route {
                id: iri(t.clone())?,
                forward_frame: iri(r.get(&t, "forwardFrame")?)?,
                space: iri(r.get(&t, "space")?)?,
            })
        } else {
            None
        };
        let header = Header {
            version,
            role: Role::Features,
            id: iri(s.clone())?,
            snapshot: iri(r.get(&s, "snapshot")?)?,
            query: iri(r.get(&s, "query")?)?,
            model: iri(r.get(&s, "model")?)?,
            revision: iri(r.get(&s, "revision")?)?,
            space: iri(r.get(&s, "space")?)?,
            draw: iri(r.get(&s, "draw")?)?,
            axes: [r.axis(axes[0].clone(), m)?, r.axis(axes[1].clone(), n)?],
            dimensions: [m, n],
            dtype,
            mask: r
                .list_field(&s, "mask", m)?
                .into_iter()
                .map(mask)
                .collect::<Result<_>>()?,
            return_path,
            parent: None,
        };
        header.validate()?;
        let mut values = Vec::with_capacity(m * n);
        for row in r.list_field(&s, "values", m)? {
            for x in r.list(row, n)? {
                values.push(number(x, dtype)?);
            }
        }
        if r.0.values().any(|fields| !fields.is_empty()) {
            return Err(invalid("unconsumed frame data or unexpected predicate"));
        }
        Self::new(header, values)
    }
}
