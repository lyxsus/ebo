//! The Ebo database answers like Oxigraph, through the server.
use oxigraph::{
    io::{RdfFormat, RdfParser},
    model::{Term, vocab::xsd},
    sparql::{QueryResults, SparqlEvaluator},
    store::Store,
};
use sparesults::{QueryResultsFormat, QueryResultsParser, SliceQueryResultsParserOutput};
use std::{
    fmt::Write as _,
    io::{BufRead, BufReader},
    process::{Child, Command, Stdio},
};

const BIN: &str = env!("CARGO_BIN_EXE_ebo-db");
const PREFIX: &str = "PREFIX : <http://ex/> PREFIX xsd: <http://www.w3.org/2001/XMLSchema#> ";

/// A small social graph with every kind of term, spread over three graphs.
fn dataset() -> String {
    let mut seed = 7u64;
    let mut next = move |n: u64| {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (seed >> 33) % n
    };
    let mut out = String::new();
    let mut quad = |s: &str, p: &str, o: &str, g: &str| {
        let _ = writeln!(out, "{s} <http://ex/{p}> {o} {g} .");
    };
    let person = |i: u64| format!("<http://ex/p{i}>");
    let typed = |text: String, datatype: &str| {
        format!("\"{text}\"^^<http://www.w3.org/2001/XMLSchema#{datatype}>")
    };
    for i in 0..60 {
        let s = person(i);
        let kind = ["Person", "Robot"][usize::from(i % 7 == 0)];
        quad(&s, "type", &format!("<http://ex/{kind}>"), "");
        let name = ["Ann", "Bo", "Cy", "Dee", "Éa", "Fil"][next(6) as usize];
        match i % 4 {
            0 => quad(&s, "name", &format!("\"{name}\"@en"), ""),
            1 => quad(&s, "name", &format!("\"{name} {i}\""), ""),
            2 => quad(&s, "name", &format!("\"{name}\"@fr"), ""),
            _ => quad(&s, "name", &format!("\"{name}\""), ""),
        }
        if i % 5 != 0 {
            quad(
                &s,
                "age",
                &typed((18 + next(40)).to_string(), "integer"),
                "",
            );
        }
        quad(
            &s,
            "score",
            &typed(format!("{}.{}", next(20), 1 + next(9)), "decimal"),
            "",
        );
        if i % 3 == 0 {
            quad(&s, "rate", &typed(format!("{}.5E0", next(9)), "double"), "");
        }
        quad(
            &s,
            "active",
            &typed((next(2) == 0).to_string(), "boolean"),
            "",
        );
        let born = format!(
            "19{:02}-{:02}-{:02}T{:02}:30:00Z",
            50 + next(50),
            1 + next(12),
            1 + next(28),
            next(24)
        );
        quad(&s, "born", &typed(born, "dateTime"), "");
        for _ in 0..next(4) {
            quad(&s, "knows", &person(next(60)), "");
        }
        if i < 20 {
            let g = format!("<http://ex/g{}>", i % 2);
            quad(&s, "likes", &person(next(20)), &g);
            quad(&s, "rank", &typed(next(5).to_string(), "integer"), &g);
        }
    }
    for (i, value) in ["8.0", "0.0", "-0.5"].iter().enumerate() {
        quad(
            &format!("<http://ex/z{i}>"),
            "zero",
            &typed((*value).into(), "decimal"),
            "",
        );
    }
    quad(
        "<http://ex/p1>",
        "big",
        &typed("9007199254740993".into(), "integer"),
        "",
    );
    quad(
        "<http://ex/p2>",
        "big",
        &typed("123456789012345678".into(), "integer"),
        "",
    );
    quad("<http://ex/p3>", "big", &typed("7".into(), "integer"), "");
    quad("<http://ex/p4>", "odd", "\"x\"^^<http://ex/unit>", "");
    quad("<http://ex/p5>", "odd", &typed("abc".into(), "integer"), "");
    quad("_:a", "about", "<http://ex/p1>", "");
    quad("_:a", "note", "_:b", "");
    quad("_:b", "text", "\"deep\"", "");
    for i in 0..5 {
        quad(
            &format!("<http://ex/c{i}>"),
            "next",
            &format!("<http://ex/c{}>", i + 1),
            "",
        );
    }
    quad("<http://ex/c5>", "next", "<http://ex/c0>", "");
    out
}

