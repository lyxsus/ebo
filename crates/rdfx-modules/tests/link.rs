use rdfx_modules::{Program, Source};
use std::collections::BTreeSet;

fn link(files: &[&str]) -> rdfx_modules::Result<Program> {
    Program::link(Source::new("0", files[0]), |_, path| {
        let i = path.parse::<usize>().map_err(|_| "missing")?;
        Ok(Source::new(path, *files.get(i).ok_or("missing")?))
    })
}

#[test]
fn all_three_module_cases_match_transitive_reachability() {
    let mut counts = [0; 3];
    let mut cyclic = [0; 3];
    let edges = [(0, 1), (0, 2), (1, 0), (1, 2), (2, 0), (2, 1)];
    for mask in 0..64 {
        let mut reach = [[false; 3]; 3];
        let mut base = [String::new(), String::new(), String::new()];
        for (i, row) in reach.iter_mut().enumerate() {
            row[i] = true;
        }
        for (k, (i, j)) in edges.iter().copied().enumerate() {
            if mask & (1 << k) != 0 {
                base[i] += &format!("m{j} = import(\"{j}\"). reexport(m{j}, \"X\"). ");
                reach[i][j] = true;
            }
        }
        for k in 0..3 {
            for i in 0..3 {
                for j in 0..3 {
                    reach[i][j] |= reach[i][k] && reach[k][j];
                }
            }
        }
        for n in 0..27 {
            let mut files = base.clone();
            let terms = [n % 3, n / 3 % 3, n / 9];
            for (file, value) in files.iter_mut().zip(terms) {
                if value > 0 {
                    *file += &format!("X = <urn:x:{value}>.");
                }
            }
            let p = link(&files.each_ref().map(|f| f.as_str())).unwrap();
            for (module, m) in p.modules().iter().enumerate() {
                let i = m.source.location.parse::<usize>().unwrap();
                let expected: BTreeSet<_> = (0..3)
                    .filter(|&j| reach[i][j] && terms[j] > 0)
                    .map(|j| format!("urn:x:{}", terms[j]))
                    .collect();
                let candidates = p.candidates(module, "X");
                let actual: BTreeSet<_> = candidates
                    .iter()
                    .map(|c| c.iri.as_ref().unwrap().as_str().to_owned())
                    .collect();
                assert_eq!(expected, actual, "{files:?} starting at {i}");
                assert_eq!(candidates.len(), expected.len());
                if i == 0 {
                    counts[actual.len()] += 1;
                    if reach.iter().flatten().all(|x| *x) {
                        cyclic[actual.len()] += 1;
                    }
                }
            }
        }
    }
    assert_eq!(counts, [224, 1024, 480]);
    assert_eq!(cyclic, [18, 252, 216]);
}

#[test]
fn alias_cycles_can_coexist_with_grounded_and_strict_exports() {
    let a = include_str!("../../../examples/names/cycle-a.rdfx").replace("./cycle-b.rdfx", "1");
    let b = include_str!("../../../examples/names/cycle-b.rdfx").replace("./cycle-a.rdfx", "0");
    let p = link(&[&a, &b]).unwrap();
    assert_eq!(p.modules().len(), 2);
    assert_eq!(
        p.candidates(0, "Researcher")[0]
            .iri
            .as_ref()
            .unwrap()
            .as_str(),
        "https://example.org/people/Researcher"
    );
    assert!(p.candidates(0, "openAlias").is_empty());
    assert_eq!(p.candidates(0, "strict").len(), 1);
}

#[test]
fn all_import_forms_share_one_source_and_do_not_invoke_queries() {
    let p = link(&[
        r#"x = import("1"). import "1" as y. import {A} from "1". v = x::A."#,
        r#"A = <urn:a>. why(load("./absent"))."#,
    ])
    .unwrap();
    assert_eq!(p.modules().len(), 2);
    for name in ["A", "v"] {
        assert_eq!(
            p.candidates(0, name)[0].iri.as_ref().unwrap().as_str(),
            "urn:a"
        );
    }
    for name in ["x", "y"] {
        assert_eq!(p.static_module(p.module(0).locals[name]), Some(1));
    }
}

#[test]
fn missing_static_member_points_to_use_and_export_source() {
    let err = link(&[r#"m = import("1"). r = m::absent."#, "A = <urn:a>."])
        .err()
        .unwrap();
    assert_eq!(err.code, "M003");
    assert!(err.site.starts_with("0:"));
    assert!(err.notes[0].contains("1:1:1"));
    assert!(link(&[r#"m = import("1"). f(m) = m::absent."#, "A = <urn:a>."]).is_ok());
    assert_eq!(link(&["x = import(file)."]).err().unwrap().code, "M001");
}

#[test]
fn source_identity_is_independent_of_content_and_cannot_drift() {
    let p = link(&[r#"a = import("1"). b = import("2")."#, "x = 1.", "x = 1."]).unwrap();
    assert_eq!(p.modules().len(), 3);
    assert_eq!(p.module(1).digest, p.module(2).digest);
    let err = Program::link(Source::new("m", "x = import(\"other\")."), |_, _| {
        Ok(Source::new("m", "x = 2."))
    })
    .err()
    .unwrap();
    assert_eq!(err.code, "M001");
    assert!(err.message.contains("content changed"));
}
