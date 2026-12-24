//! Programs that share a database through the library, next to a server.
use ebo_db::{Answer, Database, Options};
use std::{
    io::{BufRead, BufReader},
    path::Path,
    process::{Child, Command, Stdio},
};

const BIN: &str = env!("CARGO_BIN_EXE_ebo-db");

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
    fn start(dir: &Path, options: &[&str]) -> Self {
        let mut child = Command::new(BIN)
            .args(["serve".as_ref(), dir.as_os_str()])
            .args(["--port", "0", "--workers", "2"])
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
    fn send(&self, kind: &str, body: &str) -> String {
        ureq::post(&self.url)
            .set("Content-Type", &format!("application/sparql-{kind}"))
            .set("Accept", "text/tab-separated-values")
            .send_string(body)
            .unwrap_or_else(|e| panic!("{e}"))
            .into_string()
            .unwrap()
    }
    fn count(&self) -> usize {
        let found = self.send("query", "SELECT (COUNT(*) AS ?n) { ?s ?p ?o }");
        found.lines().nth(1).unwrap().parse().unwrap()
    }
}

fn count(db: &Database) -> usize {
    let Answer::Solutions { rows, .. } = db.query("SELECT (COUNT(*) AS ?n) { ?s ?p ?o }").unwrap()
    else {
        panic!("no solutions");
    };
    let Some(ebo_db::oxrdf::Term::Literal(n)) = &rows[0][0] else {
        panic!("no count");
    };
    n.value().parse().unwrap()
}

/// New terms each time, so that writers that did not read each other's would
/// give one number to two terms.
fn insert(writer: &str, i: usize) -> String {
    format!("INSERT DATA {{ <http://ex/{writer}{i}> <http://ex/said> \"{writer} {i}\" , {i} . }}")
}

fn all_there(found: &Answer, writers: &[&str], each: usize) {
    let Answer::Solutions { rows, .. } = found else {
        panic!("no solutions");
    };
    let mut found: Vec<String> = rows
        .iter()
        .map(|r| format!("{} {}", r[0].as_ref().unwrap(), r[1].as_ref().unwrap()))
        .collect();
    let mut wanted: Vec<String> = writers
        .iter()
        .flat_map(|w| (0..each).map(move |i| format!("<http://ex/{w}{i}> \"{w} {i}\"")))
        .collect();
    found.sort();
    wanted.sort();
    assert_eq!(found, wanted);
}
const TEXTS: &str = "SELECT ?s ?o { ?s <http://ex/said> ?o FILTER(isLiteral(?o) && datatype(?o) = <http://www.w3.org/2001/XMLSchema#string>) }";

#[test]
fn programs_and_a_server_write_one_database() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join("db");
    // A short log, so that files are written and replaced throughout.
    let options = Options {
        log_limit: 2000,
        ..Options::default()
    };
    let first = Database::open_with(&dir, options.clone()).unwrap();
    let server = Server::start(&dir, &["--writable", "--log-limit", "3000"]);
    let reader = Server::start(&dir, &[]);
    let second = Database::open_with(&dir, options.clone()).unwrap();

    // Each sees at once what another committed.
    first.update(&insert("x", 0)).unwrap();
    assert_eq!([count(&second), server.count(), reader.count()], [2; 3]);
    server.send("update", &insert("x", 1));
    assert_eq!([count(&first), count(&second), reader.count()], [4; 3]);
    second.update("DELETE WHERE { ?s ?p ?o }").unwrap();
    assert_eq!([count(&first), server.count(), reader.count()], [0; 3]);

    const EACH: usize = 40;
    std::thread::scope(|scope| {
        for (name, db) in [("a", &first), ("b", &second)] {
            scope.spawn(move || {
                let mut seen = 0;
                for i in 0..EACH {
                    db.update(&insert(name, i)).unwrap();
                    let now = count(db);
                    assert!(now >= seen + 2);
                    seen = now;
                }
            });
        }
        scope.spawn(|| {
            for i in 0..EACH {
                server.send("update", &insert("c", i));
                reader.count();
            }
        });
        // A program that opens the database while the others write.
        scope.spawn(|| {
            let db = Database::open_with(&dir, options.clone()).unwrap();
            for i in 0..EACH {
                db.update(&insert("d", i)).unwrap();
            }
        });
    });
    let writers = ["a", "b", "c", "d"];
    for db in [&first, &second] {
        assert_eq!(count(db), 8 * EACH);
        all_there(&db.query(TEXTS).unwrap(), &writers, EACH);
    }
    assert_eq!([server.count(), reader.count()], [8 * EACH; 2]);
    drop((server, reader, first, second));
    let after = Database::open_with(
        &dir,
        Options {
            read_only: true,
            ..Options::default()
        },
    )
    .unwrap();
    all_there(&after.query(TEXTS).unwrap(), &writers, EACH);
    assert!(after.update(&insert("e", 0)).is_err());
    let check = Command::new(BIN).arg("check").arg(&dir).output().unwrap();
    assert!(check.status.success(), "{check:?}");
}

#[test]
fn what_another_program_set_up_reaches_an_open_one() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join("db");
    let db = Database::open(&dir).unwrap();
    db.update(
        "PREFIX : <http://ex/> PREFIX r: <http://www.w3.org/2000/01/rdf-schema#> \
         INSERT DATA { :Dog r:subClassOf :Animal . :rex a :Dog }",
    )
    .unwrap();
    let animal = "ASK { <http://ex/rex> a <http://ex/Animal> }";
    let ask =
        |db: &Database, query: &str| matches!(db.query(query).unwrap(), Answer::Boolean(true));
    assert!(!ask(&db, animal));
    let run = |args: &[&str]| {
        let done = Command::new(BIN).args(args).output().unwrap();
        assert!(done.status.success(), "{done:?}");
    };
    let path = dir.to_str().unwrap();
    // Every term gets a new number, and the database starts to derive.
    run(&["reason", path, "--profile", "rdfs", "--shared", "default"]);
    assert!(ask(&db, animal));
    db.update("INSERT DATA { <http://ex/fido> a <http://ex/Dog> }")
        .unwrap();
    assert!(ask(&db, "ASK { <http://ex/fido> a <http://ex/Animal> }"));
    db.update("DELETE DATA { <http://ex/fido> a <http://ex/Dog> }")
        .unwrap();
    run(&["compact", path]);
    assert!(ask(&db, animal));
    let file = temp.path().join("more.ttl");
    std::fs::write(&file, "<http://ex/felix> a <http://ex/Dog> .").unwrap();
    run(&["import", path, file.to_str().unwrap()]);
    assert!(ask(&db, "ASK { <http://ex/felix> a <http://ex/Animal> }"));
    run(&["import", path, "--replace", file.to_str().unwrap()]);
    assert!(!ask(&db, animal));
    db.update("INSERT DATA { <http://ex/tom> <http://ex/p> 1 }")
        .unwrap();
    assert_eq!(count(&db), 2);
    run(&["check", path, "--inference"]);
}
