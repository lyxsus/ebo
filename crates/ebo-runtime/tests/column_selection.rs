#[path = "../../../integration/column-algebra/check.rs"]
mod check;

#[test]
fn selection_preserves_order_and_restore_uses_explicit_map() {
    let rows = check::run(
        r#"
        columns = std::columns.
        ...std::binary::prelude.
        a = columns::series(5).
        kept = columns::select(a, columns::ge(a,2)).
        result = [kept, columns::restore(kept,tensor("Int64",[2,0,2,1,0]))]."#,
    );
    assert_eq!(rows, [vec![2, 3, 4], vec![4, 2, 4, 3, 2]]);
}

#[test]
fn duplicate_solutions_tombstones_and_normalized_truth() {
    let rows = check::run(include_str!(
        "../../../integration/column-algebra/layers.ebo"
    ));
    assert_eq!(
        rows,
        [
            vec![7, 7, 11],
            vec![7, 7, 11],
            vec![],
            vec![7, 9],
            vec![11, 7, 7, 11],
            vec![11, 7, 7, 11]
        ]
    );
}

#[test]
fn raw_truth_errors_and_missing_routes_are_rejected() {
    for (name, last, expected) in [
        ("select", -1, "expected 0 or 1 in selection mask at row 2"),
        ("select", 2, "expected 0 or 1 in selection mask at row 2"),
        ("restore", -1, "gather index -1 out of bounds"),
        ("restore", 3, "gather index 3 out of bounds"),
    ] {
        check::reject(
            &format!(
                r#"
            columns = std::columns.
            ...std::binary::prelude.
            result = columns::{name}(columns::series(3), tensor("Int64",[1,0,{last}]))."#
            ),
            expected,
        );
    }
}
