//! Single edits to the reviewer policy in tests/incremental.rs.
//! cargo run --release --no-default-features -p ebo-runtime --example nested_cost -- 1000 40 conflict
use ebo_data::Dataset;
use ebo_modules::{Program, Source};
use ebo_runtime::{
    incremental::Watch,
    program::{Engine, Value},
    reason::Regime,
    view::{Data, View},
};
use oxrdf::{GraphName, NamedNode, Triple};
use std::{sync::Arc, time::Instant};

const POLICY: &str = "
    :: = <urn:review:>.
    pool = pattern(?r) { q optedIn ?r. ?r: Researcher. }.
    work = pattern(?r, ?w) { ?w author ?r. ?w topic ?t. q topic ?t. }.
    enough = atLeast(work, 2, by: ?r, distinct: ?w).
    conflict = pattern(?r) { q author ?a. ?a employer ?org. ?r employer ?org. }.
    authors = pattern(?r) { q author ?r. }.
    goal = (pool & enough) - conflict - authors.";

fn iri(name: &str) -> NamedNode {
    NamedNode::new(format!("urn:review:{name}")).unwrap()
}
fn triple(s: &str, p: &str, o: &str) -> Triple {
    Triple::new(iri(s), iri(p), iri(o))
}

fn main() {
    let mut args = std::env::args().skip(1);
    let n: usize = args.next().unwrap().parse().unwrap();
    let steps: usize = args.next().unwrap().parse().unwrap();
    let mode = args.next().unwrap();
    assert!(n >= 3 && steps >= 2);
    let program = Program::link(Source::new("nested.ebo", POLICY), |_, _| panic!()).unwrap();
    let Value::Pattern(plan) = Engine::new(&program, &mut |_, _| panic!())
        .select("goal")
        .unwrap()
    else {
        panic!()
    };
    let fixed = [
        triple("q", "optedIn", "bo"),
        Triple::new(
            iri("bo"),
            oxrdf::vocab::rdf::TYPE.into_owned(),
            iri("Researcher"),
        ),
        triple("q", "topic", "logic"),
        triple("q", "author", "ada"),
        triple("ada", "employer", "lab"),
    ];
    let papers = (0..n).flat_map(|i| {
        let w = format!("w{i}");
        [triple(&w, "author", "bo"), triple(&w, "topic", "logic")]
    });
    let edit = match mode.as_str() {
        "conflict" => triple("bo", "employer", "lab"),
        "work" => triple("w0", "topic", "logic"),
        _ => panic!("expected conflict or work"),
    };
    let edit = Data::new("delta".into(), Dataset::from_triples([edit]));
    let data = Data::new(
        "base".into(),
        Dataset::from_triples(fixed.into_iter().chain(papers)),
    );
    let view = View::tracked(
        data.into(),
        Regime::None,
        GraphName::DefaultGraph,
        ["author", "employer"].map(|p| Arc::new(iri(p))).into(),
    )
    .unwrap();
    let start = Instant::now();
    let mut watch = Watch::new(view.into(), *plan, &["?r".into()]).unwrap();
    let setup = start.elapsed();
    assert_eq!(watch.partition(), ["?r"]);
    assert_eq!(watch.input_count(), 4);
    assert_eq!(watch.witness_count(), 1);
    let mut times = Vec::with_capacity(steps);
    for i in 0..steps {
        let block = mode == "conflict";
        let add = (i % 2 == 0) == block;
        let start = Instant::now();
        let v = watch.view();
        let data = if add {
            v.data.add(&v.name, &edit)
        } else {
            v.data.remove(&v.name, &edit)
        }
        .unwrap();
        let view = v.revise(data.into()).unwrap();
        let revised = Instant::now();
        let next = watch.advance(view.into()).unwrap();
        let advanced = Instant::now();
        watch = next;
        let done = Instant::now();
        times.push([
            (revised - start).as_nanos(),
            (advanced - revised).as_nanos(),
            (done - advanced).as_nanos(),
            (done - start).as_nanos(),
        ]);
        let c = watch.changes();
        assert_eq!(c.partitions_evaluated, 1);
        assert_eq!(watch.witness_count(), usize::from(!block || !add));
        assert_eq!(c.added.len(), usize::from(block && !add));
        assert_eq!(c.removed.len(), usize::from(block && add));
        assert_eq!(c.evidence.len(), usize::from(!block));
        assert_eq!(c.reason_changed.len(), usize::from(block));
        assert_eq!(c.inserted_witnesses, usize::from(!block || !add));
        assert_eq!(c.deleted_witnesses, usize::from(!block || add));
        if i == 0 {
            watch.verify().unwrap();
        }
    }
    let t = Instant::now();
    watch.verify().unwrap();
    eprintln!(
        "works={n} facts={} mode={mode} setup_ns={} verify_ns={}",
        2 * n + 5,
        setup.as_nanos(),
        t.elapsed().as_nanos()
    );
    println!("step,revision_ns,watch_ns,drop_ns,total_ns");
    for (i, [r, w, d, t]) in times.into_iter().enumerate() {
        println!("{i},{r},{w},{d},{t}");
    }
}
