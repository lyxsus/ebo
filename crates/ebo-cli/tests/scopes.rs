mod common;
use common::*;
use serde_json::{Value, json};
use std::path::Path;
use tempfile::tempdir;

fn result(root: &Path, source: &str) -> Value {
    let file = put(root, "test.ebo", source);
    let check = invoke(root, &file, &["check"]);
    assert!(
        check.status.success(),
        "{source}\n{} {}",
        String::from_utf8_lossy(&check.stderr),
        String::from_utf8_lossy(&check.stdout)
    );
    let output = report(root, &file, &["run", "--checked", "--json"]);
    output["values"]["result"].clone()
}
#[test]
fn comprehension_names_shadow_the_default_vocabulary() {
    let t = tempdir().unwrap();
    let d = t.path();
    let open = "...std::prelude. :: = <urn:x:>. f(n: Int) = n + 1. ";
    let source = |body: &str| format!("{open}result = {body}.");
    assert_eq!(
        result(
            d,
            &source("[f(q) + r for q in [1, 2] for r in [q] if f(q) > r]")
        ),
        json!([3, 5])
    );
    // The first source is outside the scope of q, so q is still an IRI there.
    let file = put(d, "outer.ebo", &source("[q for q in [f(q)]]"));
    assert!(!invoke(d, &file, &["typecheck"]).status.success());
}
#[test]
fn records_are_keyed_and_tuples_are_positional() {
    let t = tempdir().unwrap();
    let d = t.path();
    let v = report(
        d,
        &example("scopes/products.ebo"),
        &["run", "--checked", "--json"],
    );
    assert_eq!(v["values"]["result"], 25);
    assert_eq!(v["values"]["answer"], 50);
    for (src, expected) in [
        (
            r#"p = (x: 3, y: 4). k = "y". { x } = p. result = [x,p::(k),p::"x"]."#,
            json!([3, 4, 3]),
        ),
        (
            "x = 2. result = (x: x, y: x+1) == (y: 3, x: 2).",
            json!(true),
        ),
        ("result = (1,2) == (2,1).", json!(false)),
        ("result = (4,8)[1].", json!(8)),
        (
            "p = (4,5). minus(x,y) = x-y. result = minus(...p).",
            json!(-1),
        ),
        (
            "p = (x: 8, y: 4). f(q) = q::x + q::y. result = f(p).",
            json!(12),
        ),
        (
            "...std::prelude. T = (x: Int). U = (...T, label: String). p: U = (x: 4, label: \"ok\", z: true). q: T::x = p::x. result = q.",
            json!(4),
        ),
        (
            "maker(k) = { factor = k. pub mul(x) = { a = factor. a * x }. }. a = maker(3). b = maker(7). factor = 10. result = [a::mul(2), b::mul(2)].",
            json!([6, 14]),
        ),
        (
            "pick = std::prelude::if. result = pick(true, 11, 1 / 0).",
            json!(11),
        ),
        (
            "Real = std::types::Float32. x: Real[2] = Real[2, 4]. result = std::tensor::toList(x).",
            json!([2.0, 4.0]),
        ),
        (
            "result = std::tensor::toList(std::types::Float32[2,4]).",
            json!([2.0, 4.0]),
        ),
    ] {
        assert_eq!(result(d, src), expected, "{src}")
    }
    for src in [
        "p = (x: 1). q = (...p, x: 2).",
        "p = (x: 1). f(x) = x. q = f(...p,x: 2).",
        "...std::prelude. T = (y: 2). p: T = (y: 2).",
        "...std::prelude. T = (y: Int). p: T = (x: 2).",
        "...std::prelude. T = (y: Int). p: T = (y: true).",
        "p = (x: 2, y: 4). q = p::{x}::y.",
        "p = (x: 2). f(x,y) = x + y. result = f(...p).",
        "ns = { hidden = 3. pub value = hidden. }. result = ns::hidden.",
    ] {
        let file = put(d, "no.ebo", src);
        for cmd in [&["check"][..], &["run", "--checked"][..]] {
            let out = invoke(d, &file, cmd);
            assert!(
                !out.status.success() && !String::from_utf8_lossy(&out.stderr).contains("panicked"),
                "{cmd:?} {src} {:?}",
                out
            );
        }
    }
}