/// Queries whose answers must be equal as multisets. `=` marks a fixed order.
const QUERIES: &[&str] = &[
    "=SELECT DISTINCT ?a { ?s :age ?a } ORDER BY STR(?a)",
    "=SELECT DISTINCT ?a { ?s :age ?a } ORDER BY DESC(CONCAT(STR(?a), \"x\"))",
    "SELECT ?a { ?s :age ?a FILTER(STR(?a) < \"3\") }",
    "SELECT * { ?s :knows ?o }",
    "SELECT * { :p1 ?p ?o }",
    "SELECT * { ?s ?p :p3 }",
    "SELECT * { ?s :age ?a . ?s :name ?n . ?s :knows ?f . ?f :age ?b }",
    "SELECT * { ?a :knows ?b . ?b :knows ?c . ?c :knows ?a }",
    "SELECT * { ?s :knows ?s }",
    "SELECT * { ?s :type :Person OPTIONAL { ?s :age ?a } }",
    "SELECT * { ?s :type :Robot OPTIONAL { ?s :knows ?f OPTIONAL { ?f :age ?a } } }",
    "SELECT * { ?s :type :Person OPTIONAL { ?s :age ?a FILTER(?a > 40) } }",
    "SELECT * { { ?s :age ?x } UNION { ?s :score ?x } }",
    "SELECT * { ?s :type :Person MINUS { ?s :age ?a } }",
    "SELECT * { ?s :age ?a MINUS { ?x :age ?b } }",
    "SELECT * { ?s :age ?a FILTER(?a >= 30 && ?a < 45) }",
    "SELECT * { ?s :age ?a FILTER(?a = 30 || ?a != ?a || !(?a > 20)) }",
    "SELECT * { ?s :score ?v FILTER(?v > 9.5) }",
    "SELECT * { ?s :rate ?v FILTER(?v <= 4) }",
    "SELECT * { ?s :born ?d FILTER(?d < \"1975-01-01T00:00:00Z\"^^xsd:dateTime) }",
    "SELECT * { ?s :active ?v FILTER(?v) }",
    "SELECT * { ?s :active ?v FILTER(?v = false) }",
    "SELECT * { ?s :name ?n FILTER(?n = \"Bo\") }",
    "SELECT * { ?s :name ?n FILTER(?n < \"Cy\") }",
    "SELECT * { ?s :name ?n FILTER(LANG(?n) = \"en\") }",
    "SELECT * { ?s :name ?n FILTER(LANGMATCHES(LANG(?n), \"*\")) }",
    "SELECT * { ?s :name ?n FILTER(REGEX(?n, \"^[ab]\", \"i\")) }",
    "SELECT * { ?s :name ?n FILTER(CONTAINS(?n, \"e\") || STRSTARTS(?n, \"C\") || STRENDS(?n, \"9\")) }",
    "SELECT * { ?s :big ?v FILTER(?v > 9007199254740992) }",
    "SELECT * { ?s :big ?v FILTER(?v = 7) }",
    "SELECT * { ?s :odd ?v FILTER(?v = \"x\"^^<http://ex/unit>) }",
    "SELECT * { ?s :odd ?v FILTER(?v != 3) }",
    "SELECT * { ?s ?p ?v FILTER(isNumeric(?v) && ?v > 18.5) }",
    "SELECT * { ?s :knows ?o FILTER(?s IN (:p1, :p2, :p3)) }",
    "SELECT * { ?s :type :Person FILTER EXISTS { ?s :knows ?f . ?f :type :Robot } }",
    "SELECT * { ?s :type :Person FILTER NOT EXISTS { ?s :knows ?f } }",
    "SELECT * { ?s :age ?a FILTER EXISTS { ?s :knows ?f . ?f :age ?b FILTER(?b > ?a) } }",
    "SELECT * { ?s :age ?a FILTER(BOUND(?a) && (?a > 50 || EXISTS { ?s :rate ?r })) }",
    "SELECT ?s (?a + 1 AS ?b) (?a * 2.5 AS ?c) (?a - 100 AS ?d) (?a / 4 AS ?e) (-?a AS ?f) { ?s :age ?a }",
    "SELECT ?s (?v + ?r AS ?t) (?r * 3 AS ?u) { ?s :score ?v ; :rate ?r }",
    "SELECT ?n (STRLEN(?n) AS ?l) (UCASE(?n) AS ?u) (LCASE(?n) AS ?w) (SUBSTR(?n, 2, 2) AS ?x) { ?s :name ?n }",
    "SELECT (CONCAT(?n, \"-\", ?n) AS ?c) (STRBEFORE(?n, \" \") AS ?b) (STRAFTER(?n, \" \") AS ?a) { ?s :name ?n }",
    "SELECT (REPLACE(?n, \"([ae])\", \"<$1>\") AS ?r) (ENCODE_FOR_URI(?n) AS ?e) { ?s :name ?n }",
    "SELECT (STR(?s) AS ?t) (IRI(CONCAT(STR(?s), \"/x\")) AS ?i) (DATATYPE(?v) AS ?d) { ?s :score ?v }",
    "SELECT (STRLANG(\"a\", \"en\") AS ?a) (STRDT(\"5\", xsd:integer) AS ?b) (LANG(?n) AS ?l) { ?s :name ?n }",
    "SELECT (ABS(?v - 10) AS ?a) (CEIL(?v) AS ?c) (FLOOR(?v) AS ?f) (ROUND(?v) AS ?r) { ?s :score ?v }",
    "SELECT (YEAR(?d) AS ?y) (MONTH(?d) AS ?m) (DAY(?d) AS ?a) (HOURS(?d) AS ?h) (MINUTES(?d) AS ?i) (TZ(?d) AS ?z) { ?s :born ?d }",
    "SELECT (xsd:integer(?v) AS ?i) (xsd:double(?v) AS ?d) (xsd:string(?v) AS ?t) (xsd:boolean(?v) AS ?b) { ?s :score ?v }",
    "SELECT ?s (IF(?a > 30, \"old\", \"young\") AS ?w) (COALESCE(?r, ?a, 0) AS ?c) { ?s :age ?a OPTIONAL { ?s :rate ?r } }",
    "SELECT ?s (isIRI(?o) AS ?i) (isBlank(?o) AS ?b) (isLiteral(?o) AS ?l) (sameTerm(?o, :p1) AS ?t) { ?s ?p ?o FILTER(isBlank(?s)) }",
    "SELECT * { ?s ?p ?o FILTER(CONTAINS(?o, \"e\")) }",
    "SELECT * { ?s ?p ?o FILTER(STRSTARTS(?o, \"B\") || STRENDS(?o, \"9\")) }",
    "SELECT * { ?s ?p ?o FILTER(!REGEX(?o, \"^a\", \"i\")) }",
    "SELECT * { ?s ?p ?o FILTER(LANG(?o) = \"\") }",
    "SELECT * { ?s ?p ?o FILTER(LANG(?o) = \"fr\") }",
    "SELECT * { ?s ?p ?o FILTER(isIRI(?o) || isBLANK(?s)) }",
    "SELECT * { ?s ?p ?o FILTER(isLITERAL(?o) && ?o != \"nobody\") }",
    "SELECT * { ?s :name ?n FILTER(?n != \"Bo\" && ?n < \"Zz\") }",
    "SELECT * { ?s :age ?a OPTIONAL { ?s :nothing ?x } FILTER(!CONTAINS(?x, \"a\")) }",
    "SELECT ?s (!(?d = \"x\") AS ?a) (?d != \"x\" AS ?b) (IF(?d != \"x\", YEAR(?d), 0) AS ?y) { ?s :born ?d }",
    "SELECT * { ?s ?p ?o FILTER(CONTAINS(STR(?o), \"ex/p1\")) }",
    "SELECT * { ?s ?p ?o FILTER(CONTAINS(STR(?o), \"1\")) }",
    "SELECT * { ?s ?p ?o FILTER(!STRSTARTS(STR(?o), \"http\")) }",
    "SELECT * { ?s ?p ?o FILTER(STRENDS(STR(?o), \"00\")) }",
    "SELECT * { ?s ?p ?o FILTER(REGEX(STR(?o), \"^[12][0-9]$\")) }",
    "SELECT * { ?s ?p ?o FILTER(CONTAINS(?o, \"deep\") || CONTAINS(?o, \"Ann\")) }",
    "SELECT * { ?s ?p ?o FILTER(!CONTAINS(?o, \"Dee \")) }",
    "SELECT * { ?s ?p ?o FILTER(STRSTARTS(?o, \"Fil\")) }",
    "SELECT * { ?s :type :Person OPTIONAL { ?s :knows ?o } { SELECT ?o ?a { ?o :age ?a } } }",
    "SELECT * { ?s :type :Person OPTIONAL { ?s :knows ?o } OPTIONAL { ?s :age ?a } { SELECT ?o ?a { ?o :age ?a } } }",
    "SELECT * { ?s :type :Person OPTIONAL { ?s :knows ?o } OPTIONAL { ?s :age ?a } MINUS { ?o :age ?a } }",
    "SELECT * { GRAPH ?g { ?s :knows ?o MINUS { ?x :knows ?y } } }",
    "SELECT * { VALUES ?v { 1 :p1 } ?v :knows? ?v }",
    "SELECT * { VALUES ?v { 1 :p1 } ?v :knows* ?w }",
    "SELECT (xsd:string(1.50) AS ?a) (xsd:string(\"0E1\"^^xsd:double) AS ?b) (xsd:string(\"1\"^^xsd:boolean) AS ?c) {}",
    "SELECT (COUNT(*) AS ?n) { ?s ?p ?o }",
    "SELECT (COUNT(*) AS ?n) { ?s :nothing ?o }",
    "SELECT (COUNT(DISTINCT ?o) AS ?n) (COUNT(DISTINCT *) AS ?m) { ?s :knows ?o }",
    "SELECT ?s (COUNT(?o) AS ?n) { ?s :knows ?o } GROUP BY ?s",
    "SELECT ?s (COUNT(?f) AS ?n) { ?s :type :Person OPTIONAL { ?s :knows ?f } } GROUP BY ?s",
    "SELECT ?t (SUM(?a) AS ?s) (AVG(?a) AS ?v) (MIN(?a) AS ?l) (MAX(?a) AS ?h) { ?x :type ?t ; :age ?a } GROUP BY ?t",
    "SELECT ?t (SUM(?a) AS ?s) (AVG(?a) AS ?v) { ?x :type ?t ; :score ?a } GROUP BY ?t",
    "SELECT (SUM(?a) AS ?s) (MIN(?a) AS ?l) (MAX(?a) AS ?h) { ?x :rate ?a }",
    "SELECT (SUM(?a) AS ?s) (AVG(?a) AS ?v) { ?x :zero ?a }",
    "SELECT ?x (SUM(?a) AS ?s) { ?x :zero ?a } GROUP BY ?x",
    "SELECT (MIN(?n) AS ?l) (MAX(?n) AS ?h) (MIN(?d) AS ?e) { ?x :name ?n ; :born ?d }",
    "SELECT (SUM(?a) AS ?s) (AVG(?a) AS ?v) (MIN(?a) AS ?m) { ?x :nothing ?a }",
    "SELECT ?t (COUNT(*) AS ?n) { ?x :type ?t ; :knows ?y } GROUP BY ?t HAVING (COUNT(*) > 5)",
    "SELECT ?y (COUNT(*) AS ?n) { ?x :born ?d } GROUP BY (YEAR(?d) AS ?y)",
    "SELECT (GROUP_CONCAT(?n; SEPARATOR=\",\") AS ?c) { :p1 :name ?n }",
    "SELECT DISTINCT ?n { ?s :name ?n }",
    "SELECT DISTINCT ?t ?b { ?s :type ?t ; :active ?b }",
    "=SELECT ?s ?a { ?s :age ?a } ORDER BY ?a ?s",
    "=SELECT ?s ?a { ?s :age ?a } ORDER BY DESC(?a) ?s LIMIT 7 OFFSET 3",
    "=SELECT ?s ?n { ?s :name ?n FILTER(LANG(?n) = \"\") } ORDER BY ?n ?s",
    "=SELECT ?s ?v { ?s :score ?v } ORDER BY (?v * -1) ?s LIMIT 10",
    "=SELECT ?s ?d { ?s :born ?d } ORDER BY ?d ?s",
    "=SELECT ?s ?a { ?s :type :Person OPTIONAL { ?s :age ?a } } ORDER BY ?a ?s",
    "=SELECT ?s (STR(?s) AS ?t) { ?s :type ?k } ORDER BY DESC(?t)",
    "SELECT ?s ?n { { SELECT ?s (COUNT(?f) AS ?n) { ?s :knows ?f } GROUP BY ?s } ?s :type :Robot }",
    "SELECT * { ?s :age ?a { SELECT (MAX(?x) AS ?a) { ?y :age ?x } } }",
    "SELECT * { VALUES ?s { :p1 :p2 :p99 } ?s :name ?n }",
    "SELECT * { VALUES (?s ?n) { (:p1 UNDEF) (UNDEF \"Bo\") } ?s :name ?n }",
    "SELECT * { ?s :name ?n . VALUES ?s { :p3 :p4 } }",
    "SELECT * { ?s :age ?a BIND(?a * 2 AS ?d) ?t :age ?d }",
    "SELECT * { ?s :age ?a OPTIONAL { ?s :nothing ?x } OPTIONAL { ?t :age ?x } FILTER(?s = :p1) }",
    "SELECT * { :p1 :knows+ ?x }",
    "SELECT * { ?x :knows+ :p1 }",
    "SELECT * { :c0 :next* ?x }",
    "SELECT * { :c2 :next? ?x }",
    "SELECT * { ?x :next+ ?x }",
    "SELECT * { :p1 :knows/:knows ?x }",
    "SELECT * { :p1 ^:knows ?x }",
    "SELECT * { :p1 (:knows|^:knows)+ ?x }",
    "SELECT * { ?x :knows/:name \"Ann\"@en }",
    "SELECT * { :p1 !(:knows|:type) ?x }",
    "SELECT * { ?s :type :Robot ; :knows* ?x }",
    "SELECT * { ?a :next* ?b }",
    "SELECT * { GRAPH ?g { ?s :likes ?o } }",
    "SELECT * { GRAPH :g0 { ?s ?p ?o } }",
    "SELECT * { ?s :age ?a . GRAPH ?g { ?s :rank ?r } }",
    "SELECT * { GRAPH ?g {} }",
    "SELECT * { GRAPH ?g { ?s :likes ?o OPTIONAL { ?o :rank ?r } } }",
    "SELECT ?g (COUNT(*) AS ?n) { GRAPH ?g { ?s ?p ?o } } GROUP BY ?g",
    "SELECT * { ?s :likes ?o }",
    "SELECT * FROM :g0 FROM :g1 { ?s ?p ?o }",
    "SELECT * FROM NAMED :g1 { GRAPH ?g { ?s :rank ?r } }",
    "SELECT * FROM :g0 FROM NAMED :g1 { ?s :rank ?r GRAPH ?g { ?s2 :rank ?r } }",
    "ASK { :p1 :type :Person }",
    "ASK { :p1 :type :Cat }",
    "CONSTRUCT { ?o :knownBy ?s . [] :saw ?s } WHERE { ?s :knows ?o }",
    "CONSTRUCT WHERE { ?s :age ?a }",
    "DESCRIBE :p1",
    "DESCRIBE ?s WHERE { ?s :about :p1 }",
];

