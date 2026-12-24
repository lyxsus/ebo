//! Memory is bounded by the program, not by how long it runs.
#[allow(dead_code)]
mod common;
use common::*;
use std::process::{Command, Output};
use tempfile::tempdir;

const LOOP: &str = "...std::prelude.\nadd(a: Int, i: Int) = a + i.\nr = iterate(0, 4096, add).\n";
/// An 800 x 800 product, about 45 MB of rows and proofs.
const PAIRS: &str = "...std::prelude.\n...std::collections.\n...std::rdf::prelude.\nm = match(g, pattern(?a, ?b) { ?a knows bo. ?b knows bo. }).\n";

fn limited(args: &[&str], variable: Option<&str>) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_ebo"));
    cmd.args(args).env_remove("EBO_MEMORY_LIMIT");
    if let Some(v) = variable {
        cmd.env("EBO_MEMORY_LIMIT", v);
    }
    cmd.output().unwrap()
}
fn pairs() -> String {
    let facts: String = (0..800).map(|i| format!("p{i} knows bo. ")).collect();
    format!("{PAIRS}g = snapshot(graph {{ {facts} }}).\n")
}

#[test]
fn a_typed_loop_reports_its_first_checks_and_that_more_succeeded() {
    let dir = tempdir().unwrap();
    let file = put(dir.path(), "loop.ebo", LOOP);
    let doc = report(dir.path(), &file, &["run", "--json"]);
    assert_eq!(doc["values"]["r"], 4095 * 4096 / 2);
    // Two parameters at two places, sixteen checks each.
    let checks = doc["checks"].as_array().unwrap();
    assert_eq!(checks.len(), 32);
    assert!(checks.iter().all(|c| c["status"] == "established"));
    let omitted = doc["checksOmitted"].as_array().unwrap();
    let names: Vec<_> = omitted.iter().map(|o| &o["column"]).collect();
    assert_eq!(names, ["a", "i"]);
    assert_eq!(omitted[0]["site"], checks[0]["site"]);
    let text = success(invoke(dir.path(), &file, &["run"]));
    assert_eq!(text.matches("more checks succeeded").count(), 2);

    let short = put(dir.path(), "short.ebo", &LOOP.replace("4096", "16"));
    let doc = report(dir.path(), &short, &["run", "--json"]);
    assert_eq!(doc["checks"].as_array().unwrap().len(), 32);
    assert!(doc.get("checksOmitted").is_none());
}

#[test]
fn a_failure_late_in_a_typed_loop_is_still_reported() {
    let dir = tempdir().unwrap();
    let source = LOOP.replace("a + i", "if(i == 3000, \"no\", a + i)");
    let file = put(dir.path(), "late.ebo", &source);
    failure(invoke(dir.path(), &file, &["run"]), "T001");
}

#[test]
fn the_memory_limit_stops_a_program_with_its_position() {
    let dir = tempdir().unwrap();
    let file = put(dir.path(), "pairs.ebo", &pairs());
    let path = file.to_str().unwrap();
    let run = ["--memory-limit", "32M", "run", path];
    let flag = failure(limited(&run, None), "[M009] memory limit of 32 MiB reached");
    assert!(flag.contains("pairs.ebo:4:"), "{flag}");
    assert!(flag.contains("--memory-limit"), "{flag}");
    failure(limited(&run[2..], Some("32M")), "M009");
    // The flag wins over the environment, and both can lift the limit.
    let lifted = limited(&["--memory-limit", "none", "run", path], Some("32M"));
    assert!(lifted.status.success());
    assert!(limited(&run[2..], Some("1G")).status.success());
    assert!(limited(&run[2..], None).status.success());
}

#[test]
fn one_oversized_allocation_ends_the_process_with_the_reason() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("large.ebo");
    std::fs::File::create(&file)
        .and_then(|f| f.set_len(64 << 20))
        .unwrap();
    let args = ["--memory-limit", "16M", "check", file.to_str().unwrap()];
    let err = failure(limited(&args, None), "M009");
    assert!(err.contains("memory limit of 16 MiB"), "{err}");
}

