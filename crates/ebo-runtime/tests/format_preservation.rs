use ebo_runtime::lang::format;
use ebo_syntax::{Entry, Kind, parse};

fn formatted(source: &str, entry: Entry) -> String {
    let parsed = parse(source, entry);
    assert!(
        parsed.diagnostics.is_empty(),
        "{source:?}: {:?}",
        parsed.diagnostics
    );
    assert_eq!(parsed.root().to_string(), source);

    let output = format(&parsed)
        .unwrap_or_else(|diagnostic| panic!("format failed for {source:?}: {diagnostic:?}"));
    let reparsed = parse(&output, entry);
    assert!(
        reparsed.diagnostics.is_empty(),
        "formatted output did not parse: {output:?}: {:?}",
        reparsed.diagnostics
    );
    assert_eq!(format(&reparsed).unwrap(), output, "{source:?}");
    output
}

fn token_spellings(source: &str, entry: Entry, kinds: &[Kind]) -> Vec<String> {
    parse(source, entry)
        .root()
        .descendants_with_tokens()
        .filter_map(|item| item.into_token())
        .filter(|token| kinds.contains(&token.kind()))
        .map(|token| token.to_string())
        .collect()
}

#[test]
fn comment_attachment_survives_and_a_relocated_control_stays_relocated() {
    let attached = "a p b. # note\nc p d.";
    let moved = "a p b.\n# note\nc p d.";
    let output = formatted(attached, Entry::Dataset);
    let moved_output = formatted(moved, Entry::Dataset);

    assert!(output.contains("a p b. # note\n"), "{output}");
    assert!(moved_output.contains("\n# note\nc p d."), "{moved_output}");
    assert_ne!(
        output, moved_output,
        "the comment relocation control must differ"
    );
}

#[test]
fn grouping_delimiters_survive_and_a_regrouped_control_is_distinct() {
    let grouped = "(a + b) * c";
    let regrouped = "a + (b * c)";
    let output = formatted(grouped, Entry::Expression);
    let regrouped_output = formatted(regrouped, Entry::Expression);

    assert!(output.contains("(a + b) * c"), "{output}");
    assert!(
        regrouped_output.contains("a + (b * c)"),
        "{regrouped_output}"
    );
    assert_ne!(output, regrouped_output, "the grouping control must differ");
}

#[test]
fn literal_lexemes_are_retained_and_a_changed_lexeme_is_observable() {
    let padded = "a p \"0007\".";
    let canonicalized = "a p \"7\".";
    let output = formatted(padded, Entry::Dataset);
    let changed_output = formatted(canonicalized, Entry::Dataset);

    assert!(output.contains("\"0007\""), "{output}");
    assert!(changed_output.contains("\"7\""), "{changed_output}");
    assert_ne!(output, changed_output, "the literal control must differ");
}

#[test]
fn language_tags_and_datatype_iris_keep_their_exact_spellings() {
    let source =
        r#"a { label "colour"@en-GB; count "0007"^^<http://www.w3.org/2001/XMLSchema#integer> }."#;
    let output = formatted(source, Entry::Dataset);
    for (original, replacement) in [("@en-GB", "@en-US"), ("#integer>", "#decimal>")] {
        let changed = source.replace(original, replacement);
        let changed_output = formatted(&changed, Entry::Dataset);
        assert!(output.contains(original), "{output}");
        assert!(changed_output.contains(replacement), "{changed_output}");
        assert_eq!(output.replace(original, replacement), changed_output);
    }
}

#[test]
fn escape_sequences_are_preserved_and_a_different_escape_is_observable() {
    let unicode_escape = r#"a p "line\n\u0041"."#;
    let alternate_escape = r#"a p "line\n\u0042"."#;
    let output = formatted(unicode_escape, Entry::Dataset);
    let changed_output = formatted(alternate_escape, Entry::Dataset);

    assert!(output.contains(r#""line\n\u0041""#), "{output}");
    assert!(
        changed_output.contains(r#""line\n\u0042""#),
        "{changed_output}"
    );
    assert_ne!(output, changed_output, "the escape control must differ");
}

#[test]
fn blank_node_labels_survive_and_a_renamed_control_is_observable() {
    let source = "_:room p _:room.";
    let changed = "_:space p _:space.";
    let output = formatted(source, Entry::Dataset);
    let changed_output = formatted(changed, Entry::Dataset);

    assert!(output.contains("_:room p _:room."), "{output}");
    assert!(
        changed_output.contains("_:space p _:space."),
        "{changed_output}"
    );
    assert_ne!(
        output, changed_output,
        "the blank-label control must differ"
    );
}

#[test]
fn equivalent_hex_case_and_changed_bytes_remain_distinct() {
    let encode = |digits| format!("pub result=hex\"{digits}\".");
    let decode = |digits: &str| {
        [
            u8::from_str_radix(&digits[..2], 16).unwrap(),
            u8::from_str_radix(&digits[2..], 16).unwrap(),
        ]
    };
    assert_eq!(decode("00ff"), decode("00FF"));
    assert_ne!(decode("00ff"), decode("01ff"));

    for digits in ["00ff", "00FF", "01ff"] {
        let output = formatted(&encode(digits), Entry::Program);
        let spelling = format!("hex\"{digits}\"");
        assert_eq!(
            token_spellings(&output, Entry::Program, &[Kind::ByteLiteral]),
            [spelling]
        );
    }
}

#[test]
fn delimiter_and_successive_comments_keep_their_attachment_with_crlf() {
    let attached = "x=[1, # item\r\n# next\r\n2] # list\r\n.";
    let moved = "x=[1,\r\n# item\r\n# next\r\n2\r\n# list\r\n].";
    let output = formatted(attached, Entry::Program);
    let control = formatted(moved, Entry::Program);

    assert!(output.contains("1, # item\r\n"), "{output:?}");
    assert!(output.contains("] # list\r\n"), "{output:?}");
    assert!(control.contains("1,\r\n"), "{control:?}");
    assert!(control.contains("2\r\n"), "{control:?}");
    for text in [&output, &control] {
        assert!(!text.replace("\r\n", "").contains('\n'), "{text:?}");
        let comments: Vec<_> = text
            .lines()
            .filter_map(|line| line.split_once('#').map(|(_, comment)| comment))
            .collect();
        assert_eq!(comments, [" item", " next", " list"]);
    }
    assert!(control.lines().any(|line| line.trim() == "# list"));
}

#[test]
fn rdf_quoted_triple_preserves_escaped_localized_text() {
    let source = r#"a p <<(b q "caf\u00e9"@fr)>>."#;
    let changed = r#"a p <<(b q "café"@fr)>>."#;
    let output = formatted(source, Entry::Dataset);
    let control = formatted(changed, Entry::Dataset);

    assert!(output.contains(r#"<<(b q "caf\u00e9"@fr)>>"#), "{output}");
    assert!(control.contains(r#"<<(b q "café"@fr)>>"#), "{control}");
    assert_eq!(output.replace(r"caf\u00e9", "café"), control);
}

#[test]
fn physical_continuation_keeps_the_escape_spelling() {
    let joined = r#"a p "caf\u00e9"@fr."#;
    let continued = [r#"a p "caf\"#, r#"    \u00e9"@fr."#].join("\n");
    let damaged = r#"a p "café"@fr."#;

    let output = formatted(joined, Entry::Dataset);
    assert_eq!(formatted(&continued, Entry::Dataset), output);
    assert_eq!(
        output.replace(r"\u00e9", "é"),
        formatted(damaged, Entry::Dataset)
    );
    assert!(output.contains(r#""caf\u00e9"@fr"#), "{output}");
}
