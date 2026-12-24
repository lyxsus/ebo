use crate::{diagnostic, host::Host, output};
use ebo_analysis::Analysis;
use ebo_runtime::observe;
use ebo_syntax::Diagnostic;
use std::{
    fs,
    io::{self, Write},
};

pub fn execute(path: &str, analysis: &Analysis, json: bool, strict: bool) -> Result<bool, String> {
    let report = |d: &Diagnostic| diagnostic(path, analysis, d);
    let request = match analysis.prepare() {
        Ok(request) => request,
        Err(d) => {
            eprintln!("{}", report(d));
            return Ok(false);
        }
    };
    let (host, entry) = Host::open(path, analysis.source(), false)?;
    let result = match observe(request, |name| {
        let local=host.local_path(&entry.location,name).map_err(|s|io::Error::other(
            format!("load requires a local file inside the program directory or declared project root ({s})")
        ))?;
        fs::read(local)
    }) {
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
                    output::selection(request)?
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
    if strict && !result.unproven().is_empty() {
        return Ok(false);
    }
    let mut stdout = io::stdout().lock();
    let written = if json {
        output::json(&mut stdout, &result, &proofs)
    } else {
        stdout.write_all(output::human(&result, &proofs)?.as_bytes())
    };
    written
        .and_then(|_| stdout.flush())
        .map_err(|e| e.to_string())?;
    Ok(result.unproven().is_empty())
}
