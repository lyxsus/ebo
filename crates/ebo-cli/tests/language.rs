//! Names, choices and the shared number functions, through the executable.
#[allow(dead_code)]
mod common;
use common::{failure, invoke, put, report};
use serde_json::{Value, json};
use std::path::Path;
use tempfile::tempdir;

fn values(dir: &Path, source: &str) -> Value {
    let file = put(dir, "main.ebo", source);
    report(dir, &file, &["run", "--checked", "--json"])["values"].take()
}
fn refused(source: &str, message: &str) {
    let dir = tempdir().unwrap();
    let file = put(dir.path(), "main.ebo", source);
    failure(invoke(dir.path(), &file, &["run"]), message);
}

#[test]
fn a_choice_takes_the_first_condition_that_holds() {
    let dir = tempdir().unwrap();
    let v = values(
        dir.path(),
        r#"...std::prelude.
        :: = <urn:t:>.
        size(n) = if { n < 3 => "small"; n < 10 => "medium"; else => "big" }.
        sizes = map(size, [1, 5, 50]).
        ready = true.
        named = if { ready => 1; else => 2; }.
        # Later conditions and values stay untouched.
        lazy = if { ready => 1; 1 / 0 == 1 => 2; else => 1 / 0 }.
        inner = if { !ready => 1; else => if { named == 1 => x => x + 1; else => x => x } }(4).
        down(n) = if { n == 0 => "done"; n == 5 => down(n - 1); else => down(n - 1) }.
        nested(n) = if(n == 0, "done", if(n == 5, nested(n - 1), nested(n - 1))).
        loops = [down(20000), nested(20000)].
        "#,
    );
    assert_eq!(v["sizes"], json!(["small", "medium", "big"]));
    assert_eq!(v["named"], 1);
    assert_eq!(v["lazy"], 1);
    assert_eq!(v["inner"], 5);
    assert_eq!(v["loops"], json!(["done", "done"]));
    refused(
        "x = if { 3 => 1; else => 2 }.",
        "a condition must be a Boolean",
    );
    refused("x = if { true => 1 }.", "else => value");
}

#[test]
fn a_choice_runs_in_the_vm_and_reduces_like_nested_ifs() {
    let dir = tempdir().unwrap();
    let file = put(
        dir.path(),
        "main.ebo",
        r#"...std::prelude.
        pub size(n) = if { n < 3 => "small"; n < 10 & n != 7 => "medium"; else => "big" }.
        flat = if { ?x > 1 => 1; ?x > 0 => 2; else => 3 }.
        deep = if(?x > 1, 1, if(?x > 0, 2, 3)).
        "#,
    );
    for (n, size) in [(1, "small"), (5, "medium"), (7, "big")] {
        let args = format!("[{n}]");
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_ebo"))
            .args(["inspect", "vm", file.to_str().unwrap(), "size", &args])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        assert!(String::from_utf8_lossy(&out.stdout).contains(size));
    }
    let v = report(dir.path(), &file, &["run", "--checked", "--json"]);
    assert_eq!(
        v["values"]["flat"]["expression"],
        v["values"]["deep"]["expression"]
    );
}

#[test]
fn an_unknown_name_is_an_error_with_a_suggestion() {
    let program =
        |body: &str| format!("...std::prelude.\n:: = <urn:t:>.\nstatus = \"open\".\n{body}");
    refused(
        &program("open = statsu == \"open\"."),
        "unknown name statsu. Did you mean status? Write ::statsu for the RDF term",
    );
    refused(&program("n = cuont([1])."), "Did you mean count?");
    refused(
        &program("n = sqrt(2)."),
        "Bind it with { sqrt } = std::math",
    );
    refused(
        "{ exp } = std::nn.",
        "std::nn has no exp. It is in std::math",
    );
    refused("{ softmaxx } = std::nn.", "Did you mean softmax?");
    // The checker agrees with evaluation.
    let dir = tempdir().unwrap();
    let file = put(
        dir.path(),
        "main.ebo",
        &program("open = statsu == \"open\"."),
    );
    let out = invoke(dir.path(), &file, &["check"]);
    assert!(!out.status.success());
    // A file without explicit names reads a loose name as a term, but a term
    // cannot be called.
    for source in ["x = foo(1).", "f(a) = foo(a). f(2)."] {
        let file = put(dir.path(), "loose.ebo", source);
        let out = invoke(dir.path(), &file, &["check"]);
        assert!(!out.status.success());
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("[M003] unknown function foo")
                || String::from_utf8_lossy(&out.stdout).contains("[M003] unknown function foo")
        );
    }
    let file = put(dir.path(), "loose.ebo", "f(foo) = foo(1). f(a => a + 1).");
    assert!(invoke(dir.path(), &file, &["check"]).status.success());
    // Facts and annotations still read bare names as terms.
    let v = values(
        dir.path(),
        &program(
            "bo: Person { likes tea }.
             found = count(match(snapshot(self), pattern(?p) { ?p likes tea. })).
             term = ::bo == bo.",
        ),
    );
    assert_eq!(v["found"], 1);
    assert_eq!(v["term"], true);
}

#[test]
fn an_empty_query_names_a_misspelled_property() {
    let dir = tempdir().unwrap();
    let run = |property: &str| {
        let file = put(
            dir.path(),
            "main.ebo",
            &format!(
                "...std::prelude. :: = <urn:t:>. a topic b.
                 rows = match(snapshot(self), pattern(?x) {{ ?x {property} b. }})."
            ),
        );
        let out = invoke(dir.path(), &file, &["run"]);
        assert!(out.status.success());
        String::from_utf8(out.stderr).unwrap()
    };
    assert!(run("topc").contains("[W001] no fact in this graph has the property topc"));
    assert!(run("topc").contains("Did you mean topic?"));
    // An intended empty result stays quiet.
    assert_eq!(run("author"), "");
    assert_eq!(run("topic"), "");
}

#[test]
fn number_functions_keep_the_precision_of_their_input() {
    let dir = tempdir().unwrap();
    let v = values(
        dir.path(),
        "...std::prelude. ...std::math. { sigmoid, relu, silu, gelu } = std::nn.
         fs = [sqrt, rsqrt, exp, log, sin, cos, tanh, erf, sigmoid, relu, silu, gelu].
         all(x) = [f(x) for f in fs].
         exact = all(2).
         wide = all(Float64(2)).
         narrow = all(Float32(2)).
         rounded = [Float32(y) for y in all(2)].",
    );
    assert_eq!(v["exact"], v["wide"]);
    assert_eq!(v["exact"][0], json!(2f64.sqrt()));
    assert_eq!(v["narrow"][0], json!(f64::from(2f32.sqrt())));
    for (narrow, wide) in v["narrow"]
        .as_array()
        .unwrap()
        .iter()
        .zip(v["wide"].as_array().unwrap())
    {
        let (narrow, wide) = (narrow.as_f64().unwrap(), wide.as_f64().unwrap());
        assert_eq!(narrow, f64::from(narrow as f32));
        assert!((narrow - wide).abs() < 1e-6);
    }
}