#[test]
fn a_bounded_child_inherits_the_limit() {
    let dir = tempdir().unwrap();
    let source = format!("{}size(x) = count(rowRecords(m)).\n", pairs());
    let file = put(dir.path(), "child.ebo", &source);
    let child = [
        "inspect",
        "limit",
        "60000",
        file.to_str().unwrap(),
        "size",
        "[1]",
    ];
    let args = [&["--memory-limit", "32M"][..], &child].concat();
    failure(limited(&args, None), "M009");
}

#[test]
fn malformed_limits_are_refused() {
    for bad in ["1M", "8GB", "lots"] {
        let args = ["--memory-limit", bad, "--help"];
        failure(limited(&args, None), "invalid memory limit");
        failure(limited(&args[2..], Some(bad)), "EBO_MEMORY_LIMIT");
    }
}

#[test]
fn loops_and_lists_grow_past_their_old_limits() {
    let dir = tempdir().unwrap();
    let source = "
        ...std::prelude.
        push(xs, i) = concat(xs, [i]).
        long = iterate([], 70000, push).
        size = count(long).
        last = long[69999].
        halves = [concat(long, long)[n] for n in [69999, 70000]].
        down(n, acc) = if(n == 0, acc, down(n - 1, acc + 1)).
        jumps = down(150000, 0).
    ";
    let file = put(dir.path(), "grow.ebo", source);
    let run = |name| report(dir.path(), &file, &["run", "--json", "--select", name]);
    let values = ["size", "last", "halves", "jumps"].map(|n| run(n)["values"][n].clone());
    assert_eq!(
        serde_json::json!(values),
        serde_json::json!([70000, 69999, [69999, 0], 150000])
    );
}

#[test]
fn a_map_grows_one_key_at_a_time_and_keeps_earlier_versions() {
    let dir = tempdir().unwrap();
    let source = "
        ...std::prelude.
        ...std::collections.
        fill(m, i) = put(m, i, i * 2).
        small = iterate(emptyMap(), 3, fill).
        large = iterate(small, 40000, fill).
        changed = put(small, 1, 9).
        less = drop(small, 1).
        size = count(entries(large)).
        versions = [entries(small), entries(changed), entries(less)].
    ";
    let file = put(dir.path(), "map.ebo", source);
    let run = |name| report(dir.path(), &file, &["run", "--json", "--select", name]);
    let shown = run("versions")["values"]["versions"].clone();
    let pairs = |m: &serde_json::Value| {
        let entries = m.as_array().unwrap().iter();
        entries
            .map(|e| [e["key"].as_i64().unwrap(), e["value"].as_i64().unwrap()])
            .collect::<Vec<_>>()
    };
    assert_eq!(run("size")["values"]["size"], 40000);
    assert_eq!(pairs(&shown[0]), [[0, 0], [1, 2], [2, 4]]);
    assert_eq!(pairs(&shown[1]), [[0, 0], [1, 9], [2, 4]]);
    assert_eq!(pairs(&shown[2]), [[0, 0], [2, 4]]);
}

#[test]
fn recursion_goes_deep_and_ends_with_a_message() {
    let dir = tempdir().unwrap();
    let source = "
        ...std::prelude.
        sum_to(n) = if(n == 0, 0, n + sum_to(n - 1)).
        wrap(x, i) = [x].
        endless(n) = 1 + endless(n + 1).
        deep = sum_to(3000).
        nested = count(iterate([], 200000, wrap)).
        never = endless(0).
    ";
    let file = put(dir.path(), "deep.ebo", source);
    let run = |name| report(dir.path(), &file, &["run", "--json", "--select", name]);
    assert_eq!(run("deep")["values"]["deep"], 4_501_500);
    assert_eq!(run("nested")["values"]["nested"], 1);
    let out = common::invoke(dir.path(), &file, &["run", "--select", "never"]);
    assert!(common::failure(out, "M008").contains("recursion is too deep"));
}

#[test]
fn a_remembered_function_runs_once_for_each_argument() {
    let dir = tempdir().unwrap();
    let source = "
        ...std::prelude.
        ...std::collections.
        ways = remember(n => if(n < 2, 1, ways(n - 1) + ways(n - 2))).
        paths = remember(grid).
        grid(x, y) = if(x == 0 | y == 0, 1, paths(x - 1, y) + paths(x, y - 1)).
        size = remember(xs => count(xs)).
        adder = remember(n => { add(x) = x + n. add }).
        answer = ways(80).
        across = paths(30, 30).
        sizes = [size([1, 2]), size([1, 2, 3]), size([1, 2])].
        added = [adder(1)(5), adder(2)(5), adder(1)(6)].
    ";
    let file = put(dir.path(), "remember.ebo", source);
    let run = |name| report(dir.path(), &file, &["run", "--json", "--select", name]);
    let values = ["answer", "across", "sizes", "added"].map(|n| run(n)["values"][n].to_string());
    assert_eq!(
        values,
        [
            "37889062373143906",
            "118264581564861424",
            "[2,3,2]",
            "[6,7,7]"
        ]
    );
}

