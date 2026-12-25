use ebo_runtime::lang::format;
use ebo_syntax::{Entry, Kind, normalize_string_continuations, parse};

fn string_spellings(source: &str, entry: Entry) -> Vec<String> {
    let parsed = parse(source, entry);
    assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
    assert_eq!(parsed.root().to_string(), source);
    parsed
        .root()
        .descendants_with_tokens()
        .filter_map(|item| item.into_token())
        .filter(|t| {
            matches!(
                t.kind(),
                Kind::StringLit | Kind::Localized | Kind::ByteLiteral
            )
        })
        .map(|t| normalize_string_continuations(t.text()).into_owned())
        .collect()
}
fn checked(source: &str, entry: Entry) -> String {
    let before = string_spellings(source, entry);
    let output = format(&parse(source, entry)).unwrap();
    assert_eq!(string_spellings(&output, entry), before);
    assert_eq!(format(&parse(&output, entry)).unwrap(), output);
    output
}

#[test]
fn explicit_continuation_removes_only_physical_break_and_indentation() {
    let source = "\"first \\\n    \\u0020second\\nthird\"";
    let expected = "\"first \\u0020second\\nthird\"";
    assert_eq!(normalize_string_continuations(source), expected);
    assert_eq!(string_spellings(source, Entry::Expression), [expected]);
    let crlf = source.replace('\n', "\r\n");
    assert_eq!(normalize_string_continuations(&crlf), expected);
    assert_eq!(string_spellings(&crlf, Entry::Expression), [expected]);
    let escaped = "\"escaped \\\\\\\n  slash\"";
    assert_eq!(
        normalize_string_continuations(escaped),
        "\"escaped \\\\slash\""
    );
    for invalid in [
        "\"bare\nnewline\"",
        "\"escaped slash \\\\\nnewline\"",
        "\"bad\\\rnewline\"",
    ] {
        assert!(
            !parse(invalid, Entry::Expression).diagnostics.is_empty(),
            "{invalid:?}"
        );
    }
}

#[test]
fn long_rdf_strings_wrap_without_splitting_escapes_unicode_or_suffixes() {
    let content = r#"пример 日本語 😀 quoted \"value\" slash \\ line\n \uD83D\uDE00  "#.repeat(6);
    let literal = format!("\"{content}\"");
    let source = format!("A {{ p {literal}@en; q {literal}^^xsd::string }}.\n");
    for entry in [Entry::Dataset, Entry::Program] {
        let output = checked(&source, entry);
        assert!(output.contains("\\\n"), "{output}");
        assert!(
            output.lines().all(|line| line.chars().count() <= 120),
            "{output}"
        );
        assert!(output.contains("\\uD83D\\uDE00"));
        assert!(output.contains("\"@en;"));
        assert!(output.contains("\"^^xsd::string"));
        let crlf = checked(&source.replace('\n', "\r\n"), entry);
        assert!(crlf.contains("\\\r\n"));
        assert!(crlf.lines().all(|line| line.chars().count() <= 120));
    }
}

#[test]
fn imports_namespace_iri_and_program_strings_not_auto_wrapped() {
    let path = format!("\"{}\"", "path".repeat(40));
    let source = format!("import {{ value }} from {path}. result = {path}.");
    assert!(checked(&source, Entry::Program).contains(&path));
    let iri = format!("<urn:example:{}>", "x".repeat(140));
    let source = format!("A p {iri}.\n");
    assert!(checked(&source, Entry::Dataset).contains(&iri));
    let namespace = format!("\"urn:{}:\"", "x".repeat(140));
    let source = format!("namespace {namespace}. A p B.");
    assert!(checked(&source, Entry::Dataset).contains(&namespace));
    let byte_literal = format!("hex\"{}\"", "ab".repeat(80));
    assert!(
        checked(&format!("pub result = {byte_literal}."), Entry::Program).contains(&byte_literal)
    );
}
