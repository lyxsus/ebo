use crate::Dataset;
use oxrdf::{BlankNodeRef, GraphName, NamedOrBlankNodeRef, TermRef, TripleRef};
use std::{
    collections::HashMap,
    fmt::{self, Write},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RdfVersion {
    V11,
    V12,
}

/// Select a target explicitly. Ebo uses the current data grammar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Ebo,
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
            Self::NamedGraphs => "this format would discard named graphs. Use Ebo or TriG",
            Self::EmptyNamedGraphs => "N-Quads would discard empty named graphs. Use Ebo or TriG",
            Self::TripleTerms => "RDF 1.1 cannot represent triple terms. Use RDF 1.2 or Ebo",
            Self::DirectionalLiterals => {
                "RDF 1.1 cannot represent language direction. Use RDF 1.2 or Ebo"
            }
        })
    }
}

impl std::error::Error for ExportError {}

impl Dataset {
    /// Regenerate Ebo from graph membership alone. No access to source text,
    /// occurrence ranges, input labels or vocabulary declarations is needed.
    pub fn to_ebo(&self) -> String {
        Writer::default().dataset(self, Format::Ebo)
    }

    /// Check the target before writing. Never flatten graphs, drop empty
    /// graphs, assert quotes or coerce RDF 1.2 values into RDF 1.1.
    pub fn export(&self, format: Format) -> Result<String, ExportError> {
        let version = match format {
            Format::Ebo => return Ok(self.to_ebo()),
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
                match t.object {
                    TermRef::Triple(_) => return Err(ExportError::TripleTerms),
                    TermRef::Literal(l) if l.direction().is_some() => {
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
    labels: HashMap<BlankNodeRef<'a>, usize>,
    output: String,
}

impl<'a> Writer<'a> {
    fn dataset(mut self, dataset: &'a Dataset, format: Format) -> String {
        let mut after_block = false;
        for (name, graph) in dataset.graphs() {
            let block = !name.is_default_graph() && matches!(format, Format::Ebo | Format::TriG(_));
            // `ebo fmt` leaves one empty line around a graph block.
            if format == Format::Ebo && !self.output.is_empty() && (block || after_block) {
                self.output.push('\n');
            }
            after_block = block;
            if block {
                self.output.push_str(if format == Format::Ebo {
                    "graph "
                } else {
                    "GRAPH "
                });
                self.name(name);
                if graph.triples().len() == 0 {
                    self.output.push_str(if format == Format::Ebo {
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
                self.output
                    .push_str(if format == Format::Ebo { ".\n" } else { " .\n" });
            }
            if block {
                self.output
                    .push_str(if format == Format::Ebo { "}.\n" } else { "}\n" });
            }
        }
        self.output
    }

    fn name(&mut self, name: &'a GraphName) {
        match name {
            GraphName::NamedNode(iri) => write!(self.output, "{iri}").unwrap(),
            GraphName::BlankNode(blank) => self.blank(blank.as_ref()),
            GraphName::DefaultGraph => unreachable!("only named graphs have labels"),
        }
    }

    fn blank(&mut self, blank: BlankNodeRef<'a>) {
        let next = self.labels.len();
        let id = self.labels.entry(blank).or_insert(next);
        write!(self.output, "_:b{id}").unwrap();
    }

    fn triple(&mut self, triple: TripleRef<'a>) {
        match triple.subject {
            NamedOrBlankNodeRef::NamedNode(iri) => write!(self.output, "{iri}").unwrap(),
            NamedOrBlankNodeRef::BlankNode(blank) => self.blank(blank),
        }
        write!(self.output, " {} ", triple.predicate).unwrap();
        match triple.object {
            TermRef::NamedNode(iri) => write!(self.output, "{iri}").unwrap(),
            TermRef::BlankNode(blank) => self.blank(blank),
            TermRef::Literal(literal) => write!(self.output, "{literal}").unwrap(),
            TermRef::Triple(quoted) => {
                self.output.push_str("<<(");
                self.triple(quoted.into());
                self.output.push_str(")>>");
            }
        }
    }
}
