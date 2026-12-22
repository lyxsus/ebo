use serde_json::{Value, json};
use std::{collections::BTreeMap, path::Path, process::Command};

fn invoke(binary: &str, args: &[&str]) -> Value {
    let out = Command::new(binary)
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../integration/parallel"))
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{binary} {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

fn sequential(file: &str) -> Value {
    invoke(
        env!("CARGO_BIN_EXE_ebo"),
        &["run", "--checked", "--json", "--select", "result", file],
    )["values"]["result"]
        .clone()
}

const PARALLEL: &str = env!("CARGO_BIN_EXE_ebo-parallel");

fn by_name(entries: &Value) -> BTreeMap<&str, &Value> {
    let mut index = BTreeMap::new();
    for item in entries.as_array().unwrap() {
        let key = item["name"].as_str().unwrap();
        assert!(index.insert(key, item).is_none(), "duplicate node {key}");
    }
    index
}

#[test]
fn pure_programs_match_the_checked_cli_and_respect_every_read() {
    for (file, expected, nodes) in [
        ("fork.ebo", json!(23), 3),
        ("chain.ebo", json!(43), 4),
        (
            "diamond.ebo",
            json!({"left":44, "right":1764, "total":1808}),
            4,
        ),
        ("depot.ebo", json!({"items":[3,1], "total":4}), 8),
        ("orders.ebo", json!({"items":[3,1], "kinds":[2,1]}), 8),
    ] {
        let reference = sequential(file);
        assert_eq!(reference, expected, "{file}");
        let only = invoke(PARALLEL, &[file, "result", "--plan"]);
        assert!(only.get("trace").is_none() && only.get("value").is_none());
        let plan = by_name(&only["plan"]);
        assert_eq!(plan.len(), nodes, "{file}");
        if file == "diamond.ebo" {
            assert_eq!(plan["left"]["reads"], json!(["base"]));
            assert_eq!(plan["right"]["reads"], json!(["base"]));
        }
        if file == "orders.ebo" {
            assert_eq!(plan["data"]["reads"], json!(["requests"]));
            for node in ["depots", "products"] {
                assert_eq!(plan[node]["reads"], json!(["data", "orders"]));
            }
            for node in ["counts", "kinds"] {
                assert_eq!(plan[node]["reads"], json!(["depots", "products"]));
            }
        }
        for workers in [1u64, 3] {
            let run = invoke(
                PARALLEL,
                &[
                    file,
                    "result",
                    "--workers",
                    &workers.to_string(),
                    "--device",
                    "cpu",
                ],
            );
            assert_eq!(run["value"], reference, "{file}");
            assert_eq!(run["sequential_match"], true);
            assert_eq!(run["plan"], only["plan"]);
            let trace = by_name(&run["trace"]);
            assert!(trace.keys().eq(plan.keys()));
            for (&name, node) in &plan {
                let event = trace[name];
                assert_eq!(event["backend"], "cpu");
                assert!(event["worker"].as_u64().unwrap() < workers);
                let start = event["start_ns"].as_u64().unwrap();
                assert!(start <= event["end_ns"].as_u64().unwrap());
                for read in node["reads"].as_array().unwrap() {
                    let dependency = read.as_str().unwrap();
                    assert!(
                        trace[dependency]["end_ns"].as_u64().unwrap() <= start,
                        "{file}: {name} started before {dependency} finished"
                    );
                }
            }
        }
    }
}

#[test]
fn planning_rejects_excessive_worker_counts_and_source_size() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let reject = |file: &Path, workers: &str, expected: &str| {
        let out = Command::new(PARALLEL)
            .arg(file)
            .args(["result", "--plan", "--workers", workers])
            .output()
            .unwrap();
        assert!(!out.status.success());
        assert!(out.stdout.is_empty());
        let error = String::from_utf8_lossy(&out.stderr);
        assert!(error.contains(expected), "{error}");
    };
    for workers in ["0", "9"] {
        reject(
            &root.join("integration/parallel/orders.ebo"),
            workers,
            "1..8 workers",
        );
    }
    let target = root.join("target");
    std::fs::create_dir_all(&target).unwrap();
    let dir = tempfile::tempdir_in(target).unwrap();
    let file = dir.path().join("too-big.ebo");
    std::fs::write(&file, " ".repeat(65537)).unwrap();
    reject(&file, "2", "64 KiB");
}

#[test]
#[ignore = "requires a live Metal device"]
fn depot_dispatches_only_the_keyed_contraction_to_metal() {
    check_metal("depot.ebo", &["perDepot"]);
}

#[test]
#[ignore = "requires a live Metal device"]
fn rdf_orders_dispatch_both_semirings_to_metal() {
    check_metal("orders.ebo", &["counts", "kinds"]);
}

fn check_metal(file: &str, contracts: &[&str]) {
    let reference = sequential(file);
    for device in ["auto", "metal"] {
        let run = invoke(
            PARALLEL,
            &[file, "result", "--workers", "2", "--device", device],
        );
        assert_eq!(run["value"], reference);
        assert_eq!(run["sequential_match"], true);
        let plan = by_name(&run["plan"]);
        let trace = by_name(&run["trace"]);
        assert!(trace.keys().eq(plan.keys()));
        for &name in contracts {
            assert_eq!(plan[name]["placement"], "contract");
            assert!(trace[name]["note"].is_null());
        }
        for (name, event) in trace {
            assert_eq!(
                event["backend"],
                if contracts.contains(&name) {
                    "metal"
                } else {
                    "cpu"
                }
            );
        }
    }
}
