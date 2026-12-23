//! The Ebo SHACL validator must answer as the Rust one does: the same
//! targets and violations, or an error of the same code.
use ebo_core::Ground;
use ebo_runtime::{
    program::Value,
    reason::Regime,
    self_host, validation,
    view::{Data, View},
};
use oxrdf::GraphName;
use std::{collections::BTreeSet, rc::Rc};

const PREFIXES: &str = "@prefix : <urn:t:> .
@prefix sh: <http://www.w3.org/ns/shacl#> .
@prefix rdf: <http://www.w3.org/1999/02/22-rdf-syntax-ns#> .
@prefix rdfs: <http://www.w3.org/2000/01/rdf-schema#> .
@prefix xsd: <http://www.w3.org/2001/XMLSchema#> .
";

fn graph(name: &str, body: &str) -> Rc<Data> {
    Rc::new(Data::load(name, format!("{PREFIXES}{body}").as_bytes()).unwrap())
}

fn view(data: &Rc<Data>) -> View {
    View::new(
        data.clone(),
        Regime::None,
        GraphName::DefaultGraph,
        BTreeSet::new(),
    )
    .unwrap()
}

#[derive(Debug, PartialEq)]
struct Answer {
    targets: Vec<String>,
    results: Vec<String>,
}

fn text(v: &Value) -> String {
    match v {
        Value::Iri(i) => i.as_str().to_owned(),
        Value::Term(t) => t.text().to_owned(),
        Value::Null => "-".to_owned(),
        Value::Bool(b) => b.to_string(),
        Value::Integer(n) => n.to_string(),
        Value::String(s) => s.clone(),
        other => panic!("unexpected {}", other.kind()),
    }
}
fn list(v: &Value) -> &[Value] {
    let Value::List(items) = v else {
        panic!("expected a list, found {}", v.kind())
    };
    items
}
fn field<'a>(v: &'a Value, name: &str) -> &'a Value {
    let Value::Record(fields) = v else {
        panic!("expected a record, found {}", v.kind())
    };
    &fields[name]
}
fn sorted(mut items: Vec<String>) -> Vec<String> {
    items.sort();
    items
}

fn native(data: &Rc<Data>, shapes: &Rc<Data>) -> Result<Answer, String> {
    let report = validation::validate(&view(data), &view(shapes)).map_err(|f| f.code.to_owned())?;
    let term = |g: &Option<Ground>| g.as_ref().map_or("-".to_owned(), |g| g.text().to_owned());
    Ok(Answer {
        targets: sorted(
            report
                .targets
                .iter()
                .map(|t| format!("{} {} {}", t.shape.text(), t.focus.text(), t.conforms))
                .collect(),
        ),
        results: sorted(
            report
                .results
                .iter()
                .map(|r| {
                    let values = sorted(r.values.iter().map(|v| v.text().to_owned()).collect());
                    let messages = r.messages.iter().map(|v| v.text().to_owned()).collect();
                    [
                        r.focus.text().to_owned(),
                        r.shape.text().to_owned(),
                        r.component.clone(),
                        r.severity.text().to_owned(),
                        r.parameter.text().to_owned(),
                        term(&r.path),
                        r.path_text.clone().unwrap_or_default(),
                        term(&r.value),
                        values.join(","),
                        r.count.map_or("-".to_owned(), |n| n.to_string()),
                        r.message.clone(),
                        sorted(messages).join(","),
                    ]
                    .join(" | ")
                })
                .collect(),
        ),
    })
}

fn ported(data: &Rc<Data>, shapes: &Rc<Data>) -> Result<Answer, Vec<String>> {
    let report = self_host::check_shapes(data.clone(), shapes.clone()).unwrap_or_else(|e| {
        panic!("the Ebo validator failed: {e}");
    });
    let errors = list(field(&report, "errors"));
    if !errors.is_empty() {
        return Err(errors.iter().map(|e| text(field(e, "code"))).collect());
    }
    Ok(Answer {
        targets: sorted(
            list(field(&report, "targets"))
                .iter()
                .map(|t| {
                    ["shape", "focus", "conforms"]
                        .map(|k| text(field(t, k)))
                        .join(" ")
                })
                .collect(),
        ),
        results: sorted(
            list(field(&report, "results"))
                .iter()
                .map(|r| {
                    let all = |k| sorted(list(field(r, k)).iter().map(text).collect()).join(",");
                    let one = |k| text(field(r, k));
                    [
                        one("focus"),
                        one("shape"),
                        one("component"),
                        one("severity"),
                        one("parameter"),
                        one("path"),
                        one("pathText"),
                        one("value"),
                        all("values"),
                        one("count"),
                        one("message"),
                        all("messages"),
                    ]
                    .join(" | ")
                })
                .collect(),
        ),
    })
}