struct Server {
    child: Child,
    url: String,
}
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
impl Server {
    fn start(dir: &std::path::Path) -> Self {
        Self::start_with(dir, &[])
    }
    fn start_with(dir: &std::path::Path, options: &[&str]) -> Self {
        let mut child = Command::new(BIN)
            .args(["serve".as_ref(), dir.as_os_str()])
            .args(["--port", "0", "--workers", "2", "--writable"])
            .args(options)
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut lines = BufReader::new(child.stderr.take().unwrap()).lines();
        let url = lines
            .by_ref()
            .map(Result::unwrap)
            .find(|l| l.starts_with("http://"))
            .expect("the server did not start");
        std::thread::spawn(move || lines.for_each(drop));
        Self { child, url }
    }
    fn send(&self, kind: &str, body: &str) -> Result<(String, Vec<u8>), String> {
        let request = ureq::post(&self.url)
            .set("Content-Type", &format!("application/sparql-{kind}"))
            .set(
                "Accept",
                "application/sparql-results+json, application/n-triples",
            );
        match request.send_string(body) {
            Ok(response) => {
                let media = response.content_type().to_owned();
                let mut bytes = vec![];
                std::io::Read::read_to_end(&mut response.into_reader(), &mut bytes).unwrap();
                Ok((media, bytes))
            }
            Err(ureq::Error::Status(code, r)) => {
                Err(format!("{code}: {}", r.into_string().unwrap_or_default()))
            }
            Err(e) => Err(e.to_string()),
        }
    }
}

