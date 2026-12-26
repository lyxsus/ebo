//! Run with --no-default-features --example reactive_stress -- 100000.
//! A five-edit cycle introduces fresh identities but leaves no tasks behind.
#[path = "reactive_stress/controls.rs"]
mod controls;
use ebo_modules::{Program, Source};
use ebo_runtime::{
    incremental::Watch,
    memory::Counted,
    program::{Engine, Value, live::Process},
    view::Data,
};
use serde_json::{Value as Json, json};
use std::{
    alloc::{GlobalAlloc, Layout},
    sync::atomic::{AtomicUsize, Ordering::Relaxed},
    time::Instant,
};

// Requested Rust heap bytes excluding allocator overhead, stacks and mmap.
// Timing arrays are preallocated before sampling so they cannot mimic a leak.
struct Meter;
#[global_allocator]
static METER: Meter = Meter;
static LIVE: AtomicUsize = AtomicUsize::new(0);
// SAFETY: pass each allocation and layout unchanged to Counted. The atomic
// arithmetic neither allocates nor unwinds. Realloc uses the trait default.
unsafe impl GlobalAlloc for Meter {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let ptr = unsafe { Counted.alloc(layout) };
        if !ptr.is_null() {
            LIVE.fetch_add(layout.size(), Relaxed);
        }
        ptr
    }
    unsafe fn dealloc(&self, p: *mut u8, layout: Layout) {
        LIVE.fetch_sub(layout.size(), Relaxed);
        unsafe { Counted.dealloc(p, layout) };
    }
}

fn stats(mut ns: Vec<u64>) -> Json {
    ns.sort_unstable();
    let total = ns.iter().sum::<u64>();
    let n = ns.len();
    json!({"samples":n,"total_ns":total,"p50_ns":ns[n.div_ceil(2)-1],
        "p95_ns":ns[(95*n).div_ceil(100)-1], "per_s": n as f64 * 1e9 / total as f64})
}

fn faults(p: &mut Process<'_>, base: u64) {
    let oversized = format!("<urn:{}> <urn:tasks:tag> 1 .", "z".repeat(4096));
    for (rev, edit, msg) in [
        (base + 1, "", "stale feed"),
        (
            base,
            "<urn:reject> <urn:tasks:tag> 1 .",
            "rejected by handler",
        ),
        (base, oversized.as_str(), "byte limit"),
    ] {
        let error = p.apply(rev, edit, "").unwrap_err();
        assert!(error.contains(msg), "{error}");
        assert_eq!(p.revision(), base);
    }
    assert!(p.apply(base, "malformed", "").is_err());
    assert_eq!(p.revision(), base);
}

