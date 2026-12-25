use crate::{diagnostic, write_stdout};
use ebo_analysis::Analysis;
use ebo_data::{DATA_PROFILE, Dataset, Format, RdfVersion};

pub fn target(name: &str, version: Option<&str>) -> Result<Format, String> {
    let version = match version {
        Some(_) if name == "ebo" => {
            return Err("--rdf-version requires a standard RDF format".into());
        }
        Some("1.1") => RdfVersion::V11,
        None | Some("1.2") => RdfVersion::V12,
        Some(other) => return Err(format!("unknown RDF version {other:?}")),
    };
    match name {
        "ebo" => Ok(Format::Ebo),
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
        warn_file(&text);
        return write_stdout(&text);
    }

    // Check both representations before sending any source bytes to stdout.
    let rebuilt = dataset.to_ebo();
    let reloaded = Dataset::parse(&rebuilt)
        .map_err(|d| format!("{path} [D005] generated Ebo failed to load ({})", d.message))?;
    if !dataset.is_isomorphic_to(&reloaded) || rebuilt != reloaded.to_ebo() {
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
pub fn extract(path: &str, analysis: &Analysis, format: Format) -> Result<bool, String> {
    let data = Dataset::extract_at(&analysis.parse, None, &analysis.resource)
        .map_err(|d| diagnostic(path, analysis, &d))?;
    let text = data
        .export(format)
        .map_err(|e| format!("{path} [D004] {e}"))?;
    warn_file(&text);
    if analysis.parse.root().children().any(|n| {
        !matches!(
            n.kind(),
            ebo_syntax::Kind::Namespace
                | ebo_syntax::Kind::VocabularyImport
                | ebo_syntax::Kind::Fact
                | ebo_syntax::Kind::NamedGraph
        )
    }) {
        eprintln!(
            "{path} · extracted static RDF only. Definitions and observations were excluded."
        );
    }
    write_stdout(&text)
}

pub(crate) fn warn_file(text: &str) {
    if text.contains("<file:///") {
        eprintln!(
            "warning [R010] exported file IRIs depend on this location and may reveal local paths. Set an explicit default or package base."
        )
    }
}
