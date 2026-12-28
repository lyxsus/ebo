mod common;
use common::{put, report};
use ebo_runtime as _; // Link the parser used by Program::link.
use serde_json::json;
use tempfile::tempdir;

fn result(source: &str) -> serde_json::Value {
    let temp = tempdir().unwrap();
    let file = put(temp.path(), "qualification.ebo", source);
    report(temp.path(), &file, &["run", "--json"])["values"]["result"].clone()
}

#[test]
fn simple_index_and_membership_forms_match_their_expansions() {
    assert_eq!(
        result(
            "...std::prelude. ...std::collections. result = (\
                range: std::nn::arange(4),\
                expanded: sortOrder([0 for i in std::nn::arange(4)]),\
                present: 2 in [2, 2, 4],\
                expandedPresent: count([v for v in [2, 2, 4] if v == 2]) > 0,\
                absent: 3 in [2, 2, 4],\
                expandedAbsent: count([v for v in [2, 2, 4] if v == 3]) > 0,\
                empty: 2 in [],\
                expandedEmpty: count([v for v in [] if v == 2]) > 0\
            )."
        ),
        json!({
            "range": [0, 1, 2, 3],
            "expanded": [0, 1, 2, 3],
            "present": true,
            "expandedPresent": true,
            "absent": false,
            "expandedAbsent": false,
            "empty": false,
            "expandedEmpty": false
        })
    );
}

#[test]
fn invalid_range_controls_and_shadowed_names_are_not_rewritten() {
    for range in [
        "std::nn::arange(0, 3, 0)",
        "std::nn::arange(3, 0, 1)",
        "std::nn::arange(-1)",
        "std::nn::arange(9223372036854775807)",
    ] {
        let temp = tempdir().unwrap();
        let file = put(
            temp.path(),
            "invalid.ebo",
            &format!("...std::prelude. result = {range}."),
        );
        let output = common::invoke(temp.path(), &file, &["run"]);
        assert!(!output.status.success(), "{range} unexpectedly succeeded");
    }

    for (source, expected) in [
        (
            "...std::prelude. arange(n) = [9]. result = arange(2).",
            json!([9]),
        ),
        (
            "...std::prelude. count(xs) = 7. result = count([v for v in [1] if v == 2]) > 0.",
            json!(true),
        ),
    ] {
        assert_eq!(result(source), expected, "{source}");
    }
}

#[test]
fn exactly_one_occurrences_remain_distinct_from_membership() {
    assert_eq!(
        result("...std::prelude. result = count([v for v in [2, 2] if v == 2]) == 1."),
        json!(false)
    );
}

#[path = "../../../tools/idioms/inventory.rs"]
mod discovery;
use ebo_modules::{Program, Source};

fn linked(text: &str) -> Program {
    Program::link(Source::new("entry.ebo", text), |_, path| {
        Err(format!("unavailable {path}"))
    })
    .unwrap()
}

#[test]
fn inventory_only_admits_exact_native_helpers() {
    let text = include_str!("../../../integration/idioms/inventory.ebo");
    let rows = discovery::inventory(&linked(text));
    assert_eq!(
        rows.iter()
            .map(|r| json!([r["rule"], r["helper"], r["proposal"]]))
            .collect::<Vec<_>>(),
        vec![
            json!(["B01", "ix", "std::nn::arange(n)"]),
            json!(["B01", "opened", "arange(n)"]),
            json!(["B03", "has", "x in xs"])
        ]
    );
    for row in rows {
        let lo = row["start"].as_u64().unwrap() as usize;
        let hi = row["end"].as_u64().unwrap() as usize;
        assert_eq!(row["expression"], &text[lo..hi]);
    }
    for shadow in ["arange(n) = [9].", "sortOrder(xs) = xs.", "count(xs) = 4."] {
        let text = format!(
            "...std::prelude. ...std::nn. ...std::collections. {shadow} ix(n) = sortOrder([0 for i in arange(n)]). has(xs,x) = count([v for v in xs if v == x]) > 0."
        );
        let rows = discovery::inventory(&linked(&text));
        assert_eq!(rows.len(), 1, "{shadow} {rows:?}");
        assert_eq!(
            rows[0]["rule"],
            if shadow.starts_with("count") {
                "B01"
            } else {
                "B03"
            }
        );
    }
}

