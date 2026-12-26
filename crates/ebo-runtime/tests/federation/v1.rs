//! Offline compatibility with the original browser country lookup.
use ebo_modules::{Program, Source};
use ebo_runtime::program::session::{Checkpoint, Reply};
use serde_json::{Value, json};

const ENDPOINT: &str = "https://dbpedia.org/sparql";
const SOURCE: &str = r#"
    ...std::prelude.
    ...std::rdf::prelude.
    dbr:: = <http://dbpedia.org/resource/>.
    dbo:: = <http://dbpedia.org/ontology/>.
    dbpedia = <https://dbpedia.org/sparql>.
    lookup = pattern(?country) { dbr::Berlin dbo::country ?country. }.
    observed = match(dbpedia, lookup).
"#;

fn no_reads(_: &str, path: &str) -> Result<Source, String> {
    panic!("unexpected read of {path}")
}

#[test]
fn v1_country_lookup_keeps_its_request_and_iri_set_semantics() {
    let program = Program::link(Source::new("v1.ebo", SOURCE), no_reads).unwrap();
    let start = Checkpoint::start(&program, &mut no_reads, "observed", "v1").unwrap();
    let request = start.pending().unwrap();
    assert_eq!(request.channel, ENDPOINT);
    assert_eq!(request.contract.dtype, "String");
    assert_eq!(request.contract.shape, None);
    assert_eq!(
        request.payload,
        json!({
            "select": concat!(
                "SELECT DISTINCT ?country WHERE { <http://dbpedia.org/resource/Berlin> ",
                "<http://dbpedia.org/ontology/country> ?country .  } LIMIT 5"
            ),
            "limit": 5,
            "edge": {
                "subject": "http://dbpedia.org/resource/Berlin",
                "predicate": "http://dbpedia.org/ontology/country",
                "variable": "country"
            }
        })
    );

    let resume = |bindings: Vec<Value>, permit: &str| {
        let response = json!({"head":{"vars":["country"]}, "results":{"bindings":bindings}});
        let reply = Reply {
            id: request.id.clone(),
            value: Value::String(response.to_string()),
        };
        start.resume(&program, &mut no_reads, reply, permit)
    };
    let germany = "http://dbpedia.org/resource/Germany";
    let row = json!({"country":{"type":"uri","value":germany}});
    assert!(resume(vec![row.clone()], "https://other.test/").is_err());
    let literal = json!({"country":{"type":"literal","value":"Germany"}});
    for (rows, reason) in [
        (vec![literal], "IRI bindings"),
        (vec![json!({})], "fully bound SELECT row"),
        (vec![row.clone(); 6], "too many SELECT bindings"),
    ] {
        let error = resume(rows, ENDPOINT).unwrap_err();
        assert!(error.contains(reason), "{error}");
    }
    // Check the raw binding limit before collapsing duplicate memberships.
    let done = resume(vec![row; 5], ENDPOINT).unwrap();
    assert_eq!(done.accepted(), 1);
    assert_eq!(
        done.result().unwrap(),
        &json!({"columns":["?country"], "rows":[[{"iri":germany}]]})
    );
    done.replay(&program, &mut no_reads).unwrap();
}
