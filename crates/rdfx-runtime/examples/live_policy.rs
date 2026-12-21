//! Local cost probe for the two watches used by examples/ui/live.rdfx.
//! Run in release mode. Verification, parsing and printing are outside timing.
use oxrdf::{GraphName, NamedNode};
use rdfx_modules::{Program, Source};
use rdfx_runtime::{
    algebra::Plan,
    incremental::Watch,
    program::{Engine, Value},
    reason::Regime,
    view::{Data, View},
};
use std::{fmt::Write, hint::black_box, rc::Rc, sync::Arc, time::Instant};

const NS: &str = "https://example.org/review/";

fn patterns() -> (Plan, Plan) {
    let entry = Source::new(
        "ui/live.rdfx",
        include_str!("../../../examples/ui/live.rdfx"),
    );
    let program = Program::link(entry, |_, path| match path {
        "../queries/shortlist.rdfx" => Ok(Source::new(
            "queries/shortlist.rdfx",
            include_str!("../../../examples/queries/shortlist.rdfx"),
        )),
        "./library.rdfx" => Ok(Source::new(
            "queries/library.rdfx",
            include_str!("../../../examples/queries/library.rdfx"),
        )),
        _ => Err(format!("unexpected import {path}")),
    })
    .unwrap();
    let pattern = |name| {
        let Value::Pattern(plan) =
            Engine::new(&program, &mut |_, _| panic!("unexpected data read"))
                .select(name)
                .unwrap()
        else {
            panic!("expected a pattern")
        };
        plan
    };
    (pattern("allowed"), pattern("features"))
}

fn input(n: usize) -> (Rc<View>, Rc<Data>) {
    let mut source = format!(
        "@prefix : <{NS}> . :Fellow <http://www.w3.org/2000/01/rdf-schema#subClassOf> :Researcher . :q :topic :graphs, :logic ; :author :ada . :ada :employer :lab .\n"
    );
    for i in 0..n {
        writeln!(source,":q :optedIn :r{i} . :r{i} a :Fellow . :b{i} :author :r{i} ; :topic :graphs, :logic . :c{i} :author :r{i} ; :topic :logic .").unwrap();
    }
    let data = Data::load("papers.ttl", source.as_bytes()).unwrap();
    let remove = Data::load(
        "edit.ttl",
        format!("@prefix : <{NS}> . :b0 :topic :logic .").as_bytes(),
    )
    .unwrap();
    let after = data.remove(&GraphName::DefaultGraph, &remove).unwrap();
    let complete = ["author", "employer"]
        .map(|p| Arc::new(NamedNode::new(format!("{NS}{p}")).unwrap()))
        .into();
    let v = View::tracked(
        data.into(),
        Regime::Subclass,
        GraphName::DefaultGraph,
        complete,
    )
    .unwrap();
    (v.into(), after.into())
}

fn timed<T>(sample: &mut Vec<u128>, op: impl FnOnce() -> T) -> T {
    let start = Instant::now();
    let answer = black_box(op());
    sample.push(start.elapsed().as_micros());
    answer
}

fn main() {
    let (eligible, features) = patterns();
    println!(
        "reviewers,updated,reused,build_watches_us,revise_view_us,advance_both_us,expand_both_us,fresh_both_us"
    );
    for n in [8, 64, 512] {
        let (before, after) = input(n);
        let build = || {
            [eligible.clone(), features.clone()]
                .map(|plan| Watch::new(before.clone(), plan, &[]).unwrap())
        };
        let watches = build();
        let mut samples: [Vec<u128>; 5] = Default::default();
        // Fresh endpoints for each repetition. The first iteration checks
        // the fixture against clean saturation and warms the allocator.
        for iteration in 0..10 {
            let _initial = timed(&mut samples[0], build);
            let next = timed(&mut samples[1], || {
                Rc::new(before.revise(after.clone()).unwrap())
            });
            let updated = timed(&mut samples[2], || {
                watches.each_ref().map(|w| w.advance(next.clone()).unwrap())
            });
            let maintained = timed(&mut samples[3], || updated.each_ref().map(Watch::rows));
            let fresh = timed(&mut samples[4], || {
                [&eligible, &features].map(|p| next.evaluate(p).unwrap())
            });
            for (a, b) in maintained.iter().zip(&fresh) {
                assert!(a.keys.keys().eq(b.keys.keys()));
                assert_eq!(a.witness_count(), b.witness_count());
            }
            let change = updated[0].changes();
            assert!(!change.reused_delta);
            assert!(updated[1].changes().reused_delta);
            assert_eq!(change.partitions_evaluated, 1);
            // The author is also indexed as a blocker, outside the roster.
            assert_eq!(watches[0].changes().partitions_evaluated, n + 1);
            assert_eq!(change.partitions_reused, n);
            assert_eq!(change.evidence.len(), 1);
            assert_eq!(updated[0].keys().len(), n);
            if iteration == 0 {
                for w in updated {
                    w.verify().unwrap();
                }
                for sample in &mut samples {
                    sample.clear();
                }
            }
        }
        print!("{n},1,{n}");
        for mut sample in samples {
            sample.sort_unstable();
            print!(",{}", sample[sample.len() / 2]);
        }
        println!();
    }
}
