mod common;
use common::*;
use serde_json::json;
use std::{fs, path::Path};
fn fixture(root: &Path, name: &str) -> String {
    let s = fs::read_to_string(example("../integration/unified-resources").join(name)).unwrap();
    put(root, name, &s);
    s
}
#[test]
fn imported_fields_are_keyed_by_the_defining_module() {
    let d = tempfile::tempdir().unwrap();
    let dir = d.path();
    let people = fixture(dir, "people.ebo");
    let main = fixture(dir, "main.ebo");
    let file = dir.join("main.ebo");
    let r = report(dir, &file, &["run", "--checked", "--json"]);
    let v = &r["values"];
    assert_eq!(v["office"]["values"], json!(["Open Research Lab"]));
    assert_eq!(v["report"]["targets"].as_array().unwrap().len(), 2);
    assert_eq!(v["proposal"]["triples"], 4);
    assert_eq!(v["X"]["axes"][1]["keys"], v["columns"]);
    assert!(
        v["columns"][0]
            .as_str()
            .unwrap()
            .ends_with("people.ebo#age")
    );
    let cells = v["X"]["cells"].as_array().unwrap();
    assert_eq!(cells[1]["status"], "absent");
    assert_eq!(cells[3]["value"], 0.0);
    assert_eq!(cells[2]["value"], 31.0);
    for (src, msg) in [
        (
            main.replace("complete: true", "complete: false"),
            "complete focus",
        ),
        (main.replace("name: \"Cy\"", "bogus: 3"), "unexpected field"),
        (main.replace("id: ::cy, ", ""), "explicit id"),
        (
            main.replace("data[bo]", "data[::missing]")
                .replace("office = person::employer::name.", ""),
            "cover",
        ),
    ] {
        put(dir, "main.ebo", &src);
        failure(invoke(dir, &file, &["run", "--checked"]), msg);
    }
    put(dir, "main.ebo", &main);
    put(
        dir,
        "people.ebo",
        &people.replace(
            "Fellow: rdfs::Class { rdfs::subClassOf Researcher }.",
            "Fellow: rdfs::Class.",
        ),
    );
    failure(invoke(dir, &file, &["run", "--checked"]), "T002");
}

#[test]
fn external_shapes_have_real_constraints_and_coverage() {
    let d = tempfile::tempdir().unwrap();
    let dir = d.path();
    let source = fixture(dir, "external.ebo");
    let policy = fixture(dir, "shapes.ttl");
    let ontology = fixture(dir, "ontology.ttl");
    let facts = fixture(dir, "data.ttl");
    let file = dir.join("external.ebo");
    let r = report(dir, &file, &["run", "--checked", "--json"]);
    let v = &r["values"];
    assert_eq!(v["form"][1]["label"], "Age");
    assert_eq!(v["team"]["keys"], json!(["urn:lab:ada", "urn:lab:bo"]));
    assert_eq!(v["proposal"]["triples"], 4);
    put(dir, "external.ebo", &source.replace("age: 22", "age: 17"));
    failure(invoke(dir, &file, &["run", "--checked"]), "at least 18");
    let query =
        source.split("person =").next().unwrap().to_owned() + "checks = validate(data, policy).";
    put(dir, "external.ebo", &query);
    let checks = || report(dir, &file, &["run", "--json"])["values"]["checks"].clone();
    put(
        dir,
        "ontology.ttl",
        &ontology.replace("rdfs:range :Organization", "rdfs:label \"Employer\""),
    );
    assert_eq!(checks()["results"].as_array().unwrap().len(), 2);
    put(dir, "ontology.ttl", &ontology);
    put(
        dir,
        "data.ttl",
        &facts.replacen(":employer :lab", ":employer :lab, :west", 1),
    );
    assert_eq!(checks()["results"].as_array().unwrap().len(), 2);
    put(
        dir,
        "ontology.ttl",
        &ontology.replace("a owl:FunctionalProperty ;", ""),
    );
    assert_eq!(checks()["results"].as_array().unwrap().len(), 1);
    put(dir, "data.ttl", &facts.replace(":age 31", ":age 17"));
    assert_eq!(checks()["results"].as_array().unwrap().len(), 1);
    put(
        dir,
        "shapes.ttl",
        &policy.replace("sh:targetClass :Researcher ;", ""),
    );
    assert_eq!(checks()["targets"], json!([]));
}

#[test]
fn each_external_triple_can_be_retracted_independently() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    let source = fixture(root, "external.ebo");
    let file = put(
        root,
        "external.ebo",
        &(source.split("data = snapshot").next().unwrap().to_owned()
            + "report = validate(snapshot(facts, infer: owlRL), policy)."),
    );
    let mut total = 0;
    for (file_name, count) in [("ontology.ttl", 6), ("data.ttl", 9), ("shapes.ttl", 30)] {
        fixture(root, file_name);
        let data =
            ebo_runtime::view::Data::load(file_name, &fs::read(root.join(file_name)).unwrap())
                .unwrap();
        assert_eq!(data.dataset.triple_count(), count);
    }
    for file_name in ["ontology.ttl", "data.ttl", "shapes.ttl"] {
        let original = fixture(root, file_name);
        let data = ebo_runtime::view::Data::load(file_name, original.as_bytes()).unwrap();
        let triples = data.dataset.default_graph().triples().collect::<Vec<_>>();
        for (index, removed) in triples.iter().enumerate() {
            total += 1;
            let reduced = triples
                .iter()
                .enumerate()
                .filter(|(i, _)| *i != index)
                .map(|(_, t)| format!("{t} .\n"))
                .collect::<String>();
            put(root, file_name, &reduced);
            let run = invoke(root, &file, &["run", "--json"]);
            let key = removed
                .predicate
                .as_str()
                .rsplit(['#', ':'])
                .next()
                .unwrap();
            if key == "path" {
                failure(run, "V00");
                continue;
            }
            let value: serde_json::Value = serde_json::from_str(&success(run)).unwrap();
            let report = &value["values"]["report"];
            let targets = match key {
                "targetClass" => 0,
                "type" if file_name == "data.ttl" => 1,
                "subClassOf" if removed.subject.to_string() == "<urn:lab:Fellow>" => 1,
                _ => 2,
            };
            assert_eq!(
                report["targets"].as_array().unwrap().len(),
                targets,
                "removed {removed}"
            );
            let violations = match key {
                "range" => 2,
                "name" if file_name == "data.ttl" => 1,
                "age" | "employer" => 1,
                _ => 0,
            };
            assert_eq!(
                report["results"].as_array().unwrap().len(),
                violations,
                "removed {removed}"
            );
        }
        put(root, file_name, &original);
    }
    assert_eq!(total, 45);
}
