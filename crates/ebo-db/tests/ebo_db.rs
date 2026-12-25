//! The Ebo database answers like Oxigraph, through the server.
use oxigraph::{
    io::{RdfFormat, RdfParser},
    model::{Term, vocab::xsd},
    sparql::{QueryResults, SparqlEvaluator},
    store::Store,
};
use sparesults::{QueryResultsFormat, QueryResultsParser, SliceQueryResultsParserOutput};
use std::{
    collections::{BTreeMap, BTreeSet},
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
    quad(
        "<http://ex/p6>",
        "huge",
        &typed("1.5E300".into(), "double"),
        "",
    );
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
    "SELECT * { ?s :age ?a FILTER(?a * 2 - 10 > ?a + 25) }",
    "SELECT * { ?s :score ?v FILTER(?v * 3 + 0.5 >= 20.5 || -?v < -18) }",
    "SELECT * { ?s :score ?v ; :rate ?r FILTER(?v + ?r > 12 && ?v / ?r > 2) }",
    "SELECT * { ?s ?p ?v FILTER(?v - 1 > 17) }",
    "SELECT * { ?s :age ?a ; :score ?v FILTER(?a * ?a > ?v * 100) }",
    "SELECT * { ?s :huge ?v FILTER(?v / 2 > 1 && ?v + ?v > ?v) }",
    "SELECT * { ?s :huge ?v FILTER(?v > 1.0E20) }",
    "SELECT * { ?s :score ?v FILTER(ABS(?v - 10) < 3.5) }",
    "SELECT * { ?s ?p ?v FILTER(ABS(?v) >= 40) }",
    "SELECT * { ?s ?p ?v FILTER(xsd:double(?v) > 2.5) }",
    "SELECT * { ?s :huge ?v FILTER(ABS(-?v) > 1.0E20 && xsd:double(?v) > ABS(?v) / 2) }",
    "SELECT * { ?s :name ?n FILTER(STRLEN(?n) > 3) }",
    "SELECT * { ?s ?p ?o FILTER(STRLEN(?o) <= 4) }",
    "SELECT * { ?s ?p ?o FILTER(?p != :huge && STRLEN(STR(?o)) * 2 > 40) }",
    "SELECT * { ?s :name ?n FILTER(LCASE(?n) = \"bo\") }",
    "SELECT * { ?s ?p ?o FILTER(UCASE(?o) = \"ANN\") }",
    "SELECT * { ?s ?p ?o FILTER(CONTAINS(LCASE(?o), \"b\")) }",
    "SELECT * { ?s ?p ?o FILTER(STRSTARTS(UCASE(STR(?o)), \"HTTP\")) }",
    "SELECT * { ?s :name ?n FILTER(REGEX(LCASE(?n), \"^[ab]\")) }",
    "SELECT * { ?s :age ?a FILTER(?a / 4 > 10.25) }",
    "SELECT * { ?s :score ?v FILTER(?v / 8 <= 1.5 || ?v / 3 > 6) }",
    "SELECT * { ?s ?p ?v FILTER(?v / 100 = 0.3) }",
    "SELECT * { ?s :age ?a FILTER(IF(?a > 40, ?a, 0) > 45) }",
    "SELECT * { ?s ?p ?v FILTER(IF(?v > 20, ?v / 2, ?v * 2) < 30) }",
    "SELECT * { ?s :age ?a OPTIONAL { ?s :rate ?r } FILTER(IF(?r > 3, ?r, ?a) > 30) }",
    "SELECT * { ?s :age ?a FILTER(FLOOR(?a) > 40 && CEIL(?a / 1) < 60) }",
    "SELECT * { ?s ?p ?v FILTER(ROUND(?v) > 18) }",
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
    kill_during_commits(false);
}

#[test]
fn a_killed_server_keeps_what_each_commit_derived() {
    kill_during_commits(true);
}