/// A term as compared here: blank node labels differ between stores, and so
/// may the spelling of a computed floating point number.
fn show(term: &Term) -> String {
    match term {
        Term::BlankNode(_) => "_".into(),
        Term::Literal(l) if [xsd::DOUBLE, xsd::FLOAT, xsd::DECIMAL].contains(&l.datatype()) => {
            let n: f64 = l.value().parse().unwrap_or(f64::NAN);
            format!("{n:.9e} {}", l.datatype())
        }
        t => t.to_string(),
    }
}

fn graph_rows(bytes: &[u8]) -> Vec<String> {
    let mut rows: Vec<String> = RdfParser::from_format(RdfFormat::NTriples)
        .for_slice(bytes)
        .map(|q| {
            let q = q.unwrap();
            format!(
                "{} {} {}",
                show(&q.subject.into()),
                q.predicate,
                show(&q.object)
            )
        })
        .collect();
    rows.sort();
    rows
}

fn ours(server: &Server, query: &str) -> Result<Vec<String>, String> {
    let (media, bytes) = server.send("query", query)?;
    if media == "application/n-triples" {
        return Ok(graph_rows(&bytes));
    }
    let parsed = QueryResultsParser::from_format(QueryResultsFormat::Json)
        .for_slice(&bytes)
        .map_err(|e| e.to_string())?;
    Ok(match parsed {
        SliceQueryResultsParserOutput::Boolean(b) => vec![b.to_string()],
        SliceQueryResultsParserOutput::Solutions(rows) => rows
            .map(|row| {
                let mut cells: Vec<String> = row
                    .unwrap()
                    .iter()
                    .map(|(v, t)| format!("{v}={}", show(t)))
                    .collect();
                cells.sort();
                cells.join(" ")
            })
            .collect(),
    })
}

