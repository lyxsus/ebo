//! Single-fact end-to-end probe. cargo run -p ebo-runtime --release
//! --no-default-features --example edit_cost -- 40000 96 [sweep|churn|toggle|fanout] [positive|partitioned] [members]
//! CSV in ns. Initial load, verification and CSV output are outside the edit loop.
use ebo_data::Dataset;
use ebo_modules::{Program, Source};
use ebo_runtime::{
    incremental::Watch,
    program::{Engine, Value},
    reason::Regime,
    view::{Data, View},
};
use oxrdf::{GraphName, NamedNode, Triple};
use std::time::Instant;

// In fanout mode the first subject owns the first `members` objects and
// the remaining objects belong to a second subject.
fn triple(i: usize, members: Option<usize>) -> Triple {
    let name = |s: &str| NamedNode::new(format!("urn:probe:{s}")).unwrap();
    if let Some(k) = members {
        Triple::new(
            name(if i < k { "hot" } else { "rest" }),
            name("p"),
            name(&format!("o{i}")),
        )
    } else {
        Triple::new(name(&format!("s{i}")), name("p"), name("o"))
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let n: usize = args.next().unwrap().parse().unwrap();
    let steps: usize = args.next().unwrap().parse().unwrap();
    let mode = args.next().unwrap_or_else(|| "toggle".to_owned());
    let strategy = args.next().unwrap_or_else(|| "positive".to_owned());
    assert!(n > 0 && steps > 0);
    assert!(
        mode != "sweep" || steps.div_ceil(2) <= n,
        "sweep needs one distinct base row per removal"
    );
    let members = (mode == "fanout").then(|| {
        let k = args
            .next()
            .expect("fanout requires a member count")
            .parse::<usize>()
            .unwrap();
        assert!((3..=n).contains(&k));
        k
    });
    let triple = |i| triple(i, members);
    let query = match strategy.as_str() {
        "positive" if members.is_some() => ":: = <urn:probe:>. goal = pattern(?s,?o){?s p ?o.}.",
        "partitioned" if members.is_some() => {
            ":: = <urn:probe:>. rows = pattern(?s,?o){?s p ?o.}. goal = atLeast(rows, 2, by:?s, distinct:?o)."
        }
        "positive" => ":: = <urn:probe:>. goal = pattern(?s){?s p ?o.}.",
        "partitioned" => {
            ":: = <urn:probe:>. rows = pattern(?s,?o){?s p ?o.}. goal = atLeast(rows, 1, by:?s, distinct:?o)."
        }
        _ => panic!("unknown watch strategy"),
    };
    let program = Program::link(Source::new("probe.ebo", query), |_, _| panic!()).unwrap();
    let Value::Pattern(plan) = Engine::new(&program, &mut |_, _| panic!())
        .select("goal")
        .unwrap()
    else {
        panic!()
    };
    let triples: Vec<_> = (0..n).map(triple).collect();
    let edits: Vec<_> = (0..steps)
        .map(|i| {
            let (add, id) = match mode.as_str() {
                "sweep" => (i % 2 == 1, if i % 2 == 1 { n + i / 2 } else { i / 2 }),
                "churn" => (i % 2 == 0, n + i / 2),
                "toggle" | "fanout" => (i % 2 == 1, 0),
                _ => panic!("unknown edit sequence"),
            };
            (
                add,
                Data::new("delta".into(), Dataset::from_triples([triple(id)])),
            )
        })
        .collect();
    let mut timings = Vec::with_capacity(steps);
    let start = Instant::now();
    let data = Data::new("base".into(), Dataset::from_triples(triples));
    let loaded = Instant::now();
    let view = View::tracked(
        data.into(),
        Regime::None,
        GraphName::DefaultGraph,
        Default::default(),
    )
    .unwrap();
    let tracked = Instant::now();
    let mut watch = Watch::new(view.into(), *plan, &["?s".into()]).unwrap();
    let ready = Instant::now();
    assert_eq!(watch.strategy(), strategy);
    let grouped = members.filter(|_| strategy == "partitioned");
    let accepted = grouped.map(|k| 1 + usize::from(n - k >= 2));
    assert_eq!(watch.witness_count(), accepted.unwrap_or(n));
    eprintln!(
        "rows={n} mode={mode} load_ns={} track_ns={} watch_ns={}",
        (loaded - start).as_nanos(),
        (tracked - loaded).as_nanos(),
        (ready - tracked).as_nanos()
    );
    let mut expected = n;
    for (add, edit) in &edits {
        let before = Instant::now();
        let v = watch.view();
        let d = if *add {
            v.data.add(&v.name, edit)
        } else {
            v.data.remove(&v.name, edit)
        }
        .unwrap();
        let edited = Instant::now();
        let next = v.revise(d.into()).unwrap();
        let revised = Instant::now();
        let w = watch.advance(next.into()).unwrap();
        let advanced = Instant::now();
        watch = w;
        let done = Instant::now();
        timings.push([
            (edited - before).as_nanos(),
            (revised - edited).as_nanos(),
            (advanced - revised).as_nanos(),
            (done - advanced).as_nanos(),
            (done - before).as_nanos(),
        ]);
        if *add {
            expected += 1;
        } else {
            expected -= 1;
        }
        if strategy == "partitioned" {
            assert_eq!(watch.changes().partitions_evaluated, 1);
        }
        if let Some(groups) = accepted {
            assert_eq!(watch.witness_count(), groups);
            let c = watch.changes();
            assert!(c.added.is_empty() && c.removed.is_empty());
            assert_eq!(c.evidence.len(), 1);
            assert_eq!((c.inserted_witnesses, c.deleted_witnesses), (1, 1));
            continue;
        }
        assert_eq!(watch.witness_count(), expected);
        assert_eq!(watch.changes().added.len(), usize::from(*add));
        assert_eq!(watch.changes().removed.len(), usize::from(!*add));
    }
    let verify = Instant::now();
    watch.verify().unwrap();
    eprintln!("verify_ns={}", verify.elapsed().as_nanos());
    println!("facts,mode,step,op,data_ns,revise_ns,watch_ns,drop_ns,total_ns");
    for (i, [a, b, c, d, t]) in timings.into_iter().enumerate() {
        let op = if edits[i].0 { "add" } else { "remove" };
        println!("{n},{mode},{i},{op},{a},{b},{c},{d},{t}");
    }
}
