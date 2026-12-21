use crate::{diagnostic, output};
use rdfx_analysis::Analysis;
use rdfx_runtime::observe;
use rdfx_syntax::Diagnostic;
use std::{
    fs,
    io::{self, Write},
    path::{Component, Path},
};

/// CLI policy for trusted local projects. The library has no default reader.
fn read_local(program: &Path, resource: &str) -> io::Result<Vec<u8>> {
    let path = Path::new(resource);
    let denied = || {
        io::Error::new(
            io::ErrorKind::PermissionDenied,
            "load requires a local file inside the program directory",
        )
    };
    if resource.is_empty()
        || resource.contains([':', '\\'])
        || path
            .components()
            .any(|c| !matches!(c, Component::CurDir | Component::Normal(_)))
    {
        return Err(denied());
    }
    let source = program.canonicalize()?;
    let root = source.parent().ok_or_else(denied)?;
    let target = root.join(path).canonicalize()?;
    if !target.starts_with(root) || !target.metadata()?.is_file() {
        return Err(denied());
    }
    fs::read(target)
}

pub fn execute(path: &str, analysis: &Analysis, json: bool) -> Result<bool, String> {
    let report = |d: &Diagnostic| diagnostic(path, analysis, d);
    let request = match analysis.prepare() {
        Ok(request) => request,
        Err(d) => {
            eprintln!("{}", report(d));
            return Ok(false);
        }
    };
    let result = match observe(request, |name| read_local(Path::new(path), name)) {
        Ok(result) => result,
        Err(d) if d.code == "E001" => return Err(report(&d)),
        Err(d) => {
            eprintln!("{}", report(&d));
            return Ok(false);
        }
    };

    let selected = request.selected();
    let proofs = result.explain(selected);
    let present = result
        .keys()
        .binary_search_by(|row| row.as_slice().cmp(selected))
        .is_ok();
    let explained = !proofs.is_empty();
    if present != explained || proofs.iter().any(|proof| !result.verify(selected, proof)) {
        return Err(report(&Diagnostic {
            code: "E005",
            range: request.why_range,
            message: "internal error replaying the requested evidence".into(),
        }));
    }
    if proofs.is_empty() {
        eprintln!(
            "{}",
            report(&Diagnostic {
                code: "E003",
                range: request.why_range,
                message: format!(
                    "no matching row for {} in this snapshot",
                    output::selection(request)
                ),
            })
        );
    }
    for issue in result.unproven() {
        let column = &request.pattern().columns()[issue.column];
        let hint = column.hint.as_ref().unwrap();
        eprintln!(
            "{}",
            report(&Diagnostic {
                code: "E004",
                range: hint.range,
                message: format!(
                    "row {} has no type evidence for {} as {} in this snapshot",
                    issue.row + 1,
                    result.keys()[issue.row][issue.column],
                    hint.value
                ),
            })
        );
    }
    let mut stdout = io::stdout().lock();
    let written = if json {
        output::json(&mut stdout, &result, &proofs)
    } else {
        output::human(&mut stdout, &result, &proofs)
    };
    written
        .and_then(|_| stdout.flush())
        .map_err(|e| e.to_string())?;
    Ok(result.unproven().is_empty())
}
