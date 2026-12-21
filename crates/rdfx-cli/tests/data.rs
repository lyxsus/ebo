use std::{
    io::Write,
    process::{Command, Output, Stdio},
};

const DATA: &[u8] = include_bytes!("../../../examples/data.rdfx");

fn stdin(args: &[&str], input: &[u8]) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_rdfx"))
        .args(args)
        .arg("-")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(input).unwrap();
    child.wait_with_output().unwrap()
}

fn success(output: Output) -> Vec<u8> {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.stderr.is_empty());
    output.stdout
}

#[test]
fn verify_and_replay_all_bytes_including_trivia() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/data.rdfx");
    let file = Command::new(env!("CARGO_BIN_EXE_rdfx"))
        .args(["roundtrip", path])
        .output()
        .unwrap();
    assert_eq!(success(file), DATA);
    assert_eq!(
        success(stdin(&["roundtrip", "--profile", "rdfx-data/0.2"], DATA)),
        DATA
    );
    for source in [
        DATA,
        b"",
        b"# empty\r",
        b"  :: = <urn:x:>.\r\n# spelling\nx { p - 01, -01; q \"\\u0041\"@EN }.\t# no newline",
        b"graph _:a {}.\r\ngraph _:a {}.\r\n",
    ] {
        assert_eq!(success(stdin(&["roundtrip"], source)), source);
    }
    let report = success(stdin(&["roundtrip", "--check"], DATA));
    assert_eq!(
        String::from_utf8(report).unwrap(),
        format!(
            "- OK [rdfx-data/0.2] ({} bytes, 27 triples, 2 named graphs, 1 empty, 6 blank nodes)\n",
            DATA.len()
        )
    );
}

#[test]
fn fresh_output_is_stable_formatted_and_free_of_source_labels() {
    let bytes = success(stdin(&["export"], DATA));
    assert_ne!(bytes, DATA);
    assert_eq!(
        bytes,
        success(stdin(&["export", "--format", "rdfx"], &bytes))
    );
    assert_eq!(
        bytes,
        success(stdin(&["fmt", "--start", "dataset"], &bytes))
    );
    assert!(success(stdin(&["fmt", "--check"], &bytes)).is_empty());
    let text = std::str::from_utf8(&bytes).unwrap();
    assert!(!text.contains("_:a"));
    assert!(text.contains("_:b0"));
    assert!(text.contains("graph <https://example.org/review/pending> {}."));
    assert!(text.contains("\"01\"^^<http://www.w3.org/2001/XMLSchema#integer>"));
    let trig = success(stdin(&["export", "--format", "trig"], DATA));
    assert_eq!(
        trig,
        success(stdin(&["export", "--format", "trig"], &bytes))
    );
}

#[test]
fn errors_never_emit_partial_data_or_run_a_program() {
    for (args, data, code) in [
        (
            &["roundtrip"][..],
            &b"read = import(\"https://invalid.example\")."[..],
            "[S001]",
        ),
        (
            &["export"][..],
            &b":: = <urn:x:>. a p b.\ngraph g { a q unknown::c. }."[..],
            "-:2:15 [R002]",
        ),
        (
            &["roundtrip"][..],
            &b":: = <urn:x:>. a p \"\\uDFFF\"."[..],
            "[D002]",
        ),
        (
            &["export", "--format", "nquads"][..],
            DATA,
            "empty named graphs",
        ),
        (
            &["export", "--format", "trig", "--rdf-version", "1.1"][..],
            DATA,
            "triple terms",
        ),
        (&["export", "--format", "turtle"][..], DATA, "[D004]"),
        (
            &["fmt", "--check"][..],
            &b"a:b."[..],
            "would be reformatted",
        ),
        (&["fmt"][..], &b"a p ."[..], "[S001]"),
    ] {
        let output = stdin(args, data);
        let errors = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{args:?} {errors}");
        assert!(output.stdout.is_empty(), "{args:?}");
        assert!(errors.contains(code), "{args:?} {errors}");
    }
}

#[test]
fn profiles_cannot_be_accidentally_switched() {
    for args in [
        &["export", "--format", "xml"][..],
        &["roundtrip", "--profile", "rdfx-data/0.3"][..],
        &["export", "--profile", "future"][..],
        &["export", "--rdf-version", "1.1"][..],
        &["export", "--format", "trig", "--rdf-version", "2"][..],
        &["roundtrip", "--start", "program"][..],
        &["export", "--start", "expression"][..],
        &["check", "--format", "trig"][..],
    ] {
        let output = stdin(args, b"");
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        assert!(output.stdout.is_empty());
        assert!(!output.stderr.is_empty());
    }
}

#[test]
fn deep_triple_terms_get_a_bounded_parse_and_long_lists_remain_iterative() {
    let nested = |n: usize| {
        format!(
            ":: = <urn:x:>. s p {}_:x{}. graph _:x {{}}.",
            "<<(_:x p ".repeat(n),
            ")>>".repeat(n)
        )
    };
    let report = success(stdin(&["roundtrip", "--check"], nested(90).as_bytes()));
    assert!(
        String::from_utf8(report)
            .unwrap()
            .contains("1 triple, 1 named graph, 1 empty, 1 blank node)")
    );
    let too_deep = stdin(&["roundtrip"], nested(500).as_bytes());
    assert_eq!(too_deep.status.code(), Some(1));
    assert!(too_deep.stdout.is_empty());
    assert!(String::from_utf8_lossy(&too_deep.stderr).contains("nesting limit"));
    let source = format!(":: = <urn:x:>. s p [{}a].", "a, ".repeat(4095));
    let report = success(stdin(&["roundtrip", "--check"], source.as_bytes()));
    assert!(
        String::from_utf8(report)
            .unwrap()
            .contains("8193 triples, 0 named graphs, 0 empty, 4096 blank nodes)")
    );
}