#[test]
fn imported_lookalikes_and_missing_imports_fail_closed() {
    let entry = "...std::prelude. { sortOrder } = src::fake. ix(n) = sortOrder([0 for i in std::nn::arange(n)]).";
    let p = Program::link(Source::new("entry.ebo", entry), |_, path| {
        assert_eq!(path, "src::fake");
        Ok(Source::new("fake.ebo", "pub sortOrder(xs) = xs."))
    })
    .unwrap();
    assert!(discovery::inventory(&p).is_empty());
    assert!(
        Program::link(
            Source::new("entry.ebo", entry),
            |_, _| Err("missing".into())
        )
        .is_err()
    );
}

#[test]
#[ignore = "requires an explicit newline-delimited EBO_IDIOM_FILES manifest"]
fn inventory_manifest() {
    let manifest = std::env::var("EBO_IDIOM_FILES").unwrap();
    let mut seen = std::collections::BTreeSet::new();
    let mut counts = [0usize; 2];
    let mut errors = 0;
    for path in std::fs::read_to_string(manifest)
        .unwrap()
        .lines()
        .filter(|s| !s.is_empty())
    {
        let file = std::fs::canonicalize(path).unwrap();
        assert!(seen.insert(file.clone()), "duplicate {path}");
        let source = Source::new(path, std::fs::read_to_string(file).unwrap());
        match Program::link(source, |_, path| {
            Err(format!("needs project resolver for {path}"))
        }) {
            Ok(p) => {
                for row in discovery::inventory(&p) {
                    counts[usize::from(row["rule"] == "B03")] += 1;
                    println!("{row}");
                }
            }
            Err(e) => {
                errors += 1;
                println!("{}", json!({"file":path,"link_error":e.to_string()}));
            }
        }
    }
    println!(
        "{}",
        json!({"files":seen.len(),"failed":errors,"B01":counts[0],"B03":counts[1]})
    );
    assert!(!seen.is_empty() && errors == 0, "incomplete inventory");
}

#[test]
fn membership_domain_controls() {
    let old = "count([v for v in xs if v == x]) > 0";
    let new = "x in xs";
    let source = |body: &str, args: &str| {
        format!("...std::prelude. has(xs,x) = {body}. result = has({args}).")
    };
    for (args, expected) in [
        ("[true,false],true", true),
        (r#"["a","b"],"b""#, true),
        (r#"[1,"a"],1"#, true),
        (r#"[1,2],"1""#, false),
    ] {
        for body in [old, new] {
            assert_eq!(result(&source(body, args)), json!(expected));
        }
    }
    let temp = tempdir().unwrap();
    let record = "[(a: 1)],(a: 1)";
    assert_eq!(result(&source(old, record)), json!(true));
    let tensor = "std::types::Float32[1,2],2";
    for (body, args, code) in [
        (new, record, "K001"),
        (old, tensor, "P001"),
        (new, tensor, "K001"),
    ] {
        let file = put(temp.path(), "domain.ebo", &source(body, args));
        common::failure(common::invoke(temp.path(), &file, &["run", "--json"]), code);
    }
}

#[test]
fn paired_range_boundaries() {
    for body in [
        "sortOrder([0 for i in std::nn::arange(n)])",
        "std::nn::arange(n)",
    ] {
        let preamble = format!("...std::prelude. ...std::collections. ix(n) = {body}.");
        for n in [0, 1, 9] {
            assert_eq!(
                result(&format!("{preamble} result = ix({n}).")),
                json!((0..n).collect::<Vec<_>>())
            );
        }
        let temp = tempdir().unwrap();
        for n in [-1i64, 16_777_217, i64::MAX] {
            let file = put(
                temp.path(),
                "invalid.ebo",
                &format!("{preamble} result = ix({n})."),
            );
            common::failure(
                common::invoke(temp.path(), &file, &["run", "--json"]),
                if n < 0 {
                    "expected a nonnegative integer"
                } else {
                    "invalid or oversized range"
                },
            );
        }
    }
}

#[test]
#[ignore = "requires the owner's memory lease for 2^24 elements"]
fn maximum_range_length() {
    for body in [
        "sortOrder([0 for i in std::nn::arange(n)])",
        "std::nn::arange(n)",
    ] {
        assert_eq!(
            result(&format!(
                "...std::prelude. ...std::collections. ix(n) = {body}. result = count(ix(16777216))."
            )),
            json!(16777216)
        );
    }
}