#[test]
fn collision_order_and_diamonds_preserve_declaration_identity() {
    let t = tempdir().unwrap();
    let d = t.path();
    put(
        d,
        "x.ebo",
        "private = 2. pub n = 1. pub f(x) = x * private.",
    );
    put(d, "y.ebo", "pub n = 1. pub g = 7.");
    for order in ["...src::x. ...src::y.", "...src::y. ...src::x."] {
        assert_eq!(result(d, &format!("{order} result = f(g).")), 14);
        assert_eq!(result(d, &format!("{order} n = 9. result = n.")), 9);
        let file = put(d, "test.ebo", &format!("{order} result = n."));
        let diagnostic = failure(invoke(d, &file, &["package", "link"]), "M004");
        for term in ["x.ebo", "y.ebo", "qualify"] {
            assert!(diagnostic.contains(term), "{diagnostic}")
        }
    }
    put(d, "left.ebo", "pub ...src::x.");
    put(d, "right.ebo", "pub { f } = src::x. pub n = src::x::n.");
    put(d, "diamond.ebo", "pub ...src::left. pub ...src::right.");
    assert_eq!(result(d, "...src::diamond. result = f(n)."), 2);
    put(d, "both.ebo", "pub ...src::x. pub ...src::y.");
    assert_eq!(
        result(d, "a = src::both::{f, g}::{f}. result = a::f(3)."),
        6
    );
    put(
        d,
        "chosen.ebo",
        "pub ...src::x. pub ...src::y. pub {n} = src::x.",
    );
    assert_eq!(result(d, "result = src::chosen::n."), 1);
    put(
        d,
        "vocabulary.ebo",
        "ex:: = <urn:data:>. pub ...ex::{Researcher,Paper}.",
    );
    assert_eq!(
        result(d, "result = src::vocabulary::Researcher."),
        "urn:data:Researcher"
    );
    for access in [
        "src::x::private",
        r#"src::x::"private""#,
        "src::x::{private}",
        "src::both::{n}",
        "src::vocabulary::Anything",
        "src::x::{n}::f",
    ] {
        let file = put(d, "test.ebo", &format!("a = {access}."));
        assert!(
            !invoke(d, &file, &["package", "link"]).status.success(),
            "{access}"
        )
    }
    let file = put(d, "test.ebo", r#"k = "f". a = src::x::{n}. out = a::(k)."#);
    failure(invoke(d, &file, &["run"]), "M003");
    put(d, "x.ebo", "pub ...src::y. pub n = 3.");
    put(d, "y.ebo", "pub ...src::x. pub f(x) = x + n.");
    assert_eq!(result(d, "result = src::x::f(1)."), 4);
    put(d, "x.ebo", "pub { n } = src::y.");
    put(d, "y.ebo", "pub { n } = src::x.");
    let entry = put(d, "test.ebo", "out = src::x::n.");
    failure(invoke(d, &entry, &["package", "link"]), "M005");
}
#[test]
fn explicit_public_facets_and_runtime_merges_keep_instances_distinct() {
    let tmp = tempdir().unwrap();
    let d = tmp.path();
    put(
        d,
        "library.ebo",
        "hidden = 2. pub x = 41. pub f(k) = x + k.",
    );
    put(d, "left.ebo", "pub ...src::library.");
    put(
        d,
        "right.ebo",
        "pub x = src::library::x. pub {f} = src::library.",
    );
    put(d, "api.ebo", "pub ...src::left. pub ...src::right.");
    assert_eq!(
        result(d, "...std::prelude. ...exports(src::api). result = f(1)."),
        42
    );
    assert_eq!(
        result(
            d,
            "...std::prelude. x = 1. public = exports(src::api). result = public::f(x)."
        ),
        42
    );
    let shared =
        r#"...std::prelude. n = mergeExports([src::left,src::right]). result = candidates(n,"x")."#;
    let choices = result(d, shared);
    assert_eq!(choices.as_array().unwrap().len(), 1, "{choices}");
    assert_eq!(
        choices[0]["origins"].as_array().unwrap().len(),
        2,
        "{choices}"
    );
    let distinct = r#"...std::prelude. a = src::library. n = mergeExports([a,instantiate(a)]). result = candidates(n,"x")."#;
    let choices = result(d, distinct);
    assert_eq!(choices.as_array().unwrap().len(), 2, "{choices}");
    let file = put(d, "test.ebo", &format!("{distinct} conflict = n::x."));
    failure(invoke(d, &file, &["run"]), "M004");
    let file = put(
        d,
        "test.ebo",
        "...std::prelude. public = exports(src::library). result = public::hidden.",
    );
    failure(invoke(d, &file, &["package", "link"]), "private");
}
#[test]
fn structural_transformations_check_names_captures_variance_and_authority() {
    let tmp = tempdir().unwrap();
    let d = tmp.path();
    let caps = report(
        d,
        &example("scopes/capabilities.ebo"),
        &["run", "--checked", "--json"],
    );
    assert_eq!(caps["values"]["result"], json!([8, 8, 8]));
    assert!(caps["checks"].as_array().unwrap().iter().any(|c| {
        c["reason"]
            .as_str()
            .unwrap()
            .contains("checked call signature")
    }));
    put(
        d,
        "good.ebo",
        r#"...std::prelude. pub name = "f". private(k: Rational): Int = 4.
      pub apply(v: Rational): Int = private(v). hidden = 1 / 0."#,
    );
    let scope = r#"...std::prelude. Interface = (name: String, apply: Int -> Rational).
        applyTwice(f: Interface) = f(3) + f::apply(7)."#;
    assert_eq!(
        result(d, &format!("{scope} result = applyTwice(src::good).")),
        8
    );
    assert_eq!(
        result(
            d,
            "...std::prelude. twice(x: Int): Int = x * 2. t: Int -> Int = twice. result = t(5)."
        ),
        10
    );
    assert_eq!(
        result(
            d,
            "...std::prelude. id(x) = x. t: Int -> Int = id. result = t(5)."
        ),
        5
    );
    for bad in [
        "pub name = 2. pub apply(v: Int): Int = v.",
        r#"pub name = "private". apply(x: Int): Int = x."#,
        r#"pub name = "bad". pub apply(x: String): Int = 2."#,
        r#"pub name = "arity". pub apply(a: Int,b: Int): Int = a + b."#,
        r#"pub name = "output". pub apply(x: Int): Bool = true."#,
        r#"pub name = "missing". pub predict(x: Int): Int = x."#,
    ] {
        put(d, "bad.ebo", &format!("...std::prelude. {bad}"));
        let p = put(
            d,
            "main.ebo",
            &format!("{scope} result = applyTwice(src::bad)."),
        );
        for cmd in ["check", "run"] {
            let out = invoke(d, &p, &[cmd]);
            assert!(!out.status.success(), "{cmd} {bad}: {out:?}");
            assert!(!String::from_utf8_lossy(&out.stderr).contains("panicked"))
        }
    }
    let file = put(
        d,
        "main.ebo",
        r#"...std::prelude.
        api = { pub authorized = true. pub apply(x: Int): Int = observe("secret",x). }.
        transform: Int -> Int = api::{apply}. result = transform(7)."#,
    );
    failure(invoke(d, &file, &["run"]), "session");
}
#[test]
fn bundles_empty_arguments_and_single_tuple_arguments_stay_distinct() {
    let tmp = tempdir().unwrap();
    let d = tmp.path();
    let source = r#"...std::prelude.
        Spec = (make: () -> Int, add: (Int, Int) -> Int, takePair: ((Int, Int),) -> Int).
        actual = {
          pub make(): Int = 4.
          pub add(x: Int, y: Int): Int = x + y.
          pub takePair(x: (Int, Int)): Int = x[0] * x[1].
        }.
        impl: Spec = actual.
        result = [impl::add(impl::make(),3), impl::takePair((3, 4))]."#;
    assert_eq!(result(d, source), json!([7, 12]));
    for wrong in [
        source.replace("make: ()", "make: Int"),
        source.replace("takePair: ((Int, Int),)", "takePair: (Int, Int)"),
        source.replace("add: (Int, Int)", "add: ((Int, Int),)"),
        source.replace("pub add(x: Int, y: Int)", "pub add(x: Int, y: String)"),
    ] {
        let f = put(d, "wrong.ebo", &wrong);
        failure(invoke(d, &f, &["run"]), "T001");
        let out = invoke(d, &f, &["check", "--json"]);
        assert!(!out.status.success());
        let r: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert!(
            r["diagnostics"]
                .as_array()
                .unwrap()
                .iter()
                .any(|x| x["code"] == "T001"),
            "{r}"
        );
    }
}

#[test]
fn signatures_do_not_supply_behavioral_laws_and_nested_gradients_use_field_names() {
    let tmp = tempdir().unwrap();
    let d = tmp.path();
    let get = |f| report(d, &example(f), &["run", "--checked", "--json"])["values"].take();
    let laws = get("scopes/laws.ebo");
    assert_eq!(laws["checks"], json!([true, false]));
    assert_eq!(laws["checked"]["forwardEqual"], true);
    assert_eq!(laws["checked"]["gradientsEqual"], false);
    assert_eq!(laws["checked"]["accepted"], false);
    let v = get("training/records.ebo");
    assert_eq!(v["direction"]["preview"], json!([26., 44.]));
    for (name, w, bias) in [
        ("grad", json!([2., 4.]), json!([6., 8.])),
        ("back", json!([3., 8.]), json!([1., 4.])),
        ("action", json!([14., 16.]), json!([10., 12.])),
        ("jac", json!([3., 0., 0., 4.]), json!([1., 0., 0., 2.])),
    ] {
        assert_eq!(v[name]["layer"]["w"]["preview"], w);
        assert_eq!(v[name]["bias"]["preview"], bias)
    }
    let original = std::fs::read_to_string(example("training/records.ebo")).unwrap();
    let wrong = put(
        d,
        "bad.ebo",
        &original.replace("d = (bias:", "d = (intercept:"),
    );
    let o = invoke(d, &wrong, &["run", "--select", "direction"]);
    assert!(!o.status.success() && !String::from_utf8_lossy(&o.stderr).contains("panicked"));
}
#[test]
fn explicit_calls_stay_bound_to_declarations_across_prelude_upgrades() {
    let root = tempdir().unwrap();
    let d = root.path();
    let explicit = r#"{ Int } = std::types.
        { sum, map } = std::prelude.
        square(x: Int) = x * x.
        result = sum(map(square, [1,2,3]))."#;
    assert_eq!(result(d, explicit), 14);
    for missing in ["sum, ", "map", "Int"] {
        let omitted = match missing {
            "map" => explicit.replace(", map", ""),
            "Int" => explicit.replace("{ Int } = std::types.", ""),
            value => explicit.replace(value, ""),
        };
        let path = put(d, "missing.ebo", &omitted);
        for command in [&["check"][..], &["run", "--checked"][..]] {
            let out = invoke(d, &path, command);
            let err = format!(
                "{} {}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            assert!(
                !out.status.success()
                    && (err.contains("unbound type") || err.contains("unknown function"))
                    && err.contains(missing.trim_end_matches(", ")),
                "{err}"
            );
        }
    }
    let local = put(
        d,
        "compat.ebo",
        "square(x: Int) = x*x. result = sum(map(square,[1,2,3])).",
    );
    assert_eq!(
        report(d, &local, &["run", "--legacy", "--json"])["values"]["result"],
        14
    );
    failure(
        invoke(d, &local, &["run", "--explicit", "--checked"]),
        "unbound",
    );
    for alias in ["std", "host", "packages", "project", "src", "self"] {
        let bad = put(d, "bad.ebo", &format!("pub {alias} = 3."));
        failure(invoke(d, &bad, &["package", "link"]), "sealed root");
    }
    // The import of a new name must neither capture bare RDF structural
    // names nor hide a real ambiguity at a later expression site.
    put(d, "base.ebo", "pub ...std::prelude.");
    let app = "...src::base. ...src::tools. :: = <urn:v:>. pub: Person. pub sum 3. x pub sum. rows = match(self,pattern(?x) { ?x pub sum. }). result = [count(rows),::sum].";
    put(d, "tools.ebo", "pub helper = 0.");
    let expected = result(d, app);
    assert_eq!(expected, json!([1, "urn:v:sum"]));
    put(d, "tools.ebo", "pub sum(x) = 10. pub Person = 7.");
    assert_eq!(result(d, app), expected);
    let bad = put(d, "bad.ebo", &format!("{app} y = sum([1,2,3])."));
    failure(invoke(d, &bad, &["package", "link"]), "M004");
    assert_eq!(
        result(
            d,
            &format!("{app} {{ sum }} = std::prelude. y = sum([1,2,3]).")
        ),
        expected
    );
    let dynamic = put(
        d,
        "bad.ebo",
        r#"...std::prelude. k = "./tools.ebo". result = src::(k)."#,
    );
    assert!(!invoke(d, &dynamic, &["run", "--checked"]).status.success());
}
#[test]
fn a_refuted_precondition_stops_before_the_guarded_observation() {
    let tmp = tempdir().unwrap();
    let d = tmp.path();
    let code = r#"...std::prelude.
        checked = require.
        result = checked(false, observe("unreachable", Int), message: "closed for today")."#;
    let path = put(d, "closed.ebo", code);
    let err = failure(invoke(d, &path, &["run", "--checked"]), "Refuted");
    assert!(
        err.contains("closed for today") && !err.contains("session"),
        "{err}"
    );
    let bad = put(d, "bad.ebo", "...std::prelude. result = require(1, 5).");
    failure(invoke(d, &bad, &["run", "--checked"]), "Boolean");
    assert_eq!(result(d, "...std::prelude. result = require(true, 3)."), 3);
}
