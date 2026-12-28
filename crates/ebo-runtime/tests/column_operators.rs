#[path = "../../../integration/column-algebra/check.rs"]
mod check;

#[test]
fn typed_names_match_combine_cell_by_cell() {
    let rows = check::run(
        r#"
        columns = std::columns.
        a = columns::series(4).
        result = [
            columns::add(1,a), columns::combine("+",1,a),
            columns::ge(a,2), columns::combine(">=",a,2),
            columns::lt(a,2), columns::combine("<",a,2)
        ]."#,
    );
    assert_eq!(rows.len(), 6);
    for (pair, expected) in rows
        .chunks_exact(2)
        .zip([[1, 2, 3, 4], [0, 0, 1, 1], [1, 1, 0, 0]])
    {
        assert_eq!(pair[0], pair[1]);
        assert_eq!(pair[0], expected);
    }
}

#[test]
fn both_add_declarations_survive_opening_rdf_and_columns() {
    use ebo_modules::standard::{Native, home, resolve};
    for (namespace, identity) in [("std::rdf", "add"), ("std::columns", "columns::add")] {
        assert_eq!(home(identity), Some(namespace));
        assert_eq!(
            resolve(namespace, "add"),
            Some(Native::Declaration(Box::new(identity.into())))
        );
    }
    let program = r#"
        rdf = std::rdf.
        columns = std::columns.
        :: = <urn:column-test:>.
        before = rdf::snapshot(graph {}, incremental: true).
        after = rdf::add(before, graph { item price 7. }).
        result = [columns::series(count(rdf::triples(before))),
                  columns::series(count(rdf::triples(after))),
                  columns::add(columns::series(3), 7)]."#;
    for imports in [
        "...std::rdf::prelude. ...std::columns.",
        "...std::columns. ...std::rdf::prelude.",
    ] {
        assert_eq!(
            check::run(&format!("{imports}\n{program}")),
            [vec![], vec![0], vec![7, 8, 9]]
        );
    }
}

#[test]
fn typed_and_reference_integer_overflow_are_reported() {
    for expression in ["columns::add(x,1)", r#"columns::combine("+",x,1)"#] {
        check::reject(
            &format!(
                "columns = std::columns. x = columns::repeated(9223372036854775807,1). result = {expression}."
            ),
            "integer column overflow",
        );
    }
}