/// Returns how many violations were compared, or `None` for a rejected graph.
fn compare(data: &str, shapes: &str) -> Option<usize> {
    let (d, s) = (graph("data.ttl", data), graph("shapes.ttl", shapes));
    let context = || format!("data:\n{data}\nshapes:\n{shapes}");
    match (native(&d, &s), ported(&d, &s)) {
        (Ok(a), Ok(b)) => {
            assert_eq!(a, b, "{}", context());
            Some(a.results.len())
        }
        (Err(code), Err(codes)) => {
            assert!(codes.contains(&code), "{code} vs {codes:?}\n{}", context());
            None
        }
        (a, b) => panic!("Rust {a:?}\nEbo {b:?}\n{}", context()),
    }
}

const DATA: &str = r#"
:Fellow rdfs:subClassOf :Person .
:ada a :Fellow ; :age 3 ; :name "A"@en, "B" ; :knows :bo, [ :name "C" ], :ada .
:bo a :Person ; :age "x", 12 ; :email "bo@x" ; :knows :cy .
:cy :age 40 ; :name "Cy" ; :boss :bo .
"#;

#[test]
fn each_feature_answers_alike() {
    let shapes = [
        ":S a sh:NodeShape ; sh:targetClass :Person ; sh:property
            [ sh:path :age ; sh:datatype xsd:integer ; sh:minCount 1 ; sh:maxCount 1 ; sh:minInclusive 5 ] .",
        ":S a sh:NodeShape ; sh:targetNode :ada, :bo, \"lit\" ; sh:property
            [ sh:path (:knows :name) ; sh:minCount 2 ; sh:message \"two names\"@en, \"zwei\" ] .",
        ":S sh:targetSubjectsOf :knows ; sh:property
            [ sh:path [ sh:zeroOrMorePath :knows ] ; sh:nodeKind sh:IRI ; sh:severity sh:Warning ] .",
        ":S sh:targetObjectsOf :knows ; sh:property
            [ sh:path [ sh:oneOrMorePath :knows ] ; sh:maxCount 1 ],
            [ sh:path [ sh:zeroOrOnePath :knows ] ; sh:class :Person ],
            [ sh:path [ sh:inversePath :knows ] ; sh:minCount 2 ],
            [ sh:path [ sh:alternativePath (:name :email) ] ; sh:in (\"Cy\" \"B\") ],
            [ sh:path [ sh:inversePath (:knows :knows) ] ; sh:hasValue :ada ] .",
        ":Person a rdfs:Class, sh:NodeShape ; sh:or ( [ sh:path :email ; sh:minCount 1 ] [ sh:class :Fellow ] ) .",
        ":S sh:targetClass :Person ; sh:and ( :A :B ) ; sh:not :A ; sh:xone ( :A :B ) ; sh:node :B .
         :A sh:property [ sh:path :email ; sh:minCount 1 ] .
         :B sh:property [ sh:path :name ; sh:minCount 1 ] .",
        ":S sh:targetNode :ada, :bo ; sh:property
            [ sh:path :knows ; sh:qualifiedValueShape [ sh:class :Person ] ; sh:qualifiedMinCount 2 ],
            [ sh:path :knows ; sh:qualifiedValueShape [ sh:property [ sh:path :name ; sh:minCount 1 ] ] ;
              sh:qualifiedMaxCount 0 ; sh:qualifiedValueShapesDisjoint true ] .",
        ":S sh:targetNode :ada ; sh:deactivated true ; sh:class :Nothing .
         :T sh:targetNode :ada ; sh:hasValue :bo .",
        // Rejected shape graphs.
        ":S sh:targetNode :ada ; sh:pattern \"a\" .",
        ":S sh:targetNode :ada ; sh:minCount 1 .",
        ":S sh:targetNode :ada ; sh:node :S .",
        ":S sh:targetNode :ada ; sh:property [ sh:path (:a) ] .",
        ":S sh:targetNode :ada ; sh:property [ sh:path :a ; sh:minCount -1 ] .",
        ":S sh:targetNode :ada ; sh:datatype xsd:date .",
        ":S sh:targetNode :ada ; sh:in :x . :x rdf:first :a ; rdf:rest :x .",
        ":S a sh:PropertyShape .",
        ":S a sh:SPARQLConstraint .",
    ];
    let mut violations = 0;
    let mut rejected = 0;
    for shape in shapes {
        match compare(DATA, shape) {
            Some(n) => violations += n,
            None => rejected += 1,
        }
    }
    assert_eq!(rejected, 9);
    assert!(violations > 20, "{violations}");
}

struct Random(u64);
impl Random {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
    fn pick<'a>(&mut self, items: &[&'a str]) -> &'a str {
        items[self.below(items.len())]
    }
}