fn kill_during_commits(reasoning: bool) {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join("db");
    let schema = "<http://ex/K> <http://www.w3.org/2000/01/rdf-schema#subClassOf> <http://ex/L> .";
    if reasoning {
        let file = temp.path().join("schema.nt");
        std::fs::write(&file, schema).unwrap();
        let run = |args: &[&std::ffi::OsStr]| {
            let done = Command::new(BIN).args(args).output().unwrap();
            assert!(done.status.success(), "{done:?}");
        };
        run(&["import".as_ref(), dir.as_ref(), file.as_ref()]);
        let profile: [&std::ffi::OsStr; 2] = ["--profile".as_ref(), "rdfs".as_ref()];
        run(&["reason".as_ref(), dir.as_ref(), profile[0], profile[1]]);
    }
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
        // Each commit states two quads, or three with one that follows.
        let quads = if reasoning { 4 * found + 1 } else { 2 * found };
        assert!(count[0].contains(&format!("\"{quads}\"")), "{count:?}");
        confirmed = found;
        // A commit that derives takes longer.
        let (url, wait) = (server.url.clone(), next(if reasoning { 250 } else { 120 }));
        let writer = std::thread::spawn(move || {
            let mut n = confirmed;
            loop {
                let kind = if reasoning { "; a :K" } else { "" };
                let body = format!(
                    "{PREFIX}INSERT DATA {{ :c{n} :n {n} ; :twice \"{}\" {kind} }}",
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

/// The database's Ebo files in `dir`, with some constants of reason.ebo
/// changed.
fn copy_program(dir: &std::path::Path, changes: &[(&str, &str)]) {
    let database = concat!(env!("CARGO_MANIFEST_DIR"), "/../../integration/database");
    std::fs::create_dir(dir).unwrap();
    for file in std::fs::read_dir(database).unwrap() {
        let file = file.unwrap();
        let mut text = std::fs::read_to_string(file.path()).unwrap();
        if file.file_name() == "reason.ebo" {
            for (from, to) in changes {
                assert!(text.contains(from), "reason.ebo lacks {from}");
                text = text.replace(from, to);
            }
        }
        std::fs::write(dir.join(file.file_name()), text).unwrap();
    }
}

type Quad4 = [String; 4];

/// The quads that a query over both kinds of graph returns, with blank node
/// labels kept. `scope` is `?inference=false` or nothing.
fn quads(server: &Server, scope: &str) -> BTreeSet<Quad4> {
    let mut found = BTreeSet::new();
    for query in [
        "SELECT ?s ?p ?o { ?s ?p ?o }",
        "SELECT ?g ?s ?p ?o { GRAPH ?g { ?s ?p ?o } }",
    ] {
        let bytes = ureq::post(&format!("{}{scope}", server.url))
            .set("Content-Type", "application/sparql-query")
            .set("Accept", "application/sparql-results+json")
            .send_string(query)
            .unwrap()
            .into_string()
            .unwrap();
        let parsed = QueryResultsParser::from_format(QueryResultsFormat::Json)
            .for_slice(bytes.as_bytes())
            .unwrap();
        let SliceQueryResultsParserOutput::Solutions(rows) = parsed else {
            panic!("expected rows");
        };
        for row in rows {
            let row = row.unwrap();
            let cell = |name: &str| row.get(name).map_or_else(String::new, ToString::to_string);
            let quad = ["s", "p", "o", "g"].map(cell);
            assert!(found.insert(quad.clone()), "{quad:?} comes twice");
        }
    }
    found
}

type Triple3 = [String; 3];

/// A rule of a profile as the test knows it, apart from the database's.
struct Rule {
    name: &'static str,
    body: Vec<Triple3>,
    head: Triple3,
}

const RDFS: &str = "
rdfs9 ?x rdf:type ?y . ?y rdfs:subClassOf ?z => ?x rdf:type ?z
rdfs2 ?p rdfs:domain ?c . ?x ?p ?y => ?x rdf:type ?c
rdfs3 ?p rdfs:range ?c . ?x ?p ?y => ?y rdf:type ?c
rdfs5 ?x rdfs:subPropertyOf ?y . ?y rdfs:subPropertyOf ?z => ?x rdfs:subPropertyOf ?z
rdfs7 ?p rdfs:subPropertyOf ?q . ?x ?p ?y => ?x ?q ?y
rdfs11 ?x rdfs:subClassOf ?y . ?y rdfs:subClassOf ?z => ?x rdfs:subClassOf ?z
";

/// The OWL 2 RL rules that need no list, without those that copy facts between
/// equal things. `clash` is a contradiction.
const OWL: &str = "
scm-cls ?c rdf:type owl:Class => ?c rdfs:subClassOf ?c
scm-cls ?c rdf:type owl:Class => ?c owl:equivalentClass ?c
scm-cls ?c rdf:type owl:Class => ?c rdfs:subClassOf owl:Thing
scm-cls ?c rdf:type owl:Class => owl:Nothing rdfs:subClassOf ?c
scm-op ?p rdf:type owl:ObjectProperty => ?p rdfs:subPropertyOf ?p
scm-op ?p rdf:type owl:ObjectProperty => ?p owl:equivalentProperty ?p
scm-dp ?p rdf:type owl:DatatypeProperty => ?p rdfs:subPropertyOf ?p
scm-dp ?p rdf:type owl:DatatypeProperty => ?p owl:equivalentProperty ?p
eq-sym ?x owl:sameAs ?y => ?y owl:sameAs ?x
eq-trans ?x owl:sameAs ?y . ?y owl:sameAs ?z => ?x owl:sameAs ?z
eq-rep-s ?s owl:sameAs ?t . ?s ?p ?o => ?t ?p ?o
eq-rep-p ?p owl:sameAs ?q . ?s ?p ?o => ?s ?q ?o
eq-rep-o ?o owl:sameAs ?t . ?s ?p ?o => ?s ?p ?t
scm-eqc1 ?x owl:equivalentClass ?y => ?x rdfs:subClassOf ?y
scm-eqc1 ?x owl:equivalentClass ?y => ?y rdfs:subClassOf ?x
scm-eqc2 ?x rdfs:subClassOf ?y . ?y rdfs:subClassOf ?x => ?x owl:equivalentClass ?y
scm-eqp1 ?x owl:equivalentProperty ?y => ?x rdfs:subPropertyOf ?y
scm-eqp1 ?x owl:equivalentProperty ?y => ?y rdfs:subPropertyOf ?x
scm-eqp2 ?x rdfs:subPropertyOf ?y . ?y rdfs:subPropertyOf ?x => ?x owl:equivalentProperty ?y
scm-dom1 ?p rdfs:domain ?x . ?x rdfs:subClassOf ?y => ?p rdfs:domain ?y
scm-dom2 ?p rdfs:subPropertyOf ?q . ?q rdfs:domain ?c => ?p rdfs:domain ?c
scm-rng1 ?p rdfs:range ?x . ?x rdfs:subClassOf ?y => ?p rdfs:range ?y
scm-rng2 ?p rdfs:subPropertyOf ?q . ?q rdfs:range ?c => ?p rdfs:range ?c
prp-inv1 ?p owl:inverseOf ?q . ?x ?p ?y => ?y ?q ?x
prp-inv2 ?p owl:inverseOf ?q . ?x ?q ?y => ?y ?p ?x
prp-symp ?p rdf:type owl:SymmetricProperty . ?x ?p ?y => ?y ?p ?x
prp-trp ?p rdf:type owl:TransitiveProperty . ?x ?p ?y . ?y ?p ?z => ?x ?p ?z
prp-fp ?p rdf:type owl:FunctionalProperty . ?x ?p ?y . ?x ?p ?z => ?y owl:sameAs ?z
prp-ifp ?p rdf:type owl:InverseFunctionalProperty . ?x ?p ?y . ?z ?p ?y => ?x owl:sameAs ?z
cls-svf1 ?c owl:onProperty ?p . ?c owl:someValuesFrom ?z . ?x ?p ?y . ?y rdf:type ?z => ?x rdf:type ?c
cls-svf2 ?c owl:onProperty ?p . ?c owl:someValuesFrom owl:Thing . ?x ?p ?y => ?x rdf:type ?c
cls-avf ?c owl:onProperty ?p . ?c owl:allValuesFrom ?z . ?x rdf:type ?c . ?x ?p ?y => ?y rdf:type ?z
cls-hv1 ?c owl:onProperty ?p . ?c owl:hasValue ?y . ?x rdf:type ?c => ?x ?p ?y
cls-hv2 ?c owl:onProperty ?p . ?c owl:hasValue ?y . ?x ?p ?y => ?x rdf:type ?c
cls-maxc2 ?c owl:maxCardinality one . ?c owl:onProperty ?p . ?x rdf:type ?c . ?x ?p ?y . ?x ?p ?z => ?y owl:sameAs ?z
cls-maxqc3 ?c owl:maxQualifiedCardinality one . ?c owl:onProperty ?p . ?c owl:onClass ?d . ?x rdf:type ?c . ?x ?p ?y . ?y rdf:type ?d . ?x ?p ?z . ?z rdf:type ?d => ?y owl:sameAs ?z
cls-maxqc4 ?c owl:maxQualifiedCardinality one . ?c owl:onProperty ?p . ?c owl:onClass owl:Thing . ?x rdf:type ?c . ?x ?p ?y . ?x ?p ?z => ?y owl:sameAs ?z
scm-hv ?c owl:hasValue ?i . ?c owl:onProperty ?p . ?d owl:hasValue ?i . ?d owl:onProperty ?q . ?p rdfs:subPropertyOf ?q => ?c rdfs:subClassOf ?d
scm-svf1 ?c owl:someValuesFrom ?y . ?c owl:onProperty ?p . ?d owl:someValuesFrom ?z . ?d owl:onProperty ?p . ?y rdfs:subClassOf ?z => ?c rdfs:subClassOf ?d
scm-svf2 ?c owl:someValuesFrom ?y . ?c owl:onProperty ?p . ?d owl:someValuesFrom ?y . ?d owl:onProperty ?q . ?p rdfs:subPropertyOf ?q => ?c rdfs:subClassOf ?d
scm-avf1 ?c owl:allValuesFrom ?y . ?c owl:onProperty ?p . ?d owl:allValuesFrom ?z . ?d owl:onProperty ?p . ?y rdfs:subClassOf ?z => ?c rdfs:subClassOf ?d
scm-avf2 ?c owl:allValuesFrom ?y . ?c owl:onProperty ?p . ?d owl:allValuesFrom ?y . ?d owl:onProperty ?q . ?p rdfs:subPropertyOf ?q => ?d rdfs:subClassOf ?c
eq-diff1 ?x owl:differentFrom ?y . ?x owl:sameAs ?y => clash
eq-diff1 ?x owl:differentFrom ?x => clash
cax-dw ?y owl:disjointWith ?z . ?x rdf:type ?y . ?x rdf:type ?z => clash
cls-com ?y owl:complementOf ?z . ?x rdf:type ?y . ?x rdf:type ?z => clash
cls-nothing2 ?x rdf:type owl:Nothing => clash
prp-irp ?p rdf:type owl:IrreflexiveProperty . ?x ?p ?x => clash
prp-asyp ?p rdf:type owl:AsymmetricProperty . ?x ?p ?y . ?y ?p ?x => clash
prp-pdw ?p owl:propertyDisjointWith ?q . ?x ?p ?y . ?x ?q ?y => clash
prp-npa1 ?n owl:sourceIndividual ?x . ?n owl:assertionProperty ?p . ?n owl:targetIndividual ?y . ?x ?p ?y => clash
prp-npa2 ?n owl:sourceIndividual ?x . ?n owl:assertionProperty ?p . ?n owl:targetValue ?y . ?x ?p ?y => clash
cls-maxc1 ?c owl:maxCardinality zero . ?c owl:onProperty ?p . ?x rdf:type ?c . ?x ?p ?y => clash
cls-maxqc1 ?c owl:maxQualifiedCardinality zero . ?c owl:onProperty ?p . ?c owl:onClass ?d . ?x rdf:type ?c . ?x ?p ?y . ?y rdf:type ?d => clash
cls-maxqc2 ?c owl:maxQualifiedCardinality zero . ?c owl:onProperty ?p . ?c owl:onClass owl:Thing . ?x rdf:type ?c . ?x ?p ?y => clash
";

const LIST_KINDS: u64 = 7;

/// A list of its own, of any length, under an axiom of some kind, with facts
/// that the members can disagree with.
fn own_list(kind: u64, nodes: &mut u64, next: &mut impl FnMut(u64) -> u64) -> Vec<Triple3> {
    let (axiom, class, of) = [
        ("owl:unionOf", None, 'c'),
        ("owl:intersectionOf", None, 'c'),
        ("owl:oneOf", None, 's'),
        ("owl:members", Some("owl:AllDifferent"), 's'),
        ("owl:distinctMembers", Some("owl:AllDifferent"), 's'),
        ("owl:members", Some("owl:AllDisjointClasses"), 'c'),
        ("owl:members", Some("owl:AllDisjointProperties"), 'p'),
    ][kind as usize];
    // Its nodes are new, as a list's are.
    let node = |i: u64| format!("<http://ex/l{i}>");
    let first = 100 + *nodes;
    let length = 1 + next(4);
    *nodes += length;
    let head = format!("<http://ex/c{}>", next(4));
    let mut new = vec![[head.clone(), term(axiom), node(first)]];
    let mut items = vec![];
    for i in first..first + length {
        let item = format!("<http://ex/{of}{}>", next(3));
        items.push(item.clone());
        new.push([node(i), term("rdf:first"), item]);
        let tail = if i + 1 == first + length {
            term("rdf:nil")
        } else {
            node(i + 1)
        };
        new.push([node(i), term("rdf:rest"), tail]);
    }
    if let Some(class) = class {
        new.push([head, term("rdf:type"), term(class)]);
        let thing = format!("<http://ex/s{}>", next(5));
        let other = format!("<http://ex/s{}>", next(5));
        for item in items.iter().take(2) {
            new.push(match class {
                "owl:AllDifferent" => [items[0].clone(), term("owl:sameAs"), item.clone()],
                "owl:AllDisjointClasses" => [thing.clone(), term("rdf:type"), item.clone()],
                _ => [thing.clone(), item.clone(), other.clone()],
            });
        }
    }
    new
}

/// The premises of a rule about some names that are chosen by chance.
fn premises_of(rule: &Rule, next: &mut impl FnMut(u64) -> u64) -> Vec<Triple3> {
    let mut names: BTreeMap<&str, String> = BTreeMap::new();
    // No one states what a list holds.
    let premises = rule.body.iter().filter(|p| !p[1].starts_with("<urn:ebo:"));
    premises
        .map(|premise| {
            let mut triple = [0, 1, 2].map(|at| {
                let word: &String = &premise[at];
                if !word.starts_with('?') {
                    return word.clone();
                }
                let name = names.entry(word.as_str()).or_insert_with(|| {
                    // Predicates and classes have few names of their own, so
                    // that rules meet.
                    match word.as_str() {
                        "?p" | "?q" | "?s" | "?t" => format!("<http://ex/p{}>", next(3)),
                        "?l" | "?m" | "?r" | "?k" => format!("<http://ex/l{}>", next(40)),
                        "?c" | "?d" => format!("<http://ex/c{}>", next(4)),
                        "?y" | "?z" if next(10) == 0 => "7".to_owned(),
                        _ => format!("<http://ex/s{}>", next(5)),
                    }
                });
                name.clone()
            });
            if triple[0] == "7" {
                triple[0] = "<http://ex/s0>".into();
            }
            triple
        })
        .collect()
}

/// The rules over lists. What the `logic` predicates say is only for other
/// rules.
const LISTS: &str = "
list ?c owl:unionOf ?l => ?l logic:under ?l
list ?c owl:intersectionOf ?l => ?l logic:under ?l
list ?c owl:oneOf ?l => ?l logic:under ?l
list ?c owl:members ?l => ?l logic:under ?l
list ?c owl:distinctMembers ?l => ?l logic:under ?l
list ?l logic:under ?n . ?n rdf:rest ?r => ?l logic:under ?r
list ?l logic:under ?n . ?n rdf:first ?x => ?l logic:has ?x
cls-uni ?c owl:unionOf ?l . ?l logic:has ?d . ?x rdf:type ?d => ?x rdf:type ?c
scm-uni ?c owl:unionOf ?l . ?l logic:has ?d => ?d rdfs:subClassOf ?c
cls-oo ?c owl:oneOf ?l . ?l logic:has ?y => ?y rdf:type ?c
cls-int2 ?c owl:intersectionOf ?l . ?l logic:has ?d . ?x rdf:type ?c => ?x rdf:type ?d
scm-int ?c owl:intersectionOf ?l . ?l logic:has ?d => ?c rdfs:subClassOf ?d
list ?c owl:intersectionOf ?l => ?l logic:and ?l
list ?n logic:and ?n . ?n rdf:rest ?r => ?r logic:and ?r
cls-int1 ?n logic:and ?n . ?n rdf:rest rdf:nil . ?n rdf:first ?t . ?x rdf:type ?t => ?x logic:all ?n
cls-int1 ?n logic:and ?n . ?n rdf:first ?t . ?n rdf:rest ?r . ?x logic:all ?r . ?x rdf:type ?t => ?x logic:all ?n
cls-int1 ?c owl:intersectionOf ?l . ?x logic:all ?l => ?x rdf:type ?c
list ?a owl:members ?l => ?l logic:apart ?l
list ?a owl:distinctMembers ?l => ?l logic:apart ?l
list ?n logic:apart ?n . ?n rdf:rest ?r => ?r logic:apart ?r
list ?n logic:apart ?n => ?n logic:under ?n
eq-diff2 ?a rdf:type owl:AllDifferent . ?a owl:members ?l . ?l logic:under ?n . ?n rdf:first ?x . ?n rdf:rest ?r . ?r logic:has ?y . ?x owl:sameAs ?y => clash
eq-diff3 ?a rdf:type owl:AllDifferent . ?a owl:distinctMembers ?l . ?l logic:under ?n . ?n rdf:first ?x . ?n rdf:rest ?r . ?r logic:has ?y . ?x owl:sameAs ?y => clash
cax-adc ?a rdf:type owl:AllDisjointClasses . ?a owl:members ?l . ?l logic:under ?n . ?n rdf:first ?c . ?n rdf:rest ?r . ?r logic:has ?d . ?x rdf:type ?c . ?x rdf:type ?d => clash
prp-adp ?a rdf:type owl:AllDisjointProperties . ?a owl:members ?l . ?l logic:under ?n . ?n rdf:first ?p . ?n rdf:rest ?r . ?r logic:has ?q . ?x ?p ?y . ?x ?q ?y => clash
prp-spo2 ?q owl:propertyChainAxiom ?l . ?l rdf:first ?p . ?l rdf:rest ?m . ?m rdf:first ?s . ?m rdf:rest rdf:nil . ?x ?p ?y . ?y ?s ?z => ?x ?q ?z
prp-spo2 ?q owl:propertyChainAxiom ?l . ?l rdf:first ?p . ?l rdf:rest ?m . ?m rdf:first ?s . ?m rdf:rest ?k . ?k rdf:first ?t . ?k rdf:rest rdf:nil . ?x ?p ?y . ?y ?s ?z . ?z ?t ?w => ?x ?q ?w
prp-key ?c owl:hasKey ?l . ?l rdf:first ?p . ?l rdf:rest rdf:nil . ?x rdf:type ?c . ?y rdf:type ?c . ?x ?p ?v . ?y ?p ?v => ?x owl:sameAs ?y
prp-key ?c owl:hasKey ?l . ?l rdf:first ?p . ?l rdf:rest ?m . ?m rdf:first ?s . ?m rdf:rest rdf:nil . ?x rdf:type ?c . ?y rdf:type ?c . ?x ?p ?v . ?y ?p ?v . ?x ?s ?w . ?y ?s ?w => ?x owl:sameAs ?y
";

/// A word of a rule as the database writes the term.
fn term(word: &str) -> String {
    let number =
        |n: &str| format!("\"{n}\"^^<http://www.w3.org/2001/XMLSchema#nonNegativeInteger>");
    let full = |space: &str, name: &str| format!("<http://www.w3.org/{space}#{name}>");
    match word.split_once(':') {
        Some(("rdf", name)) => full("1999/02/22-rdf-syntax-ns", name),
        Some(("rdfs", name)) => full("2000/01/rdf-schema", name),
        Some(("owl", name)) => full("2002/07/owl", name),
        Some(("logic", name)) => format!("<urn:ebo:logic:{name}>"),
        _ if word == "zero" => number("0"),
        _ if word == "one" => number("1"),
        _ => word.to_owned(),
    }
}

fn rules(written: &[&'static str]) -> Vec<Rule> {
    let lines = written.iter().flat_map(|text| text.lines());
    lines
        .filter(|line| !line.is_empty())
        .map(|line| {
            let (name, rest) = line.split_once(' ').unwrap();
            let (body, head) = rest.split_once(" => ").unwrap();
            let triple = |text: &str| -> Triple3 {
                let words: Vec<String> = text.split_whitespace().map(term).collect();
                words.try_into().unwrap()
            };
            let head = if head == "clash" {
                [
                    "?x".into(),
                    "<urn:ebo:logic:clash>".into(),
                    format!("\"{name}\""),
                ]
            } else {
                triple(head)
            };
            Rule {
                name,
                body: body.split(" . ").map(triple).collect(),
                head,
            }
        })
        .collect()
}

/// Facts by predicate.
type Facts = BTreeMap<String, BTreeSet<Triple3>>;
fn add(facts: &mut Facts, triple: &Triple3) {
    facts
        .entry(triple[1].clone())
        .or_default()
        .insert(triple.clone());
}
type Binding = BTreeMap<String, String>;

fn known<'a>(word: &'a str, binding: &'a Binding) -> Option<&'a str> {
    if word.starts_with('?') {
        binding.get(word).map(String::as_str)
    } else {
        Some(word)
    }
}

/// Bind the variables of a premise to a fact. False if they cannot be.
fn fits(premise: &Triple3, fact: &Triple3, binding: &mut Binding) -> bool {
    premise.iter().zip(fact).all(|(word, value)| {
        if let Some(known) = known(word, binding) {
            return known == value;
        }
        binding.insert(word.clone(), value.clone());
        true
    })
}

/// Call `found` for every way to match the premises that are left.
fn matches(
    body: &[Triple3],
    left: &mut Vec<usize>,
    sources: &[&Facts],
    binding: &Binding,
    found: &mut dyn FnMut(&Binding),
) {
    // The premise with the most words known goes next.
    let Some(at) = (0..left.len()).max_by_key(|at| {
        let premise = &body[left[*at]];
        premise
            .iter()
            .filter(|w| known(w, binding).is_some())
            .count()
    }) else {
        return found(binding);
    };
    let at = left.remove(at);
    let premise = &body[at];
    for facts in sources {
        let lists: Vec<&BTreeSet<Triple3>> = match known(&premise[1], binding) {
            Some(p) => facts.get(p).into_iter().collect(),
            None => facts.values().collect(),
        };
        // Facts are sorted by subject, so a known one is looked up.
        let subject = known(&premise[0], binding);
        let from = [
            subject.unwrap_or("").to_owned(),
            String::new(),
            String::new(),
        ];
        let facts = lists.into_iter().flat_map(|set| {
            set.range(from.clone()..)
                .take_while(move |fact| subject.is_none_or(|s| fact[0] == s))
        });
        for fact in facts {
            let mut bound = binding.clone();
            if fits(premise, fact, &mut bound) {
                matches(body, left, sources, &bound, found);
            }
        }
    }
    left.push(at);
}

/// Everything that follows where a premise is among `own`, the others being
/// among `own` or `others`. Slow and plain.
fn follows(
    rules: &[Rule],
    own: &BTreeSet<Triple3>,
    others: &BTreeSet<Triple3>,
    fired: &mut BTreeMap<&'static str, usize>,
) -> BTreeSet<Triple3> {
    let (mut mine, mut theirs) = (Facts::new(), Facts::new());
    let mut new: Vec<Triple3> = own.iter().cloned().collect();
    for triple in others {
        add(&mut theirs, triple);
    }
    let mut concluded = BTreeSet::new();
    while !new.is_empty() {
        let mut delta = Facts::new();
        for triple in &new {
            add(&mut mine, triple);
            add(&mut delta, triple);
        }
        new.clear();
        for rule in rules {
            for first in 0..rule.body.len() {
                // The premise `first` is one of the newest facts.
                let premise = &rule.body[first];
                let lists: Vec<&BTreeSet<Triple3>> = if premise[1].starts_with('?') {
                    delta.values().collect()
                } else {
                    delta.get(&premise[1]).into_iter().collect()
                };
                for fact in lists.into_iter().flatten() {
                    let mut binding = Binding::new();
                    if !fits(premise, fact, &mut binding) {
                        continue;
                    }
                    let mut left = (0..rule.body.len()).filter(|i| *i != first).collect();
                    let mut found = |binding: &Binding| {
                        // A literal or triple term is not another name of a
                        // thing, so nothing is replaced by one.
                        if rule.name.starts_with("eq-rep") {
                            let other = known(&rule.body[0][2], binding).unwrap();
                            if other.starts_with('"') || other.starts_with("<<") {
                                return;
                            }
                        }
                        let [s, p, o] = rule
                            .head
                            .each_ref()
                            .map(|w| known(w, binding).unwrap().to_owned());
                        // RDF allows no literal or triple term as a subject, and
                        // only IRIs as predicates. A thing is the same as itself
                        // without saying.
                        let iri = |t: &str| t.starts_with('<') && !t.starts_with("<<");
                        let allowed = (iri(&s) || s.starts_with("_:"))
                            && iri(&p)
                            && !(p == term("owl:sameAs") && s == o);
                        let triple = [s, p, o];
                        if !allowed {
                            return;
                        }
                        *fired.entry(rule.name).or_default() += 1;
                        if concluded.insert(triple.clone()) {
                            new.push(triple);
                        }
                    };
                    matches(
                        &rule.body,
                        &mut left,
                        &[&mine, &theirs],
                        &binding,
                        &mut found,
                    );
                }
            }
        }
        new.retain(|t| !mine.get(&t[1]).is_some_and(|f| f.contains(t)));
    }
    concluded
}

/// The derived quads that the stated ones call for.
fn derived(
    rules: &[Rule],
    stated: &BTreeSet<Quad4>,
    shared: &[&str],
    fired: &mut BTreeMap<&'static str, usize>,
) -> BTreeSet<Quad4> {
    let mut graphs: BTreeMap<&str, BTreeSet<Triple3>> = BTreeMap::new();
    for [s, p, o, g] in stated {
        graphs
            .entry(g)
            .or_default()
            .insert([s.clone(), p.clone(), o.clone()]);
    }
    for g in shared {
        graphs.entry(g).or_default();
    }
    let common: BTreeSet<Triple3> = shared.iter().flat_map(|g| graphs[g].clone()).collect();
    let of_common = follows(rules, &common, &BTreeSet::new(), fired);
    let whole: BTreeSet<Triple3> = common.union(&of_common).cloned().collect();
    let mut out = BTreeSet::new();
    for (g, facts) in &graphs {
        let found = if shared.contains(g) {
            of_common.clone()
        } else {
            follows(rules, facts, &whole, fired)
        };
        let shown = |p: &str| !p.starts_with("<urn:ebo:logic:") || p == "<urn:ebo:logic:clash>";
        for [s, p, o] in found.difference(facts).filter(|t| shown(&t[1])) {
            out.insert([s.clone(), p.clone(), o.clone(), (*g).to_owned()]);
        }
    }
    out
}

/// What the server shows beyond the stated quads is what they call for.
fn check_inference(
    server: &Server,
    rules: &[Rule],
    shared: &[&str],
    fired: &mut BTreeMap<&'static str, usize>,
    when: &str,
) {
    let stated = quads(server, "?inference=false");
    let all = quads(server, "");
    assert!(all.is_superset(&stated), "{when}: stated quads are hidden");
    let found: BTreeSet<Quad4> = all.difference(&stated).cloned().collect();
    let wanted = derived(rules, &stated, shared, fired);
    let missing: Vec<_> = wanted.difference(&found).take(8).collect();
    let extra: Vec<_> = found.difference(&wanted).take(8).collect();
    assert!(
        missing.is_empty() && extra.is_empty(),
        "{when}: missing {missing:?}, extra {extra:?}\nstated: {stated:#?}"
    );
}

#[test]
fn derived_quads_follow_every_edit() {
    let done = |args: &[&std::ffi::OsStr]| {
        let done = Command::new(BIN).args(args).output().unwrap();
        assert!(done.status.success(), "{done:?}");
    };
    let rules = rules(&[RDFS]);
    // Constants of reason.ebo set so that small data takes every path: many
    // batches and merged layers, one way of joining or the other, and deriving
    // all again where deleting would mark too much.
    let small: &[(&str, &str)] = &[
        ("BATCH = 1000000.", "BATCH = 20."),
        ("ROUNDS = 8.", "ROUNDS = 2."),
        ("WHOLE = 8.", "WHOLE = 0."),
    ];
    let eager: &[(&str, &str)] = &[
        ("FEW_MARKS = 10000.", "FEW_MARKS = 0."),
        ("WHOLE = 8.", "WHOLE = 1000000."),
    ];
    // Each case has a database of its own, so they run side by side.
    let case = |limit: &str, seed: u64, default_shared: bool, changes: &[(&str, &str)]| {
        let mut fired = BTreeMap::new();
        let mut next = dice(seed);
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("db");
        let empty = temp.path().join("empty.nq");
        std::fs::write(&empty, "").unwrap();
        done(&["import".as_ref(), dir.as_ref(), empty.as_ref()]);
        let program = temp.path().join("program");
        copy_program(&program, changes);
        let program = program.to_str().unwrap();
        let mut shared_names = vec!["<http://ex/g2>", "<http://ex/g3>"];
        let mut shared = vec!["http://ex/g2", "http://ex/g3"];
        if default_shared {
            shared_names = vec!["", "<http://ex/g2>"];
            shared = vec!["default", "http://ex/g2"];
        }
        let reason = |profile: &str| {
            let mut args: Vec<&std::ffi::OsStr> = vec![
                "reason".as_ref(),
                dir.as_ref(),
                "--profile".as_ref(),
                profile.as_ref(),
                "--program".as_ref(),
                program.as_ref(),
            ];
            for g in &shared {
                args.extend([std::ffi::OsStr::new("--shared"), g.as_ref()]);
            }
            done(&args);
        };
        reason("rdfs");
        let options = ["--log-limit", limit, "--program", program];
        let mut server = Server::start_with(&dir, &options);
        for round in 0..90 {
            let mut edits = vec![];
            for _ in 0..=next(2) {
                let mut text = String::new();
                // A label names one blank node, so it is used by one graph.
                let blank = format!("_:x{}", edits.len());
                for _ in 0..=next(if round % 30 == 0 { 60 } else { 4 }) {
                    // Few names, so that rules often meet, and schema words as
                    // subjects and objects, so that rules derive schema.
                    let name = |n: u64| match n {
                        0..=2 => format!(":p{n}"),
                        3..=6 => format!(":c{n}"),
                        _ => format!(":s{n}"),
                    };
                    let word = |n: u64| {
                        [
                            "rdf:type",
                            "rdfs:subClassOf",
                            "rdfs:subPropertyOf",
                            "rdfs:domain",
                            "rdfs:range",
                        ][n as usize]
                    };
                    let subject = match next(12) {
                        0 => blank.clone(),
                        1 => word(next(5)).to_owned(),
                        _ => name(next(10)),
                    };
                    let predicate = match next(10) {
                        n @ 0..=4 => word(n).to_owned(),
                        _ => format!(":p{}", next(3)),
                    };
                    let object = match next(14) {
                        0 => "\"text\"".to_owned(),
                        1 => "7".to_owned(),
                        2 => "<<( :s7 :p0 :s8 )>>".to_owned(),
                        3 => blank.clone(),
                        4 => word(next(5)).to_owned(),
                        _ => name(next(10)),
                    };
                    let triple = format!("{subject} {predicate} {object} .");
                    let graph = match next(6) {
                        n @ 0..=3 => n,
                        _ => 4,
                    };
                    let has_blank = triple.contains("_:");
                    let graph = if has_blank { edits.len() as u64 } else { graph };
                    match graph {
                        n @ 0..=3 => {
                            let _ = write!(text, "GRAPH :g{n} {{ {triple} }} ");
                        }
                        _ => text += &triple,
                    }
                }
                edits.push(match next(14) {
                    0..=6 => format!("INSERT DATA {{ {text} }}"),
                    // Blank nodes cannot be named to delete them.
                    7..=9 => format!("DELETE DATA {{ {} }}", text.replace(&blank, ":s9")),
                    10 => format!("DELETE WHERE {{ :c{} ?p ?o }}", 3 + next(4)),
                    11 => format!("DELETE WHERE {{ GRAPH :g{} {{ ?s ?p ?o }} }}", next(4)),
                    12 => match next(3) {
                        0 => "CLEAR DEFAULT".into(),
                        1 => "CLEAR SILENT GRAPH :g2".into(),
                        _ => format!("DELETE WHERE {{ ?s :p{} ?o }}", next(3)),
                    },
                    // What one operation reads may have been derived.
                    _ => {
                        "INSERT { GRAPH :g1 { ?x :p2 ?c } } WHERE { GRAPH :g0 { ?x a ?c } }".into()
                    }
                });
            }
            let text = format!(
                "{PREFIX}PREFIX rdf: <http://www.w3.org/1999/02/22-rdf-syntax-ns#> \
                 PREFIX rdfs: <http://www.w3.org/2000/01/rdf-schema#> {}",
                edits.join(" ; ")
            );
            server.send("update", &text).unwrap();
            let when = format!("round {round}");
            check_inference(&server, &rules, &shared_names, &mut fired, &when);
            if round % 13 == 12 {
                let before = quads(&server, "");
                drop(server);
                server = Server::start_with(&dir, &options);
                assert_eq!(quads(&server, ""), before, "round {round}, restarted");
            }
        }
        // Deriving again, compacting and importing at once give the same.
        let before = quads(&server, "");
        let stated = quads(&server, "?inference=false");
        drop(server);
        reason("rdfs");
        assert_eq!(quads(&Server::start(&dir), ""), before);
        done(&["check".as_ref(), dir.as_ref()]);
        done(&["compact".as_ref(), dir.as_ref()]);
        let server = Server::start(&dir);
        check_inference(&server, &rules, &shared_names, &mut fired, "compacted");
        drop(server);
        reason("none");
        assert_eq!(quads(&Server::start(&dir), ""), stated);
        fired
    };
    let mut fired = BTreeMap::new();
    std::thread::scope(|scope| {
        let case = &case;
        let running = [
            ("1500", 21, false, &[][..]),
            ("1000000000", 22, false, &[][..]),
            ("1500", 23, true, &[][..]),
            ("1500", 24, false, small),
            ("1500", 25, true, eager),
        ]
        .map(|(limit, seed, default_shared, changes)| {
            scope.spawn(move || case(limit, seed, default_shared, changes))
        });
        for running in running {
            for (rule, times) in running.join().unwrap() {
                *fired.entry(rule).or_default() += times;
            }
        }
    });
    for rule in &rules {
        let times = fired.get(rule.name).copied().unwrap_or(0);
        assert!(times > 20, "{} is hardly tried: {fired:?}", rule.name);
    }
}

#[test]
fn a_change_that_derives_too_much_is_refused_whole() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join("db");
    let empty = temp.path().join("empty.nq");
    std::fs::write(&empty, "").unwrap();
    let done = |args: &[&std::ffi::OsStr]| {
        let done = Command::new(BIN).args(args).output().unwrap();
        assert!(done.status.success(), "{done:?}");
    };
    done(&["import".as_ref(), dir.as_ref(), empty.as_ref()]);
    done(&[
        "reason".as_ref(),
        dir.as_ref(),
        "--profile".as_ref(),
        "rdfs".as_ref(),
        "--limit".as_ref(),
        "3".as_ref(),
    ]);
    let server = Server::start(&dir);
    let update = |text: &str| {
        let text = format!(
            "{PREFIX}PREFIX rdfs: <http://www.w3.org/2000/01/rdf-schema#> INSERT DATA {{ {text} }}"
        );
        server.send("update", &text)
    };
    update(":A rdfs:subClassOf :B . :x a :A").unwrap();
    let before = quads(&server, "");
    assert_eq!(before.len(), 3);
    let refused = update(":y a :A . :B rdfs:subClassOf :C . :C rdfs:subClassOf :D");
    assert!(refused.unwrap_err().contains("more facts than the limit"));
    assert_eq!(quads(&server, ""), before);
    update(":z a :A").unwrap();
    assert_eq!(quads(&server, "").len(), 5);
}

/// Random data does not often hold all the premises of a long rule, so it is
/// made from the rules: some of the premises of one, with names put for the
/// variables.
#[test]
fn owl_derived_quads_follow_every_edit() {
    let done = |args: &[&std::ffi::OsStr]| {
        let done = Command::new(BIN).args(args).output().unwrap();
        assert!(done.status.success(), "{done:?}");
    };
    let rules = rules(&[RDFS, OWL, LISTS]);
    let mut fired = BTreeMap::new();
    for (seed, limit) in [(31, "1500"), (32, "1000000000")] {
        let mut next = dice(seed);
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("db");
        let empty = temp.path().join("empty.nq");
        std::fs::write(&empty, "").unwrap();
        done(&["import".as_ref(), dir.as_ref(), empty.as_ref()]);
        done(&[
            "reason".as_ref(),
            dir.as_ref(),
            "--profile".as_ref(),
            "owl-rl".as_ref(),
            "--shared".as_ref(),
            "http://ex/g2".as_ref(),
        ]);
        let shared = ["<http://ex/g2>"];
        let options = ["--log-limit", limit];
        let mut server = Server::start_with(&dir, &options);
        // Each rule that facts can be stated for gets its turn, so that none
        // is left out by chance.
        let stated: Vec<&Rule> = rules
            .iter()
            .filter(|r| r.body.iter().all(|p| !p[1].starts_with("<urn:ebo:")))
            .collect();
        let mut turn = seed as usize * 17;
        let mut nodes = 0;
        // What was inserted, to delete from.
        let mut inserted: Vec<(Triple3, u64)> = vec![];
        for round in 0..10 {
            let mut new = vec![];
            let delete = !inserted.is_empty() && next(10) < 3;
            if delete {
                for _ in 0..=next(if round % 15 == 14 { 40 } else { 4 }) {
                    if !inserted.is_empty() {
                        new.push(inserted.swap_remove(next(inserted.len() as u64) as usize));
                    }
                }
            } else {
                for _ in 0..=next(3) {
                    turn += 1;
                    let rule = stated[turn % stated.len()];
                    // Mostly all of its premises, now and then not.
                    let part = next(3) == 0;
                    // Most of a rule goes to one graph.
                    let home = next(5);
                    for triple in premises_of(rule, &mut next) {
                        if !part || next(4) > 0 {
                            let graph = if next(5) == 0 { next(5) } else { home };
                            new.push((triple, graph));
                        }
                    }
                }
                if next(2) == 0 {
                    let kind = next(LIST_KINDS);
                    let home = next(5);
                    new.extend(
                        own_list(kind, &mut nodes, &mut next)
                            .into_iter()
                            .map(|triple| (triple, home)),
                    );
                }
                inserted.extend(new.iter().cloned());
            }
            let text: String = new
                .iter()
                .map(|([s, p, o], graph)| match graph {
                    0..=3 => format!("GRAPH <http://ex/g{graph}> {{ {s} {p} {o} }} "),
                    _ => format!("{s} {p} {o} . "),
                })
                .collect();
            let verb = if delete { "DELETE" } else { "INSERT" };
            server
                .send("update", &format!("{verb} DATA {{ {text} }}"))
                .unwrap();
            let when = format!("seed {seed} round {round}");
            check_inference(&server, &rules, &shared, &mut fired, &when);
            if round % 23 == 22 {
                drop(server);
                server = Server::start_with(&dir, &options);
            }
        }
        // A rule that chance has left out gets all of its premises at once,
        // with other names until it applies.
        for attempt in 0..20 {
            let mut wanted: Vec<Vec<Triple3>> = vec![];
            for rule in &rules {
                if seed == 32 && !fired.contains_key(rule.name) {
                    if stated.iter().any(|r| r.name == rule.name) {
                        wanted.push(premises_of(rule, &mut next));
                    } else {
                        wanted.extend((0..LIST_KINDS).map(|k| own_list(k, &mut nodes, &mut next)));
                        break;
                    }
                }
            }
            if wanted.is_empty() {
                break;
            }
            let text: String = wanted
                .concat()
                .iter()
                .map(|[s, p, o]| format!("GRAPH <http://ex/g0> {{ {s} {p} {o} }} "))
                .collect();
            server
                .send("update", &format!("INSERT DATA {{ {text} }}"))
                .unwrap();
            let when = format!("left out, attempt {attempt}");
            check_inference(&server, &rules, &shared, &mut fired, &when);
        }
        drop(server);
        done(&["check".as_ref(), dir.as_ref(), "--inference".as_ref()]);
    }
    let rare: Vec<_> = rules
        .iter()
        .filter(|r| !fired.contains_key(r.name))
        .map(|r| r.name)
        .collect();
    assert!(rare.is_empty(), "never fired: {rare:?}");
}

#[test]
fn why_leads_to_stated_facts() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let dir = root.join("data.db");
    let file = root.join("data.trig");
    std::fs::write(
        &file,
        "@prefix owl: <http://www.w3.org/2002/07/owl#> . \
         @prefix rdfs: <http://www.w3.org/2000/01/rdf-schema#> . \
         @prefix : <http://ex/> .
         :onto { :Dog rdfs:subClassOf :Animal . :Animal rdfs:subClassOf :Being . \
             :Pet owl:intersectionOf (:Dog :Owned) . }
         :a { :rex a :Dog, :Owned . :Human owl:equivalentClass :Person . }",
    )
    .unwrap();
    let run = |args: &[&std::ffi::OsStr]| {
        let done = std::process::Command::new(env!("CARGO_BIN_EXE_ebo-db"))
            .args(args)
            .output()
            .unwrap();
        assert!(done.status.success(), "{done:?}");
        String::from_utf8(done.stdout).unwrap()
    };
    run(&["import".as_ref(), dir.as_ref(), file.as_ref()]);
    run(&[
        "reason".as_ref(),
        dir.as_ref(),
        "--profile".as_ref(),
        "owl-rl".as_ref(),
        "--shared".as_ref(),
        "http://ex/onto".as_ref(),
    ]);
    let why = |fact: &str| {
        let args = ["--graph", "http://ex/a", fact];
        let mut all: Vec<&std::ffi::OsStr> = vec!["why".as_ref(), dir.as_ref()];
        all.extend(args.iter().map(std::ffi::OsStr::new));
        run(&all)
    };
    let kind = "<http://www.w3.org/1999/02/22-rdf-syntax-ns#type>";

    // A proof through a shared graph, a list and two rules.
    for class in ["Being", "Pet"] {
        let proof = why(&format!("<http://ex/rex> a <http://ex/{class}>"));
        assert!(proof.starts_with(&format!("<http://ex/rex> {kind} <http://ex/{class}>")));
        assert!(proof.contains("stated in <http://ex/a>"), "{proof}");
        assert!(proof.contains("<http://ex/onto>"), "{proof}");
        // What only rules see is not shown.
        assert!(!proof.contains("urn:ebo:"), "{proof}");
    }
    // Two classes that are each other's subclasses do not prove each other.
    let proof =
        why("<http://ex/Person> <http://www.w3.org/2002/07/owl#equivalentClass> <http://ex/Human>");
    assert!(proof.contains("stated in <http://ex/a>"), "{proof}");
    // Every line that no rule accounts for is stated.
    let lines: Vec<&str> = proof.lines().collect();
    for (i, line) in lines.iter().enumerate() {
        let depth = |l: &str| l.len() - l.trim_start().len();
        let has_premises = lines
            .get(i + 1)
            .is_some_and(|next| depth(next) > depth(line));
        assert!(
            has_premises || line.contains("stated in") || line.ends_with("as above"),
            "{proof}"
        );
    }
    assert_eq!(
        why("<http://ex/rex> a <http://ex/Cat>"),
        "the graph does not have this fact\n"
    );
}

#[test]
fn equal_things_share_their_facts_after_every_edit() {
    // The rules that the facts below can meet.
    const SAME: &str = "
eq-sym ?x owl:sameAs ?y => ?y owl:sameAs ?x
eq-trans ?x owl:sameAs ?y . ?y owl:sameAs ?z => ?x owl:sameAs ?z
eq-rep-s ?s owl:sameAs ?t . ?s ?p ?o => ?t ?p ?o
eq-rep-p ?p owl:sameAs ?q . ?s ?p ?o => ?s ?q ?o
eq-rep-o ?o owl:sameAs ?t . ?s ?p ?o => ?s ?p ?t
";
    let rules = rules(&[SAME]);
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join("db");
    let empty = temp.path().join("empty.nq");
    std::fs::write(&empty, "").unwrap();
    let done = |args: &[&std::ffi::OsStr]| {
        let done = Command::new(BIN).args(args).output().unwrap();
        assert!(done.status.success(), "{done:?}");
    };
    done(&["import".as_ref(), dir.as_ref(), empty.as_ref()]);
    done(&[
        "reason".as_ref(),
        dir.as_ref(),
        "--profile".as_ref(),
        "owl-rl".as_ref(),
        "--shared".as_ref(),
        "http://ex/g1".as_ref(),
    ]);
    let server = Server::start_with(&dir, &[]);
    let mut next = dice(7);
    let mut fired = BTreeMap::new();
    let mut inserted: Vec<String> = vec![];
    for round in 0..40 {
        let delete = !inserted.is_empty() && next(3) == 0;
        let mut facts = vec![];
        for _ in 0..=next(3) {
            if delete {
                if !inserted.is_empty() {
                    facts.push(inserted.swap_remove(next(inserted.len() as u64) as usize));
                }
                continue;
            }
            // Graph g1 is shared, the others are on their own.
            let graph = next(3);
            // One predicate in the facts can be equal to another.
            let fact = match next(5) {
                0 | 1 => format!(
                    "<http://ex/s{}> owl:sameAs <http://ex/s{}>",
                    next(5),
                    next(5)
                ),
                2 if next(3) == 0 => "<http://ex/p0> owl:sameAs <http://ex/p1>".to_owned(),
                _ => format!(
                    "<http://ex/s{}> <http://ex/p{}> <http://ex/s{}>",
                    next(5),
                    next(2),
                    next(7)
                ),
            };
            facts.push(format!("GRAPH <http://ex/g{graph}> {{ {fact} }}"));
        }
        if !delete {
            inserted.extend(facts.iter().cloned());
        }
        let verb = if delete { "DELETE" } else { "INSERT" };
        server
            .send(
                "update",
                &format!(
                    "PREFIX owl: <http://www.w3.org/2002/07/owl#> {verb} DATA {{ {} }}",
                    facts.join(" ")
                ),
            )
            .unwrap();
        let when = format!("round {round}");
        check_inference(&server, &rules, &["<http://ex/g1>"], &mut fired, &when);
    }
    drop(server);
    done(&["check".as_ref(), dir.as_ref(), "--inference".as_ref()]);
    for rule in &rules {
        assert!(fired.contains_key(rule.name), "never fired: {}", rule.name);
    }
}

/// Joining every link with every link would not fit in memory here.
#[test]
fn a_long_transitive_chain_is_closed_and_follows_edits() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join("db");
    let file = temp.path().join("chain.nt");
    let next = |i: u64| format!("<http://ex/n{i}> <http://ex/p> <http://ex/n{}> .", i + 1);
    let mut text = "<http://ex/p> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> \
                    <http://www.w3.org/2002/07/owl#TransitiveProperty> .\n"
        .to_owned();
    for i in (0..300).filter(|i| *i != 150) {
        let _ = writeln!(text, "{}", next(i));
    }
    std::fs::write(&file, text).unwrap();
    let done = |args: &[&std::ffi::OsStr]| {
        let done = Command::new(BIN).args(args).output().unwrap();
        assert!(done.status.success(), "{done:?}");
    };
    done(&["import".as_ref(), dir.as_ref(), file.as_ref()]);
    done(&[
        "reason".as_ref(),
        dir.as_ref(),
        "--profile".as_ref(),
        "owl-rl".as_ref(),
    ]);
    let server = Server::start_with(&dir, &[]);
    let pairs = || quads(&server, "").len() - 1;
    let links = |n: usize| n * (n + 1) / 2;
    assert_eq!(pairs(), links(150) + links(149));
    // A link in the middle joins the two, and taking one out parts them again.
    server
        .send("update", &format!("INSERT DATA {{ {} }}", next(150)))
        .unwrap();
    assert_eq!(pairs(), links(300));
    server
        .send("update", &format!("DELETE DATA {{ {} }}", next(100)))
        .unwrap();
    assert_eq!(pairs(), links(100) + links(199));
    drop(server);
    done(&["check".as_ref(), dir.as_ref(), "--inference".as_ref()]);
}
