use ebo_modules::{Program, Source};
use ebo_runtime as _;
use std::collections::BTreeSet;

fn link(files: &[&str]) -> ebo_modules::Result<Program> {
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
    let a =
        include_str!("../../../conformance/data/legacy/cycle-a.ebo").replace("./cycle-b.ebo", "1");
    let b =
        include_str!("../../../conformance/data/legacy/cycle-b.ebo").replace("./cycle-a.ebo", "0");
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
#[test]
fn inherited_visibility_is_independent_of_diamond_order_and_editor_buffers() {
    // Module 3 has no edition or public modifiers. A legacy import sees
    // implicit exports only when no explicit consumer shares that instance.
    for imports in [
        r#"a = import("1"). b = import("2")."#,
        r#"b = import("2"). a = import("1")."#,
    ] {
        let entry = format!("{imports} result = b::api::hidden.");
        let files = [
            entry.as_str(),
            r#"lib = import("3")."#,
            r#"pub api = import("3")."#,
            "hidden = 23.",
        ];
        let error = link(&files).err().unwrap();
        assert_eq!(error.code, "M003");
        assert!(error.message.contains("hidden"));
        let err = Program::link_with_clients(
            Source::new("0", &entry),
            [Source::new("3", files[3])],
            |_, path| Ok(Source::new(path, files[path.parse::<usize>().unwrap()])),
        )
        .err()
        .unwrap();
        assert_eq!(err.code, "M003");

        let p = Program::link(Source::new("0", &entry), |_, path| {
            let s = Source::new(path, files[path.parse::<usize>().unwrap()]);
            Ok(if path == "3" {
                s.with_profile(ebo_modules::Profile::Legacy)
            } else {
                s
            })
        })
        .unwrap();
        assert_eq!(p.modules().len(), 4);
    }

    // The explicit route reaches 2 after its edge to 3 has been read.
    let graph = link(&[
        r#"a = import("1"). b = import("4")."#,
        r#"m = import("2")."#,
        r#"m = import("3")."#,
        r#"m = import("2"). helper = 9."#,
        r#"m = import("5")."#,
        r#"pub api = import("2")."#,
    ])
    .unwrap();
    for name in ["2", "3"] {
        let m = graph
            .modules()
            .iter()
            .find(|m| m.source.location == name)
            .unwrap();
        assert!(m.explicit());
        assert_eq!(m.exports().count(), 0);
    }
}
#[test]
fn references_choose_the_nearest_parameter_or_block_declaration() {
    let source = "f(read) = { before = read. nested = { read = 7. read }. after = read. nested }.";
    let graph = link(&[source]).unwrap();
    let refs = graph.usages();
    let names: Vec<_> = source.match_indices("read").map(|(i, _)| i).collect();
    for (index, binding) in [(1, 0), (3, 2), (4, 0)] {
        let usage = refs
            .iter()
            .find(|r| usize::from(r.site.range.start()) == names[index])
            .unwrap();
        assert_eq!(usage.definitions.len(), 1, "{usage:?}");
        assert_eq!(
            usize::from(usage.definitions[0].range.start()),
            names[binding]
        );
    }
}

#[test]
fn comments_become_facts() {
    let text = "# Prices in cents.\n\n# Add up a cart.\n#\n#     total([1])\n#       nested\npub total(xs) = xs.\nhidden(x) = x.\n";
    let program = Program::link(Source::new("/shop/prices.ebo", text), |_, path| {
        Err::<Source, _>(format!("unexpected {path}"))
    })
    .unwrap();
    assert_eq!(program.module_documentation(0), "Prices in cents.");
    let facts = program.facts(0);
    let data = ebo_data::Dataset::parse(&facts).unwrap();
    assert_eq!(data.triple_count(), 9);
    assert!(facts.contains(r#""Add up a cart.\n\n    total([1])\n      nested""#));
    assert!(!facts.contains("hidden") && !facts.contains("/shop"));
}

#[test]
fn a_program_describes_its_calls_and_host_requests() {
    let main = "m1 = import(\"1\"). { load } = std::rdf. { replace } = std::text.\n\
        read(p) = load(p).\n\
        tidy(replace) = replace(\"a\").\n\
        both(p) = { read(x) = replace(x, \"a\", \"b\"). m1::pass(read, read(p)) }.\n\
        outer(p) = read(p).\n\
        tools = (get: read).\n\
        picked(name, p) = tools::(name)(p).\n\
        given(tools, p) = tools::(p).\n";
    let program = link(&[main, "pub pass(f, x) = f(x)."]).unwrap();
    let facts = program.reflect(&program.files());
    ebo_data::Dataset::parse(&facts).unwrap();
    let expand = |s: &str| match s.split_at(2) {
        ("m0", rest) => format!("urn:ebo:module:{}{rest}", program.module(0).digest),
        ("m1", rest) => format!("urn:ebo:module:{}{rest}", program.module(1).digest),
        _ => format!("urn:ebo:std:{s}"),
    };
    let has = |s: &str, p: &str, o: &str| {
        facts.contains(&format!(
            "<{}> <urn:ebo:doc:{p}> <{}>.",
            expand(s),
            expand(o)
        ))
    };
    assert!(has("m0", "imports", "m1"));
    assert!(has("m0#read", "calls", "rdf#load"));
    assert!(has("m0#outer", "calls", "m0#read"));
    assert!(has("m0#outer", "requests", "rdf#load"));
    assert!(has("m0#both", "calls", "text#replace"));
    assert!(has("m0#both", "calls", "m1#pass"));
    assert!(has("m0#picked", "uses", "m0#tools"));
    assert!(!has("m0#picked", "calls", "m0#tools"));
    assert!(has("m0#picked", "requests", "rdf#load"));
    assert!(!has("m0#given", "uses", "m0#tools"));
    // A parameter and a local function hide the outer names.
    assert!(!has("m0#tidy", "uses", "text#replace"));
    assert!(!has("m0#both", "uses", "m0#read"));
}

#[test]
fn version_requirements() {
    for (requirement, yes, no) in [
        ("1.2.3", "1.2.3", "1.2.4"),
        ("=2.4.5", "2.4.5", "2.4.6"),
        ("^2", "2.9.0", "3.0.0"),
        ("^0.2.3", "0.2.8", "0.3.0"),
        ("^0.0.3", "0.0.3", "0.0.4"),
        ("~1.2", "1.2.9", "1.3.0"),
        (">=1.2.3 <2", "1.9.0", "2.0.0"),
        (">= 0.5, <= 0.7.1", "0.7.1", "0.7.2"),
        ("2.*", "2.2.1", "2.3.0-alpha.1"),
        ("*", "0.0.1", "1.0.0-rc.1"),
        ("^1.0.0-alpha.1", "1.0.0-alpha.2", "1.0.1-alpha.2"),
    ] {
        let admits = |v| ebo_modules::package::admits(requirement, v).unwrap();
        assert!(admits(yes), "{requirement} missed {yes}");
        assert!(!admits(no), "{requirement} admitted {no}");
    }
}
