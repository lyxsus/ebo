use ebo_data::Dataset;
use ebo_runtime as _;
use std::fmt::Write;

fn load(text: &str) -> Dataset {
    Dataset::parse(&format!(":: = <urn:x:>. {text}")).unwrap()
}

fn check(a: &str, b: &str, expected: bool) {
    let (left, right) = (load(a), load(b));
    assert_eq!(left.is_isomorphic_to(&right), expected, "{a} vs {b}");
    assert_eq!(right.is_isomorphic_to(&left), expected, "{b} vs {a}");
}

#[test]
fn reordering_relabelling_duplicates_and_shared_quoted_blanks() {
    check(
        "graph _:r { _:a p _:r. }. _:r q <<(_:a p <<(_:r t _:a)>>)>>. _:r t _:a.",
        "_:x t _:y. _:x t _:y. _:x q <<(_:y p <<(_:x t _:y)>>)>>. graph _:x { _:y p _:x. }.",
        true,
    );
    check(
        "graph _:r { _:a p _:r. }. _:r q <<(_:a p <<(_:r t _:a)>>)>>. _:r t _:a.",
        "_:x t _:y. _:x q <<(_:y p <<(_:x t _:x)>>)>>. graph _:x { _:y p _:x. }.",
        false,
    );
    check(
        "a p [b, c, b].",
        "_:c rdf::rest rdf::nil. _:a rdf::rest _:b. _:c rdf::first b. a p _:a.
         _:a rdf::first b. _:b rdf::first c. _:b rdf::rest _:c.
         rdf:: = <http://www.w3.org/1999/02/22-rdf-syntax-ns#>.",
        true,
    );
    check("a p [b, c, b].", "a p [b, b, c].", false);
}

#[test]
fn one_global_mapping_for_empty_names_graphs_and_terms() {
    check("", "graph g {}.", false);
    check("graph g {}.", "graph k {}.", false);
    check(
        "graph _:s {}. _:s p _:t.",
        "_:a p _:b. graph _:b {}.",
        false,
    );
    check("graph _:s {}. _:s p _:t.", "_:a p _:b. graph _:a {}.", true);
    check("a p b. graph g {}.", "graph g { a p b. }.", false);
    check(
        "graph g { a p _:x. b p _:y. }. graph h { a p _:x. b p _:y. }.",
        "graph h { a p _:i. b p _:j. }. graph g { a p _:j. b p _:i. }.",
        false,
    );
    check(
        "graph g { a p _:x. b p _:y. }. graph h { a p _:x. b p _:y. }.",
        "graph h { b p _:i. a p _:j. }. graph g { b p _:i. a p _:j. }.",
        true,
    );
}

#[test]
fn equal_degrees_can_hide_distinct_cycles() {
    check(
        "_:a p _:b. _:b p _:c. _:c p _:d. _:d p _:a.",
        "_:a p _:b. _:b p _:a. _:c p _:d. _:d p _:c.",
        false,
    );
    check(
        "_:a p _:b. _:b p _:c. _:c p _:d. _:d p _:a.",
        "_:c p _:d. _:a p _:b. _:d p _:a. _:b p _:c.",
        true,
    );
}

#[test]
fn exact_terms_include_language_direction_datatype_and_lexical_form() {
    for (a, b, same) in [
        ("\"hi\"@en-US", "\"hi\"@EN-us", true),
        ("\"hi\"@en--ltr", "\"hi\"@en--rtl", false),
        ("\"hi\"@en", "\"hi\"@en--ltr", false),
        ("\"\\u00e9\"", "\"é\"", true),
        ("\"e\\u0301\"", "\"é\"", false),
        ("\"1\"", "1", false),
        (
            "\"x\"",
            "\"x\"^^<http://www.w3.org/2001/XMLSchema#string>",
            true,
        ),
        ("1", "01", false),
        ("1", "1.0", false),
        ("+1", "1", false),
        (
            "\"0001\"^^<http://www.w3.org/2001/XMLSchema#integer>",
            "0001",
            true,
        ),
        ("<<(a p b)>>", "b", false),
        ("_:a", "<urn:x:a>", false),
    ] {
        check(&format!("a p {a}."), &format!("a p {b}."), same);
    }
}

#[test]
fn all_three_node_functions_match_an_independent_bijection_search() {
    let cases: Vec<_> = (0..27)
        .map(|n| {
            let f = [n % 3, n / 3 % 3, n / 9];
            let mut source = String::new();
            for (i, j) in f.iter().enumerate() {
                write!(source, "_:n{i} p _:n{j}. ").unwrap();
            }
            (f, load(&source))
        })
        .collect();
    let permutations = [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ];
    for (f, a) in &cases {
        for (g, b) in &cases {
            let matches = permutations
                .iter()
                .any(|p| (0..3).all(|i| p[f[i]] == g[p[i]]));
            assert_eq!(a.is_isomorphic_to(b), matches, "{f:?} vs {g:?}");
        }
    }
}