fn theirs(store: &Store, query: &str) -> Vec<String> {
    let results = SparqlEvaluator::new()
        .parse_query(query)
        .unwrap()
        .on_store(store)
        .execute()
        .unwrap();
    match results {
        QueryResults::Boolean(b) => vec![b.to_string()],
        QueryResults::Solutions(rows) => rows
            .map(|row| {
                let mut cells: Vec<String> = row
                    .unwrap()
                    .iter()
                    .map(|(v, t)| format!("{v}={}", show(t)))
                    .collect();
                cells.sort();
                cells.join(" ")
            })
            .collect(),
        QueryResults::Graph(triples) => {
            let mut rows: Vec<String> = triples
                .map(|t| {
                    let t = t.unwrap();
                    format!(
                        "{} {} {}",
                        show(&t.subject.into()),
                        t.predicate,
                        show(&t.object)
                    )
                })
                .collect();
            rows.sort();
            rows
        }
    }
}

fn differences(server: &Server, store: &Store, queries: &[&str]) -> Vec<String> {
    let mut wrong = vec![];
    for q in queries {
        let (ordered, q) = q.strip_prefix('=').map_or((false, *q), |q| (true, q));
        let text = format!("{PREFIX}{q}");
        let mut expected = theirs(store, &text);
        match ours(server, &text) {
            Err(e) => wrong.push(format!("{q}\n  {e}")),
            Ok(mut found) => {
                if !ordered {
                    expected.sort();
                    found.sort();
                }
                if expected != found {
                    let missing: Vec<_> = expected.iter().filter(|r| !found.contains(r)).collect();
                    let extra: Vec<_> = found.iter().filter(|r| !expected.contains(r)).collect();
                    wrong.push(format!(
                        "{q}\n  {} rows, expected {}\n  missing {:?}\n  extra {:?}",
                        found.len(),
                        expected.len(),
                        &missing[..missing.len().min(3)],
                        &extra[..extra.len().min(3)]
                    ));
                }
            }
        }
    }
    wrong
}

