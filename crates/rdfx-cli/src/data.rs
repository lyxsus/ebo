use crate::{diagnostic, write_stdout};
use rdfx_analysis::Analysis;
use rdfx_data::{DATA_PROFILE, Dataset, Format, RdfVersion};

pub fn target(name: &str, version: Option<&str>) -> Result<Format, String> {
    let version = match version {
        Some(_) if name == "rdfx" => {
            return Err("--rdf-version requires a standard RDF format".into());
        }
        Some("1.1") => RdfVersion::V11,
        None | Some("1.2") => RdfVersion::V12,
        Some(other) => return Err(format!("unknown RDF version {other:?}")),
    };
    match name {
        "rdfx" => Ok(Format::Rdfx),
        "trig" => Ok(Format::TriG(version)),
        "nquads" => Ok(Format::NQuads(version)),
        "turtle" => Ok(Format::Turtle(version)),
        "ntriples" => Ok(Format::NTriples(version)),
        _ => Err(format!("unknown format {name:?}")),
    }
}

pub fn execute(
    path: &str,
    analysis: &Analysis,
    format: Option<Format>,
    check: bool,
) -> Result<bool, String> {
    let dataset = match analysis.dataset() {
        Ok(dataset) => dataset,
        Err(d) => {
            eprintln!("{}", diagnostic(path, analysis, d));
            return Ok(false);
        }
    };
    if let Some(format) = format {
        let text = match dataset.export(format) {
            Ok(text) => text,
            Err(e) => {
                eprintln!("{path} [D004] {e}");
                return Ok(false);
            }
        };
        return write_stdout(&text);
    }

    // Check both representations before sending any source bytes to stdout.
    let rebuilt = dataset.to_rdfx();
    let reloaded = Dataset::parse(&rebuilt).map_err(|d| {
        format!(
            "{path} [D005] generated RDFx failed to load ({})",
            d.message
        )
    })?;
    if !dataset.is_isomorphic_to(&reloaded) || rebuilt != reloaded.to_rdfx() {
        return Err(format!(
            "{path} [D005] regenerated dataset changed on reload"
        ));
    }
    let original = analysis.parse.root().to_string();
    if original != analysis.source() {
        return Err(format!("{path} [D005] source bytes changed on replay"));
    }
    if check {
        let count = |n: usize, unit: &str| format!("{n} {unit}{}", if n == 1 { "" } else { "s" });
        return write_stdout(&format!(
            "{path} OK [{DATA_PROFILE}] ({}, {}, {}, {} empty, {})\n",
            count(original.len(), "byte"),
            count(dataset.triple_count(), "triple"),
            count(dataset.named_graphs().len(), "named graph"),
            dataset
                .named_graphs()
                .filter(|(_, g)| g.triples().len() == 0)
                .count(),
            count(dataset.blank_count(), "blank node"),
        ));
    }
    write_stdout(&original)
}
