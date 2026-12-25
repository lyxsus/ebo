use ebo_runtime::lang::format;
use ebo_syntax::{Entry, Kind, parse};

fn formatted(source: &str) -> String {
    let original = parse(source, Entry::Program);
    assert!(
        original.diagnostics.is_empty(),
        "{:?}",
        original.diagnostics
    );
    let result = format(&original).unwrap();
    let reparsed = parse(&result, Entry::Program);
    assert!(
        reparsed.diagnostics.is_empty(),
        "{:?}",
        reparsed.diagnostics
    );
    assert_eq!(
        format(&reparsed).unwrap(),
        result,
        "not idempotent: {source}"
    );
    let tokens = |program: &ebo_syntax::Parse| {
        program
            .root()
            .descendants_with_tokens()
            .filter(|token| token.as_token().is_some() && token.kind() != Kind::Space)
            .map(|token| token.to_string())
            .collect::<Vec<_>>()
    };
    assert_eq!(tokens(&original), tokens(&reparsed));
    result
}

fn within_width(text: &str) {
    assert!(
        text.lines().all(|line| line.chars().count() <= 120),
        "{text}"
    );
}

#[test]
fn long_boolean_guard_preserves_branch_order_and_stable_continuation() {
    let source = concat!(
        "pub admit(record) = when { ",
        "record::firstVerifiedObservation & record::secondVerifiedObservation & ",
        "record::thirdVerifiedObservation & record::fourthVerifiedObservation & ",
        "record::fifthVerifiedObservation | record::alternateVerifiedObservation: ",
        "record::result; otherwise: false; }."
    );
    let text = formatted(source);
    within_width(&text);
    assert!(
        text.contains("\n        &") || text.contains("\n        |"),
        "{text}"
    );
    assert!(text.contains("otherwise: false;"));
}

#[test]
fn long_call_prefix_expands_real_argument_group() {
    let name =
        "calculateIndependentlyVerifiedObservationWithAnExtremelyDescriptivePublicFunctionName";
    let source = format!("result = {name}(firstObservation, secondObservation, thirdObservation).");
    let text = formatted(&source);
    within_width(&text);
    assert!(text.contains(&format!("{name}(\n")), "{text}");
    assert!(text.contains("\n    firstObservation,\n"));
    assert!(text.contains("\n    secondObservation,\n"));
}

#[test]
fn long_comprehension_and_nested_call_do_not_change_generator_scope() {
    let source = concat!(
        "pub selected(rows, policy) = [",
        "(source: row::identifier, category: row::category) ",
        "for row in rows if row::verified & row::independentlyObserved & ",
        "row::eligibleUnderTheCurrentPolicy & row::matchesTheCanonicalSource & ",
        "row::isWithinTheRequestedBudget & has(policy::allowedCategories, row::category)]."
    );
    let text = formatted(source);
    within_width(&text);
    assert!(text.contains("for row in rows"));
    assert!(text.contains("if row::verified"));
    assert!(text.contains("has(policy::allowedCategories, row::category)"));
}

#[test]
fn preserve_guard_comments_and_crlf_without_splitting_literals() {
    let source = concat!(
        "pub valid(record) = when {\r\n",
        "    # source evidence must remain ordered\r\n",
        "    record::firstVerifiedObservation & record::secondVerifiedObservation & ",
        "record::thirdVerifiedObservation & record::fourthVerifiedObservation & ",
        "record::fifthVerifiedObservation: \"a#b & c | d\";\r\n",
        "    otherwise: \"no\";\r\n",
        "}."
    );
    let text = formatted(source);
    assert!(text.contains("# source evidence must remain ordered\r\n"));
    assert!(text.contains("\"a#b & c | d\""));
    assert!(!text.replace("\r\n", "").contains('\n'));
    within_width(&text);
}

#[test]
fn short_programs_do_not_gain_unnecessary_lines() {
    assert_eq!(
        formatted("f(a, b) = a & b.\ng(a, b) = f(a, b)."),
        "f(a, b) = a & b.\n\ng(a, b) = f(a, b).\n"
    );
    assert_eq!(
        formatted("f(v)=when{v>0:true;otherwise:false;}."),
        "f(v) = when {\n    v > 0: true;\n    otherwise: false;\n}.\n"
    );
}

#[test]
fn an_indivisible_expression_literal_remains_exact() {
    let literal = format!("\"{}\"", "word ".repeat(40));
    let source = format!("f() = {literal}.");
    let text = formatted(&source);
    assert!(text.contains(&literal));
    assert!(text.lines().any(|line| line.chars().count() > 120));
    assert!(!text.contains("\\\n"));
}