#[test]
fn answers_like_oxigraph() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("data.nq");
    let text = dataset();
    std::fs::write(&data, &text).unwrap();
    let dir = temp.path().join("db");
    let import = Command::new(BIN)
        .arg("import")
        .args([&dir, &data])
        .output()
        .unwrap();
    assert!(import.status.success(), "{import:?}");
    let store = Store::new().unwrap();
    store
        .load_from_reader(RdfFormat::NQuads, text.as_bytes())
        .unwrap();
    let server = Server::start(&dir);
    let wrong = differences(&server, &store, QUERIES);
    assert!(
        wrong.is_empty(),
        "{} differ:\n{}",
        wrong.len(),
        wrong.join("\n")
    );

    // Oxigraph differs from the specification on some of these.
    let own = [
        (
            "SELECT ?x { :nowhere :knows* ?x }",
            "?x=<http://ex/nowhere>",
        ),
        (
            "SELECT ?x { ?x :knows? :nowhere }",
            "?x=<http://ex/nowhere>",
        ),
        (
            "SELECT (STR(STRDT(\"b\", xsd:string) = \"b\") AS ?x) {}",
            "?x=\"true\"",
        ),
        ("SELECT (STR(xsd:double(\"-INF\")) AS ?x) {}", "?x=\"-INF\""),
        (
            "BASE <http://ex/a/b> SELECT (STR(IRI(\"../c#d\")) AS ?x) {}",
            "?x=\"http://ex/c#d\"",
        ),
    ];
    for query in [
        "SELECT * { GRAPH ?g { FILTER(BOUND(?g)) } }",
        "SELECT * { GRAPH ?g { ?s ?p ?o OPTIONAL { ?s ?p ?g } } }",
        "SELECT * { GRAPH :nowhere { VALUES ?x { 1 } } }",
    ] {
        let query = format!("{PREFIX}{query}");
        assert!(ours(&server, &query).unwrap().is_empty(), "{query}");
    }
    for (query, expected) in own {
        let query = format!("{PREFIX}{query}");
        assert_eq!(ours(&server, &query).unwrap(), [expected], "{query}");
    }

    // Behaviour that Oxigraph cannot be compared on.
    for (query, expected) in [
        (
            "SELECT ?x { BIND(UUID() AS ?u) FILTER(isIRI(?u)) BIND(STRLEN(STR(?u)) AS ?x) }",
            "?x=\"45\"",
        ),
        (
            "SELECT ?x { VALUES ?v { 1 2 } BIND(BNODE(\"a\") AS ?b) BIND(BNODE(\"a\") AS ?c) FILTER(sameTerm(?b, ?c)) } ORDER BY ?v LIMIT 1",
            "",
        ),
        (
            "SELECT (COUNT(DISTINCT ?r) AS ?x) { VALUES ?v { 1 2 3 } BIND(RAND() AS ?r) }",
            "?x=\"3\"",
        ),
        (
            "SELECT (BOUND(?f) AS ?x) { BIND(:nothing(1) AS ?f) }",
            "?x=\"false\"",
        ),
    ] {
        let query = format!("{PREFIX}{query}");
        let rows = ours(&server, &query).unwrap();
        if expected.is_empty() {
            assert_eq!(rows.len(), 1, "{query}");
        } else {
            assert!(
                rows.len() == 1 && rows[0].starts_with(expected),
                "{query}: {rows:?}"
            );
        }
    }

    let updates = [
        "INSERT DATA { :new :name \"Zed\" ; :age 99 . GRAPH :g2 { :new :likes :p1 } }",
        "DELETE DATA { :p1 :type :Person }",
        "DELETE { ?s :active ?v } INSERT { ?s :enabled ?v } WHERE { ?s :active ?v }",
        "DELETE WHERE { ?s :knows ?o }",
        "WITH :g0 DELETE { ?s :rank ?r } INSERT { ?s :level ?r } WHERE { ?s :rank ?r }",
        "INSERT { GRAPH :copy { ?s :age ?a } } WHERE { ?s :age ?a FILTER(?a > 40) }",
        "CLEAR GRAPH :g1",
        "DROP NAMED ; INSERT DATA { :after :drop 1 }",
    ];
    let checks = [
        "SELECT * { ?s ?p ?o }",
        "SELECT * { GRAPH ?g { ?s ?p ?o } }",
    ];
    for update in updates {
        let text = format!("{PREFIX}{update}");
        server.send("update", &text).unwrap();
        SparqlEvaluator::new()
            .parse_update(&text)
            .unwrap()
            .on_store(&store)
            .execute()
            .unwrap();
        let wrong = differences(&server, &store, &checks);
        assert!(wrong.is_empty(), "after {update}:\n{}", wrong.join("\n"));
    }
    // Updates are on disk.
    drop(server);
    let server = Server::start(&dir);
    let wrong = differences(&server, &store, &checks);
    assert!(wrong.is_empty(), "after a restart:\n{}", wrong.join("\n"));
}

/// Repeatable numbers below `n`.
fn dice(mut seed: u64) -> impl FnMut(u64) -> u64 {
    move |n| {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (seed >> 33) % n
    }
}

