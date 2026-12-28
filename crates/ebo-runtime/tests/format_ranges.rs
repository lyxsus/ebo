use ebo_runtime::lang::format;
use ebo_syntax::{Entry, TextRange, TextSize, parse};

#[path = "../src/lang/format_range.rs"]
mod format_range;
use format_range::format_declaration;

fn range(start: usize, end: usize) -> TextRange {
    TextRange::new(
        TextSize::try_from(start).unwrap(),
        TextSize::try_from(end).unwrap(),
    )
}

fn check_edit(prefix: &str, original: &str, suffix: &str, entry: Entry) -> String {
    let source = format!("{prefix}{original}{suffix}");
    let selected = range(prefix.len(), prefix.len() + original.len());
    let edit = format_declaration(&source, entry, selected)
        .unwrap()
        .unwrap();
    assert_eq!(edit.range, selected);

    let mut edited = source.clone();
    edited.replace_range(
        usize::from(edit.range.start())..usize::from(edit.range.end()),
        &edit.replacement,
    );
    assert_eq!(edited, format!("{prefix}{}{suffix}", edit.replacement));
    assert!(parse(&edited, entry).diagnostics.is_empty());
    let updated = range(prefix.len(), prefix.len() + edit.replacement.len());
    assert_eq!(format_declaration(&edited, entry, updated).unwrap(), None);
    edit.replacement
}

#[test]
fn edits_one_declaration_with_crlf_and_attached_comments() {
    let actual = check_edit(
        "left=1.\r\n# café\r\n",
        "pub selected(x)=if{x>0=>x;else=>0}.",
        " # trailing\r\nright=2.\r\n",
        Entry::Program,
    );
    assert!(actual.starts_with("pub selected(x) = if {\r\n"), "{actual}");
    assert!(actual.ends_with("\r\n}."), "{actual}");
    assert!(!actual.replace("\r\n", "").contains('\n'));
}

#[test]
fn refuses_partial_cross_declaration_and_invalid_utf8_ranges() {
    let source = "# é\na=1. b=2.";
    let start = source.find("a=").unwrap();
    let middle = source.find('é').unwrap() + 1;
    for selection in [
        range(start, start),
        range(start + 1, start + 4),
        range(start, start + 3),
        range(start, source.len()),
        range(0, start),
        range(middle, start + 4),
        range(start, source.len() + 1),
    ] {
        assert_eq!(
            format_declaration(source, Entry::Program, selection).unwrap(),
            None,
            "{selection:?}"
        );
    }
}

#[test]
fn returns_first_diagnostic_even_when_selected_declaration_is_valid() {
    let source = "a=1. broken(.";
    let parsed = parse(source, Entry::Program);
    assert_eq!(
        format_declaration(source, Entry::Program, range(0, 4)).unwrap_err(),
        parsed.diagnostics[0]
    );
}

#[test]
fn allows_over_width_only_where_fixture_contains_an_indivisible_token() {
    let iri = format!("<urn:example:{}>", "x".repeat(140));
    let encoded = format!("hex\"{}\"", "a5".repeat(90));
    for (entry, prefix, original, token) in [
        (Entry::Dataset, "X p Y.\n", format!("A  p  {iri}."), iri),
        (
            Entry::Program,
            "left=1.\n",
            format!("pub result={encoded}."),
            encoded,
        ),
    ] {
        let output = check_edit(prefix, &original, "\n# after\n", entry);
        assert!(token.chars().count() > 120);
        assert!(output.lines().any(|line| line.chars().count() > 120));
        for line in output.lines().filter(|line| line.chars().count() > 120) {
            assert!(line.contains(&token), "{line}");
        }
    }
}
