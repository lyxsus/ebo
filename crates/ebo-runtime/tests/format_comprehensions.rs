use ebo_runtime::lang::format;
use ebo_syntax::{Entry, Kind, WalkEvent, parse};

fn checked(source: &str) -> String {
    let parsed = parse(source, Entry::Program);
    assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);

    let formatted = format(&parsed).unwrap();
    let reparsed = parse(&formatted, Entry::Program);
    assert!(
        reparsed.diagnostics.is_empty(),
        "{:?}",
        reparsed.diagnostics
    );
    assert_eq!(
        format(&reparsed).unwrap(),
        formatted,
        "not idempotent: {source}"
    );

    // Compare node boundaries as well as token spelling, including comments.
    let structure = |tree: &ebo_syntax::Parse| {
        tree.root()
            .preorder_with_tokens()
            .filter_map(|event| match event {
                WalkEvent::Enter(item) if item.kind() != Kind::Space => {
                    Some((true, item.kind(), item.as_token().map(|t| t.to_string())))
                }
                WalkEvent::Leave(item) if item.as_node().is_some() => {
                    Some((false, item.kind(), None))
                }
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        structure(&parsed),
        structure(&reparsed),
        "tree changed: {source}"
    );
    formatted
}

fn indent(output: &str, prefix: &str) -> usize {
    let line = output
        .lines()
        .find(|line| line.trim_start().starts_with(prefix))
        .unwrap_or_else(|| panic!("expected a line starting with {prefix:?} in\n{output}"));
    line.len() - line.trim_start_matches(' ').len()
}

#[test]
fn nested_generators_keep_order_guards_and_indexing() {
    let source = concat!(
        "pub select(matrix, rows, columns, limits) = [",
        "(row: matrix[i], value: matrix[i][j]) ",
        "for i in rows for j in columns[i] ",
        "if matrix[i][j] >= limits[i] & matrix[i][j] != 0]."
    );
    let output = checked(source);
    let depth = indent(&output, "for i in rows");
    assert!(depth > 0, "{output}");
    assert_eq!(indent(&output, "for j in columns[i]"), depth, "{output}");
    assert_eq!(indent(&output, "if matrix[i][j]"), depth, "{output}");
}

#[test]
fn nested_comprehension_keeps_explicit_grouping_and_depth_comments() {
    let source = concat!(
        "pub grouped(groups) = [[(y * 2) ",
        "for y in group # inner generator note\n",
        "if y > 0] for group in groups # outer generator note\n",
        "if group[0] > 0]."
    );
    let output = checked(source);
    let outer = indent(&output, "for group in groups # outer generator note");
    let inner = indent(&output, "for y in group # inner generator note");
    assert!(inner > outer && outer > 0, "{output}");
    assert_eq!(indent(&output, "if y > 0"), inner, "{output}");
    assert_eq!(indent(&output, "if group[0] > 0"), outer, "{output}");
}

#[test]
fn grouping_around_generator_expressions_survives_formatting() {
    let source = "pub pairs(xs, ys) = [((x + 1), (y * 2)) for x in xs for y in ys if (x + y) > 0].";
    let output = checked(source);
    assert!(output.contains("((x + 1), (y * 2))"), "{output}");
    assert!(output.contains("if (x + y) > 0"), "{output}");
}
