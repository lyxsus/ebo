//! Run with --release --no-default-features --example infer_cost.
//! Nanoseconds per already linked program. Keep linking and output outside
//! both timers and check the selected signature against the complete report.
use ebo_modules::{Program, Source};
use ebo_runtime::static_check::{self, infer as inspect};

use std::{hint::black_box, time::Instant};
fn main() {
    let snippets = [
        "a: Int = 1 - 2.5.",
        "a = 3 - 1 / 2.",
        "a = when { 1: 2; otherwise: 3; }.",
        "a = map(x => typo(x), [1,2,3]).",
        r#"Outcome = (Success: Int, Failure: String). a = variant(Outcome, "Success", "bad")."#,
        "a = 1 + 2.",
        "a = -1.25.",
        "a = 3 * 5 - 1.",
        "a = map(x => x, [1,2,3]).",
        "a = map(x => x + 1, [1,2,3]).",
        "a = if(true, 42, false).",
        "a(f,g,x) = g(f(x)).",
        r#"keep(x) = x. a() = (keep(1), keep("x"))."#,
        "a(x) = x(x).",
        "a = (y: 1, x: true).",
        "a(b) = if(b,1,2).",
    ];
    let programs: Vec<_> = snippets
        .iter()
        .map(|s| {
            let p = Program::link(
                Source::new("sample.ebo", format!("...std::prelude. {s}")),
                |_, _| panic!(),
            )
            .unwrap();
            let id = p.module(0).locals["a"];
            (p, id)
        })
        .collect();
    for ((p, id), s) in programs.iter().zip(snippets) {
        let report = static_check::analyze_types(p);
        assert_eq!(report.schemes[id], inspect(p, *id));
        let sort = report.bindings.iter().find(|(k, _)| k == id).unwrap().1;
        let codes: Vec<_> = report.diagnostics.iter().map(|(_, d)| d.code).collect();
        eprintln!("{s}   {sort} {codes:?} {:?}", inspect(p, *id));
    }
    println!("round,check_ns,inspect_ns,detailed_ns");
    for round in 0..32 {
        let time = |op: fn(&Program, usize)| {
            let start = Instant::now();
            for _ in 0..30 {
                for (p, id) in &programs {
                    op(black_box(p), *id);
                }
            }
            start.elapsed().as_nanos() / (30 * programs.len()) as u128
        };
        let check = time(|p, _| {
            black_box(static_check::analyze(p));
        });
        let selected = time(|p, id| {
            let _ = black_box(inspect(p, id));
        });
        let detailed = time(|p, _| {
            black_box(static_check::analyze_types(p));
        });
        println!("{round},{check},{selected},{detailed}");
    }
}