/// Every quad of the store, sorted.
fn everything(server: &Server) -> Vec<String> {
    let mut rows = ours(server, "SELECT * { ?s ?p ?o }").unwrap();
    rows.extend(ours(server, "SELECT * { GRAPH ?g { ?s ?p ?o } }").unwrap());
    rows.sort();
    rows
}

#[test]
fn random_edits_equal_a_store_built_at_once() {
    let checks = [
        "SELECT * { ?s ?p ?o }",
        "SELECT * { GRAPH ?g { ?s ?p ?o } }",
        "SELECT (COUNT(*) AS ?n) { ?s ?p ?o }",
        "SELECT ?g (COUNT(*) AS ?n) { GRAPH ?g { ?s ?p ?o } } GROUP BY ?g",
        "SELECT * { :s1 ?p ?o }",
        "SELECT * { ?s ?p :s2 . ?s :p1 ?o }",
        "=SELECT DISTINCT ?o { { ?s ?p ?o } UNION { GRAPH ?g { ?s ?p ?o } } FILTER(isLiteral(?o)) } ORDER BY STR(?o) DATATYPE(?o) LANG(?o)",
        "=SELECT DISTINCT ?o { ?s :p0 ?o FILTER(isIRI(?o)) } ORDER BY ?o",
        "SELECT * { ?s ?p ?o FILTER(?o < \"text 5\") }",
        "SELECT * { ?s ?p ?o FILTER(CONTAINS(?o, \"ext 1\")) }",
        "SELECT * { ?s ?p ?o FILTER(?o >= \"2020-01-05\"^^xsd:date) }",
        "SELECT ?s ?x { ?s :p1/:p2* ?x }",
        "ASK { GRAPH :g1 { ?s ?p ?o } }",
        "SELECT * { GRAPH :g1 { :s1 ?p ?o } }",
        "SELECT * { GRAPH :g4 { ?s :p1 ?o } }",
        "SELECT * { GRAPH :g2 { ?s ?p :s2 } }",
        "SELECT * { GRAPH ?g { :s1 ?p ?o } }",
        "SELECT * { GRAPH ?g { ?s :p1 :s2 } }",
        "SELECT * { ?s :p1 ?o . GRAPH ?g { ?o ?p ?x } }",
        "SELECT * { GRAPH ?g { ?s :p1 ?o OPTIONAL { ?o :p2 ?x } } }",
        "SELECT * { GRAPH ?g { ?s :p1 ?o MINUS { ?s :p2 ?y } } }",
        "SELECT ?g ?s (COUNT(*) AS ?n) { GRAPH ?g { ?s :p3 ?o } } GROUP BY ?g ?s",
        "SELECT DISTINCT * FROM :g0 FROM :g3 { ?s :p1 ?o }",
        "SELECT * { ?s ?p <<( ?a ?b ?c )>> }",
        "SELECT * { GRAPH ?g { ?s ?p <<( :s1 ?b ?c )>> } }",
        "SELECT * { ?s ?p <<( ?a ?b <<( ?d ?e ?f )>> )>> }",
        "SELECT (isTRIPLE(?o) AS ?i) (SUBJECT(?o) AS ?a) (OBJECT(?o) AS ?c) { ?s :p0 ?o }",
        "=SELECT DISTINCT ?o { ?s :p0 ?o FILTER(isTRIPLE(?o)) } ORDER BY ?o",
    ];
    // The store keeps named graphs in one of two ways, by how many there are.
    // The same edits must give the same answers either way and when mixed.
    let programs = tempfile::tempdir().unwrap();
    let database = concat!(env!("CARGO_MANIFEST_DIR"), "/../../integration/database");
    for few in ["0", "3"] {
        let dir = programs.path().join(few);
        std::fs::create_dir(&dir).unwrap();
        for file in std::fs::read_dir(database).unwrap() {
            let file = file.unwrap();
            let mut text = std::fs::read_to_string(file.path()).unwrap();
            if file.file_name() == "store.ebo" {
                assert!(text.contains("pub FEW = 16."));
                text = text.replace("pub FEW = 16.", &format!("pub FEW = {few}."));
            }
            std::fs::write(dir.join(file.file_name()), text).unwrap();
        }
    }
    // A small log goes into files every few commits, a large one never does.
    for (limit, seed, few) in [
        ("1500", 11, ""),
        ("1000000000", 12, ""),
        ("1500", 13, "0"),
        ("1500", 14, "3"),
    ] {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("db");
        let program = programs.path().join(few);
        let program = program.to_str().unwrap();
        let mut options = vec!["--log-limit", limit];
        if !few.is_empty() {
            options.extend(["--program", program]);
        }
        let mut server = Server::start_with(&dir, &options);
        let store = Store::new().unwrap();
        let mut next = dice(seed);
        for round in 0..150 {
            let mut edits = vec![];
            for _ in 0..=next(3) {
                let mut quads = String::new();
                for _ in 0..=next(if round % 40 == 0 { 400 } else { 6 }) {
                    let object = match next(9) {
                        0 => format!("{}", next(9)),
                        1 => format!("\"text {}\"", next(40)),
                        2 => format!("\"text {}\"@en", next(9)),
                        3 => format!("\"2020-01-0{}\"^^xsd:date", 1 + next(9)),
                        4 => format!("{}.5", next(9)),
                        5 => "true".to_owned(),
                        6 => match next(3) {
                            0 => format!("<<( :s{} :p{} {} )>>", next(3), next(4), next(3)),
                            1 => format!("<<( :s{} :p1 \"text {}\" )>>", next(3), next(3)),
                            _ => format!("<<( :s1 :p2 <<( :s{} :p3 :s2 )>> )>>", next(3)),
                        },
                        _ => format!(":s{}", next(12)),
                    };
                    let quad = format!(":s{} :p{} {object} .", next(12), next(4));
                    match next(9) {
                        n @ 0..=4 => {
                            let _ = write!(quads, "GRAPH :g{n} {{ {quad} }} ");
                        }
                        _ => quads += &quad,
                    }
                }
                edits.push(match next(12) {
                    0..=5 => format!("INSERT DATA {{ {quads} }}"),
                    6..=9 => format!("DELETE DATA {{ {quads} }}"),
                    10 => format!("DELETE WHERE {{ :s{} ?p ?o }}", next(12)),
                    _ => match next(4) {
                        0 => "CLEAR DEFAULT".into(),
                        1 => "CLEAR SILENT GRAPH :g1".into(),
                        2 => "INSERT { ?o :back ?s } WHERE { ?s :p1 ?o FILTER(isIRI(?o)) }".into(),
                        _ => "DELETE { ?s ?p ?o } INSERT { GRAPH :g1 { ?s ?p ?o } } WHERE { ?s ?p ?o FILTER(isLiteral(?o)) }".into(),
                    },
                });
            }
            let text = format!("{PREFIX}{}", edits.join(" ; "));
            server.send("update", &text).unwrap();
            SparqlEvaluator::new()
                .parse_update(&text)
                .unwrap()
                .on_store(&store)
                .execute()
                .unwrap();
            if round % 20 == 19 {
                // Killed without warning, and what it confirmed is there.
                drop(server);
                server = Server::start_with(&dir, &options);
            }
            if round % 5 == 4 {
                let wrong = differences(&server, &store, &checks);
                assert!(wrong.is_empty(), "round {round}:\n{}", wrong.join("\n"));
            }
        }
        // The same quads imported at once, and the store written again.
        let before = everything(&server);
        drop(server);
        let run = |args: &[&std::ffi::OsStr]| {
            let done = Command::new(BIN).args(args).output().unwrap();
            assert!(done.status.success(), "{done:?}");
        };
        let mut dump = vec![];
        let format = oxigraph::io::RdfSerializer::from_format(RdfFormat::NQuads);
        store.dump_to_writer(format, &mut dump).unwrap();
        let file = temp.path().join("all.nq");
        std::fs::write(&file, dump).unwrap();
        let fresh = temp.path().join("fresh");
        run(&["import".as_ref(), fresh.as_ref(), file.as_ref()]);
        assert_eq!(everything(&Server::start(&fresh)), before);
        run(&["check".as_ref(), dir.as_ref()]);
        let mut compact: Vec<&std::ffi::OsStr> = vec!["compact".as_ref(), dir.as_ref()];
        if !few.is_empty() {
            compact.extend(["--program".as_ref(), std::ffi::OsStr::new(program)]);
        }
        run(&compact);
        assert_eq!(everything(&Server::start(&dir)), before);
    }
}

