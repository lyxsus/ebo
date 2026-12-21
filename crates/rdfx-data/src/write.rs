use crate::Dataset;
use oxrdf::{BlankNode, GraphName, NamedOrBlankNode, Term, Triple};
use std::{
    collections::HashMap,
    fmt::{self, Write},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RdfVersion {
    V11,
    V12,
}

/// Select a target explicitly. RDFx uses the current data grammar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Rdfx,
    TriG(RdfVersion),
    NQuads(RdfVersion),
    Turtle(RdfVersion),
    NTriples(RdfVersion),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportError {
    NamedGraphs,
    EmptyNamedGraphs,
    TripleTerms,
    DirectionalLiterals,
}

impl fmt::Display for ExportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NamedGraphs => "this format would discard named graphs. Use RDFx or TriG",
            Self::EmptyNamedGraphs => "N-Quads would discard empty named graphs. Use RDFx or TriG",
            Self::TripleTerms => "RDF 1.1 cannot represent triple terms. Use RDF 1.2 or RDFx",
            Self::DirectionalLiterals => {
                "RDF 1.1 cannot represent language direction. Use RDF 1.2 or RDFx"
            }
        })
    }
}

impl std::error::Error for ExportError {}

impl Dataset {
    /// Regenerate RDFx from graph membership alone. No access to source text,
    /// occurrence ranges, input labels or vocabulary declarations is needed.
    pub fn to_rdfx(&self) -> String {
        Writer::default().dataset(self, Format::Rdfx)
    }

    /// Check the target before writing. Never flatten graphs, drop empty
    /// graphs, assert quotes or coerce RDF 1.2 values into RDF 1.1.
    pub fn export(&self, format: Format) -> Result<String, ExportError> {
        let version = match format {
            Format::Rdfx => return Ok(self.to_rdfx()),
            Format::Turtle(version) | Format::NTriples(version) => {
                if self.named_graphs().len() != 0 {
                    return Err(ExportError::NamedGraphs);
                }
                version
            }
            Format::NQuads(version) => {
                if self.named_graphs().any(|(_, g)| g.triples().len() == 0) {
                    return Err(ExportError::EmptyNamedGraphs);
                }
                version
            }
            Format::TriG(version) => version,
        };
        if version == RdfVersion::V11 {
            for t in self.graphs().flat_map(|(_, graph)| graph.triples()) {
                match &t.object {
                    Term::Triple(_) => return Err(ExportError::TripleTerms),
                    Term::Literal(l) if l.direction().is_some() => {
                        return Err(ExportError::DirectionalLiterals);
                    }
                    _ => (),
                }
            }
        }
        Ok(Writer::default().dataset(self, format))
    }
}

/// A single label allocator spans graph headers and all levels of quotation.
/// Full IRIs and explicit list cells also work for shared tails and cycles.
#[derive(Default)]
struct Writer<'a> {
    labels: HashMap<&'a BlankNode, usize>,
    output: String,
}

impl<'a> Writer<'a> {
    fn dataset(mut self, dataset: &'a Dataset, format: Format) -> String {
        for (name, graph) in dataset.graphs() {
            let block =
                !name.is_default_graph() && matches!(format, Format::Rdfx | Format::TriG(_));
            if block {
                self.output.push_str(if format == Format::Rdfx {
                    "graph "
                } else {
                    "GRAPH "
                });
                self.name(name);
                if graph.triples().len() == 0 {
                    self.output.push_str(if format == Format::Rdfx {
                        " {}.\n"
                    } else {
                        " {}\n"
                    });
                    continue;
                }
                self.output.push_str(" {\n");
            }
            for triple in graph.triples() {
                if block {
                    self.output.push_str("    ");
                }
                self.triple(triple);
                if matches!(format, Format::NQuads(_)) && !name.is_default_graph() {
                    self.output.push(' ');
                    self.name(name);
                }
                self.output.push_str(if format == Format::Rdfx {
                    ".\n"
                } else {
                    " .\n"
                });
            }
            if block {
                self.output.push_str(if format == Format::Rdfx {
                    "}.\n"
                } else {
                    "}\n"
                });
            }
        }
        self.output
    }

    fn name(&mut self, name: &'a GraphName) {
        match name {
            GraphName::NamedNode(iri) => write!(self.output, "{iri}").unwrap(),
            GraphName::BlankNode(blank) => self.blank(blank),
            GraphName::DefaultGraph => unreachable!("only named graphs have labels"),
        }
    }

    fn blank(&mut self, blank: &'a BlankNode) {
        let next = self.labels.len();
        let id = self.labels.entry(blank).or_insert(next);
        write!(self.output, "_:b{id}").unwrap();
    }

    fn triple(&mut self, triple: &'a Triple) {
        match &triple.subject {
            NamedOrBlankNode::NamedNode(iri) => write!(self.output, "{iri}").unwrap(),
            NamedOrBlankNode::BlankNode(blank) => self.blank(blank),
        }
        write!(self.output, " {} ", triple.predicate).unwrap();
        match &triple.object {
            Term::NamedNode(iri) => write!(self.output, "{iri}").unwrap(),
            Term::BlankNode(blank) => self.blank(blank),
            Term::Literal(literal) => write!(self.output, "{literal}").unwrap(),
            Term::Triple(quoted) => {
                self.output.push_str("<<(");
                self.triple(quoted);
                self.output.push_str(")>>");
            }
        }
    }
}