fn main() {
    let mut args = std::env::args().skip(1);
    let n = args.next().map_or(100_000, |s| s.parse::<usize>().unwrap());
    assert!((100..=1_000_000).contains(&n) && n.is_multiple_of(100));
    let entry = args.next().unwrap_or_else(|| "job".to_owned());
    let control = controls::exercise();
    let src = include_str!("../../../integration/live/stress.ebo");
    let program = Program::link(Source::new("stress.ebo", src), |_, _| panic!()).unwrap();
    let mut read = |_: &str, _: &str| panic!();
    let mut engine = Engine::new(&program, &mut read);
    let Value::Pattern(plan) = engine.select("items").unwrap() else {
        panic!()
    };
    let Value::Snapshot(source) = engine.select("source").unwrap() else {
        panic!()
    };
    let mut direct = Watch::new(source, *plan.clone(), &[]).unwrap();
    let mut deny = |_: &str, _: &str| panic!();
    let (mut process, first) = Process::open(&program, &entry, &mut deny).unwrap();
    assert!(first.is_none());
    let mut times = Vec::with_capacity(n);
    let mut advance = Vec::with_capacity(n);
    let mut fresh = Vec::with_capacity(n);
    let mut samples = Vec::with_capacity(10);
    let mut deliveries = 0;
    let mut injected = 0;
    let before = LIVE.load(Relaxed);
    let mut peak = before;
    let wall = Instant::now();
    for i in 0..n {
        let base = i as u64;
        if i.is_multiple_of(1000) {
            faults(&mut process, base);
            injected += 4;
        }
        let id = format!("urn:task:{}", i / 5);
        let phase = i % 5;
        // A, B, unrelated, remove A, remove B. Toggle an unrelated fact
        // independently, so the silent revision is a real graph edit.
        let triple = match phase {
            0 | 3 => format!("<{id}> <urn:tasks:tag> <urn:a> ."),
            1 | 4 => format!("<{id}> <urn:tasks:tag> <urn:b> ."),
            _ => "<urn:noise> <urn:other> 1 .".to_owned(),
        };
        let adding = phase < 2 || (phase == 2 && (i / 5).is_multiple_of(2));
        let (add, remove) = if adding {
            (triple.as_str(), "")
        } else {
            ("", triple.as_str())
        };
        let start = Instant::now();
        let reply = process.apply(base, add, remove).unwrap();
        times.push(start.elapsed().as_nanos() as u64);
        assert_eq!(process.revision(), base + 1);

        // Derive the expected receipt from the edit sequence alone.
        let expected = if phase == 2 {
            None
        } else {
            deliveries += 1;
            Some(json!([
                deliveries,
                base,
                base + 1,
                id,
                usize::from(phase == 0),
                usize::from(phase == 4),
                usize::from(phase == 1 || phase == 3),
                usize::from(adding),
                usize::from(!adding)
            ]))
        };
        assert_eq!(reply, expected, "revision {}", base + 1);

        let view = direct.view();
        let delta = Data::load("live.ttl", triple.as_bytes()).unwrap();
        let mut data = if adding {
            view.data.add(&view.name, &delta)
        } else {
            view.data.remove(&view.name, &delta)
        }
        .unwrap();
        data.source = format!("live@{}", ebo_modules::content_id(data.source.as_bytes()));
        let next = std::rc::Rc::new(view.revise(data.into()).unwrap());
        let start = Instant::now();
        direct = direct.advance(next.clone()).unwrap();
        advance.push(start.elapsed().as_nanos() as u64);
        let start = Instant::now();
        let rebuilt = Watch::new(next, *plan.clone(), &[]).unwrap();
        fresh.push(start.elapsed().as_nanos() as u64);
        let c = direct.changes();
        assert_eq!(
            [c.added.len(), c.removed.len(), c.evidence.len()],
            [
                usize::from(phase == 0),
                usize::from(phase == 4),
                usize::from(phase == 1 || phase == 3)
            ]
        );
        assert_eq!(rebuilt.witness_count(), [1, 2, 2, 1, 0][phase]);
        assert_eq!(direct.witness_count(), rebuilt.witness_count());
        assert!(direct.keys().eq(rebuilt.keys()));
        assert_eq!(direct.keys().len(), usize::from(phase != 4));
        if let Some(key) = direct.keys().next() {
            assert_eq!(key[0].text(), id);
        }
        drop(rebuilt);
        peak = peak.max(LIVE.load(Relaxed));
        if (i + 1).is_multiple_of(n / 10) {
            let bytes = LIVE.load(Relaxed);
            samples.push(bytes);
            eprintln!("revision {} heap {}", i + 1, bytes);
        }
    }
    let elapsed = wall.elapsed();
    process.cancel();
    assert!(
        process
            .apply(n as u64, "", "")
            .unwrap_err()
            .contains("closed")
    );
    drop(process);
    drop(direct);
    let after = LIVE.load(Relaxed);
    let growth = samples[9] as i64 - samples[0] as i64;
    let live = stats(times);
    println!(
        "{}",
        json!({
            "entry":entry,"revisions":n,"deliveries":deliveries,"idle":n-deliveries,
            "faults_rejected":injected,"controls":control, "wall_s":elapsed.as_secs_f64(),
            "useful_per_s":deliveries as f64*1e9/live["total_ns"].as_u64().unwrap() as f64,
            "edit_through_handler":live,"advance_only":stats(advance),"fresh_only":stats(fresh),
            "heap":{"baseline":before,"sampled_peak":peak,"deciles":samples,
                "post_warmup_growth":growth,"after_drop":after}
        })
    );
    assert!(
        growth <= 65536,
        "retained heap grew by {growth} bytes after warmup"
    );
}
