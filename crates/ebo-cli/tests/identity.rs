use std::{fs, path::Path, process::Command};
fn run(root: &Path, args: &[&str], ok: bool) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_ebo"))
        .args(args)
        .current_dir(root)
        .output()
        .unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(ok, out.status.success(), "{args:?} {text}");
    text
}
#[test]
fn package_identity() {
    for _ in 0..2 {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir(root.join("models")).unwrap();
        for name in ["package.ebo", "review.ebo", "models/people.ebo"] {
            fs::copy(
                Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../integration/identity")
                    .join(name),
                root.join(name),
            )
            .unwrap();
        }
        run(root, &["package", "fetch", "review.ebo"], true);
        assert!(
            run(
                root,
                &[
                    "run",
                    "--checked",
                    "--locked",
                    "--offline",
                    "--select",
                    "same",
                    "review.ebo"
                ],
                true
            )
            .contains("true")
        );
        for cmd in ["extract", "export"] {
            let out = run(
                root,
                &["data", cmd, "--format", "ntriples", "models/people.ebo"],
                true,
            );
            assert!(
                out.contains("<https://example.org/library/models/people.ebo#bo>"),
                "{out}"
            );
        }
    }
}
#[test]
fn portable_iri_and_file_warning() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let f = "space #%.ebo";
    fs::write(root.join(f), "bo: Researcher. ::bo knows ada.").unwrap();
    let data = run(root, &["data", "export", "--format", "ntriples", f], true);
    assert_eq!(data.matches("space%20%23%25.ebo#bo>").count(), 2);
    assert!(data.contains("[R010]"));
    run(root, &["db", "commit", "people.db", "0", f], true);
    assert!(run(root, &["db", "show", "people.db", "1"], true).contains("space%20%23%25.ebo#bo"));
}
#[test]
fn observed_only() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    let file = root.join("people.ebo");
    fs::write(&file,r#":: = <urn:local:>. other:: = <urn:foreign:>. bo: Researcher { knows _:x; worksAt other::lab }. graph archive { ::bo knows ada. }.
hidden = 1. draft = graph { ghost: Idea. }. pub query = pattern(?x){ ?x: Mention. }."#).unwrap();
    let check = |expr: &str, ok| {
        fs::write(
            root.join("review.ebo"),
            format!(
                "...std::prelude. ...std::rdf::prelude. people = src::people. answer = {expr}."
            ),
        )
        .unwrap();
        run(
            root,
            &["run", "--checked", "--select", "answer", "review.ebo"],
            ok,
        )
    };
    for (expr, name) in [
        ("people::bo", "bo"),
        ("people::(\"Researcher\")", "Researcher"),
        ("people::archive", "archive"),
        ("people::{knows}::knows", "knows"),
        ("exports(people)::ada", "ada"),
    ] {
        assert!(check(expr, true).contains(&format!("urn:local:{name}")));
    }
    for n in [
        "x",
        "lab",
        "ghost",
        "Idea",
        "Mention",
        "hidden",
        "draft",
        "Reseacher",
    ] {
        check(&format!("people::{n}"), false);
    }
    fs::write(&file, "bo: Researcher. Researcher = 1.").unwrap();
    assert!(check("people::Researcher", false).contains("M004"));
}

#[test]
fn equal_terms_reexport_and_distinct_terms_conflict() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    for file in ["a.ebo", "b.ebo"] {
        fs::write(root.join(file), ":: = <urn:s:>. bo: Person.").unwrap();
    }
    fs::write(root.join("m.ebo"), "pub ...src::a. pub ...src::b.").unwrap();
    fs::write(root.join("client.ebo"), "p = src::m. pub result = p::bo.").unwrap();
    let args = ["run", "--checked", "--select", "result", "client.ebo"];
    assert!(run(root, &args, true).contains("urn:s:bo"));
    fs::write(root.join("b.ebo"), ":: = <urn:t:>. bo: Person.").unwrap();
    let error = run(root, &args, false);
    for s in ["M004", "a.ebo:", "b.ebo:"] {
        assert!(error.contains(s))
    }
    fs::write(root.join("m.ebo"), "...src::a. ada knows bo.").unwrap();
    assert!(run(root, &args, false).contains("M004"));
    fs::write(root.join("m.ebo"), "...src::a. ada knows ::bo.").unwrap();
    assert!(run(root, &args, true).contains("m.ebo#bo"));
    fs::write(root.join("m.ebo"), "other = src::a. ada knows other::bo.").unwrap();
    assert!(run(root, &args, false).contains("M003"));
}
#[test]
fn canonical_cache() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    fs::create_dir_all(root.join("lib/models")).unwrap();
    for name in ["package.ebo", "review.ebo", "models/people.ebo"] {
        fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../integration/identity")
                .join(name),
            root.join("lib").join(name),
        )
        .unwrap();
    }
    fs::write(root.join("package.ebo"),r#":: = <ebo:project/>. project: Package { name "app"; version "1.0.0"; edition "2027"; dependencies [lib] }. lib: Dependency { source "./lib"; version "^1.0" }."#).unwrap();
    fs::write(root.join("main.ebo"), "pub result = packages::lib::bo.").unwrap();
    run(root, &["package", "fetch", "main.ebo"], true);
    assert!(
        run(
            root,
            &[
                "run",
                "--checked",
                "--locked",
                "--offline",
                "--select",
                "result",
                "main.ebo"
            ],
            true
        )
        .contains("https://example.org/library/models/people.ebo#bo")
    );
}