#[test]
fn the_differentiation_limit_can_change() {
    let dir = tempdir().unwrap();
    let source = "
        ...std::prelude.
        ...std::nn.
        ...std::math.
        ...std::diff.
        slope = gradient(x => sum(x * x))(toFloat32([1, 2, 3])).
    ";
    let file = put(dir.path(), "slope.ebo", source);
    let run = |cells: &str| {
        limited(
            &["--gradient-cells", cells, "run", file.to_str().unwrap()],
            None,
        )
    };
    let small = run("5");
    assert!(!small.status.success());
    assert!(String::from_utf8_lossy(&small.stderr).contains("--gradient-cells"));
    assert!(run("100000000").status.success());
}

// Each array here is past the sizes that used to be refused: 2^20 cells, 2^20
// trainable elements, 2^27 products and a 64 MiB checkpoint.
#[test]
fn a_large_model_trains_and_restores() {
    let dir = tempdir().unwrap();
    let source = "
        x = normal(substream(random(1), \"x\"), [33, 2048]).
        p0 = normal(substream(random(2), \"w\"), [2048, 2048]) * 0.001.
        loss(p) = mean(square(x @ p)).
        start = adamw(p0, rate: 0.0001, data: x).
        update(s, i) = adamw(s, gradient(loss, s::params)).
        trained = iterate(start, 2, update).
        resumed = restoreTraining(start, trainingCheckpoint(trained)).
        lower = loss(trained::params) < loss(p0).
        same = loss(resumed::params) == loss(trained::params).
        answer = [lower, same].
    ";
    let file = put(dir.path(), "train.ebo", source);
    let out = limited(
        &[
            "run",
            "--json",
            "--select",
            "answer",
            file.to_str().unwrap(),
        ],
        None,
    );
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["values"]["answer"], serde_json::json!([true, true]));
}

// 1,300 rows of 2,048 is past the 2^20 elements that a gather could return.
#[test]
fn a_large_gather_fits_in_memory() {
    let dir = tempdir().unwrap();
    let source = "
        t = normal(substream(random(1), \"t\"), [1000, 2048]).
        ids = map(i => if(i >= 1000, i - 1000, i), arange(0, 1300, 1)).
        answer = shapeOf(gather(t, ids)).
    ";
    let file = put(dir.path(), "gather.ebo", source);
    let out = limited(
        &["run", "--json", "--select", "answer", file.to_str().unwrap()],
        None,
    );
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["values"]["answer"], serde_json::json!([1300, 2048]));
}

#[test]
fn a_last_call_reuses_its_frame_in_blocks_and_with_names() {
    let dir = tempdir().unwrap();
    let source = "
        ...std::prelude.
        inside(n, a) = { m = n - 1. if(n == 0, a, inside(m, a + 1)) }.
        arm(n, a) = if(n == 0, a, { m = n - 1. b = a + 1. arm(m, b) }).
        named(n, a) = if(n == 0, a, named(a: a + n, n: n - 1)).
        steps = 20000.
        double(x) = x * 2.
        hidden(double) = { m = 5. if(m == 5, double(m), 0) }.
        local(n) = { go(k, a) = if(k == 0, a + n, { j = k - 1. go(j, a + 1) }). go(n, 0) }.
        keep(n, f) = if(n == 0, f(1), { m = n. keep(n - 1, x => f(x) + m) }).
        all = [
            inside(steps, 0), arm(steps, 0), named(steps, 0),
            hidden(x => x + 1), local(steps), keep(5, x => x)
        ].
    ";
    let file = put(dir.path(), "last.ebo", source);
    let all = report(dir.path(), &file, &["run", "--json", "--select", "all"]);
    assert_eq!(
        all["values"]["all"],
        serde_json::json!([20000, 20000, 200_010_000, 6, 40000, 16])
    );
}
