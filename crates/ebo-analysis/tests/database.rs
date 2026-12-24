use ebo_analysis::Database;
use ebo_runtime as _;
use ebo_syntax::Entry::*;
use std::{path::Path, ptr};

#[test]
fn each_entry_and_file_has_its_own_cached_queries() {
    let mut db = Database::default();
    let a = Path::new("a.ebo");
    let b = Path::new("b.ebo");
    db.set_source(a, "a = 1.");
    db.set_source(b, "b = 2.");
    let old = db.clone();
    let before = old.analyze(a, Program).unwrap();
    assert!(before.parse.diagnostics.is_empty());
    assert!(!db.analyze(a, Dataset).unwrap().parse.diagnostics.is_empty());
    db.set_source(a, "a = 1.");
    assert!(ptr::eq(before, db.analyze(a, Program).unwrap()));
    db.set_source(a, "broken = . kept = 1.");
    let after = db.analyze(a, Program).unwrap();
    assert!(!ptr::eq(before, after));
    assert_eq!(before.definitions()[0].name, "a");
    assert_eq!(after.definitions()[0].name, "kept");
    assert!(ptr::eq(
        old.analyze(b, Program).unwrap(),
        db.analyze(b, Program).unwrap()
    ));
    db.remove(b);
    assert!(db.analyze(b, Program).is_none());
    assert!(old.analyze(b, Program).is_some());
}

#[test]
fn a_lint_does_not_change_acceptance() {
    let mut db = Database::default();
    let path = Path::new("a.ebo");
    db.set_source(path, "namespace org \"urn:org:\".");
    let file = db.analyze(path, Dataset).unwrap();
    assert!(file.parse.diagnostics.is_empty());
    assert_eq!(file.lints()[0].code, "L001");
    db.set_source(path, "org:: = <urn:org:>.");
    assert!(db.analyze(path, Dataset).unwrap().lints().is_empty());
}

#[test]
fn positions_are_relative_to_the_snapshot() {
    let mut db = Database::default();
    let path = Path::new("a.ebo");
    db.set_source(path, "a\r\n😀x\ry");
    let file = db.analyze(path, Program).unwrap();
    let pos = file.position(7.into()).unwrap();
    assert_eq!((pos.line, pos.column, pos.utf16_column), (2, 2, 2));
    assert!(file.position(4.into()).is_none());
    assert_eq!(file.position(9.into()).unwrap().line, 3);
    assert!(file.position(11.into()).is_none());
}

#[test]
fn prepared_requests_are_cached_only_for_their_file_revision() {
    let mut db = ebo_analysis::Database::default();
    let path = std::path::Path::new("query.ebo");
    let source = include_str!("../../../examples/review.ebo");
    db.set_source(path, source);
    let old = db.clone();
    let first = old.analyze(path, ebo_syntax::Entry::Program).unwrap();
    let req = first.prepare().unwrap();
    assert!(std::ptr::eq(req, first.prepare().unwrap()));
    db.set_source(path, source.replace("subclass", "other"));
    let current = db.analyze(path, ebo_syntax::Entry::Program).unwrap();
    assert_eq!(current.prepare().unwrap_err().code, "R003");
    assert_eq!(req.snapshot().profile.value, ebo_core::Profile::Subclass);
}

#[test]
fn a_dataset_is_cached_per_input_snapshot_and_entry() {
    let path = Path::new("a.ebo");
    let mut db = Database::default();
    let src = ":: = <urn:x:>. a p _:blank.";
    db.set_source(path, src);
    let old = db.clone();
    let first = old.analyze(path, Dataset).unwrap().dataset().unwrap();
    db.set_source(path, src);
    assert!(ptr::eq(
        first,
        db.analyze(path, Dataset).unwrap().dataset().unwrap()
    ));
    assert!(db.analyze(path, Program).unwrap().dataset().is_err());
    db.set_source(path, format!("{src} # edited"));
    let new = db.analyze(path, Dataset).unwrap().dataset().unwrap();
    assert!(first.is_isomorphic_to(new));
    assert_ne!(
        first.default_graph().triples().next(),
        new.default_graph().triples().next()
    );
    db.set_source(path, "a p b.");
    assert_eq!(
        db.analyze(path, Dataset)
            .unwrap()
            .dataset()
            .unwrap()
            .triple_count(),
        1
    );
    db.set_source(path, "a bad::p b.");
    assert_eq!(
        db.analyze(path, Dataset)
            .unwrap()
            .dataset()
            .unwrap_err()
            .code,
        "R002"
    );
    assert_eq!(first.triple_count(), 1);
}