const NODES: [&str; 5] = [":a", ":b", ":c", "_:d", ":K"];
const VALUES: [&str; 9] = [
    ":a", ":b", "_:d", "1", "7", "\"x\"", "\"y\"@en", "\"01\"^^xsd:integer", "true",
];
const PREDICATES: [&str; 3] = [":p", ":q", "rdf:type"];
const CLASSES: [&str; 3] = [":K", ":L", ":M"];

fn random_data(r: &mut Random) -> String {
    let mut out = String::new();
    for _ in 0..r.below(14) {
        let (s, p) = (r.pick(&NODES), r.pick(&PREDICATES));
        let o = if p == "rdf:type" {
            r.pick(&CLASSES)
        } else {
            r.pick(&VALUES)
        };
        out += &format!("{s} {p} {o} .\n");
    }
    if r.below(2) == 0 {
        out += ":L rdfs:subClassOf :K .\n";
    }
    out
}

fn random_path(r: &mut Random, depth: usize) -> String {
    let inner = |r: &mut Random| random_path(r, depth + 1);
    match if depth > 1 { 0 } else { r.below(9) } {
        3 => format!("( {} {} )", inner(r), inner(r)),
        4 => format!("[ sh:alternativePath ( {} {} ) ]", inner(r), inner(r)),
        5 => format!("[ sh:inversePath {} ]", inner(r)),
        6 => format!("[ sh:zeroOrMorePath {} ]", inner(r)),
        7 => format!("[ sh:oneOrMorePath {} ]", inner(r)),
        8 => format!("[ sh:zeroOrOnePath {} ]", inner(r)),
        _ => r.pick(&[":p", ":q"]).to_owned(),
    }
}

fn random_constraint(r: &mut Random, path: bool, depth: usize) -> String {
    match r.below(if depth > 1 { 7 } else { 14 }) {
        0 => format!("sh:class {}", r.pick(&CLASSES)),
        1 => format!(
            "sh:nodeKind sh:{}",
            r.pick(&["IRI", "BlankNode", "Literal", "BlankNodeOrIRI", "IRIOrLiteral"])
        ),
        2 => format!(
            "sh:datatype {}",
            r.pick(&["xsd:integer", "xsd:string", "rdf:langString", "xsd:boolean"])
        ),
        3 => format!("sh:hasValue {}", r.pick(&[":a", "1", "\"x\""])),
        4 => "sh:in ( :a :b 1 \"x\" )".to_owned(),
        5 if path => format!("sh:minCount {}", r.below(3)),
        6 if path => format!("sh:maxCount {}", r.below(3)),
        7 => format!("sh:property [ sh:path {} ; {} ]", random_path(r, 0), random_constraint(r, true, depth + 1)),
        8 => format!("sh:node [ {} ]", random_constraint(r, false, depth + 1)),
        9 => format!("sh:not [ {} ]", random_constraint(r, false, depth + 1)),
        10 | 11 => format!(
            "sh:{} ( [ {} ] [ {} ] )",
            r.pick(&["and", "or", "xone"]),
            random_constraint(r, false, depth + 1),
            random_constraint(r, false, depth + 1)
        ),
        12 | 13 if path => format!(
            "sh:qualifiedValueShape [ {} ] ; sh:{} {}",
            random_constraint(r, false, depth + 1),
            r.pick(&["qualifiedMinCount", "qualifiedMaxCount"]),
            r.below(3)
        ),
        _ => format!("sh:class {}", r.pick(&CLASSES)),
    }
}

fn random_shapes(r: &mut Random) -> String {
    let target = match r.below(4) {
        0 => format!("sh:targetNode {}, :a", r.pick(&[":b", "1", ":c"])),
        1 => format!("sh:targetClass {}", r.pick(&CLASSES)),
        2 => "sh:targetSubjectsOf :p".to_owned(),
        _ => "sh:targetObjectsOf :q".to_owned(),
    };
    let mut body = format!(":S {target}");
    for _ in 0..1 + r.below(3) {
        let path = r.below(3) > 0;
        let constraint = random_constraint(r, path, 0);
        if path {
            body += &format!(" ; sh:property [ sh:path {} ; {constraint} ]", random_path(r, 0));
        } else {
            body += &format!(" ; {constraint}");
        }
    }
    body + " ."
}

#[test]
fn random_graphs_answer_alike() {
    let mut r = Random(0x9e3779b97f4a7c15);
    let (mut violations, mut rejected) = (0, 0);
    for _ in 0..1000 {
        let data = random_data(&mut r);
        let shapes = random_shapes(&mut r);
        match compare(&data, &shapes) {
            Some(n) => violations += n,
            None => rejected += 1,
        }
    }
    println!("{violations} violations compared, {rejected} shape graphs rejected");
    assert!(violations > 1000, "{violations}");
}