#[test]
fn a_killed_server_keeps_every_confirmed_commit() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join("db");
    let mut next = dice(5);
    let mut confirmed = 0;
    for _ in 0..25 {
        // Small logs, so that some kills land in the middle of a merge.
        let mut server = Server::start_with(&dir, &["--log-limit", "2000"]);
        let rows = ours(
            &server,
            &format!("{PREFIX}SELECT * {{ ?s :n ?n ; :twice ?m }}"),
        )
        .unwrap();
        // The one commit that was under way may or may not be there, but not a
        // part of it.
        let found = rows.len();
        assert!(
            found == confirmed || found == confirmed + 1,
            "{found} commits, {confirmed} confirmed"
        );
        let count = ours(&server, "SELECT (COUNT(*) AS ?n) { ?s ?p ?o }").unwrap();
        assert!(
            count[0].contains(&format!("\"{}\"", 2 * found)),
            "{count:?}"
        );
        confirmed = found;
        let (url, wait) = (server.url.clone(), next(120));
        let writer = std::thread::spawn(move || {
            let mut n = confirmed;
            loop {
                let body = format!(
                    "{PREFIX}INSERT DATA {{ :c{n} :n {n} ; :twice \"{}\" }}",
                    2 * n
                );
                let request = ureq::post(&url).set("Content-Type", "application/sparql-update");
                if request.send_string(&body).is_err() {
                    return n;
                }
                n += 1;
            }
        });
        std::thread::sleep(std::time::Duration::from_millis(wait));
        server.child.kill().unwrap();
        server.child.wait().unwrap();
        confirmed = writer.join().unwrap();
    }
    assert!(confirmed > 20, "only {confirmed} commits were made");
}
