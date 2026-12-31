use ebo_binary::digest;
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/e183")
}
fn cli(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ebo"))
        .current_dir(dir)
        .args(["learn", "skill"])
        .args(args)
        .output()
        .unwrap()
}
fn ok(dir: &Path, args: &[&str]) -> Value {
    let r = cli(dir, args);
    assert!(r.status.success(), "{r:?}");
    serde_json::from_slice(&r.stdout).unwrap()
}
fn fail(dir: &Path, args: &[&str], needle: &str) {
    let r = cli(dir, args);
    assert!(
        !r.status.success()
            && r.stdout.is_empty()
            && String::from_utf8_lossy(&r.stderr).contains(needle),
        "{r:?}"
    );
}
fn local() -> tempfile::TempDir {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let spec = fixture().join("skill.json");
    ok(dir, &["pack", spec.to_str().unwrap(), "initial.ebob"]);
    ok(dir, &["unpack", "initial.ebob", "source"]);
    for name in ["demo.json", "bank.json"] {
        fs::copy(fixture().join(name), dir.join(name)).unwrap();
    }
    temp
}
fn run(id: &str) -> [&str; 8] {
    [
        "run",
        "copy.ebob",
        "--expect",
        id,
        "--bank",
        "bank.json",
        "--input",
        "demo.json",
    ]
}

#[test]
fn independent_of_working_directory_repack_and_replay() {
    let temp = local();
    let d = temp.path();
    let first = fs::read(d.join("initial.ebob")).unwrap();
    let id = digest(&first);
    assert_eq!(
        ok(d, &["pack", "source/skill.json", "copy.ebob"])["sha256"],
        id
    );
    assert_eq!(first, fs::read(d.join("copy.ebob")).unwrap());
    let report = ok(d, &["verify", "copy.ebob", "--expect", &id]);
    assert_eq!(report["executed"], false);
    assert_eq!(report["files"].as_array().unwrap().len(), 6);
    assert_eq!(ok(d, &["inspect", "copy.ebob"])["receipt"], report);
    assert_eq!(
        ok(d, &["witness", "source/skill.ebo"]),
        serde_json::from_slice::<Value>(&fs::read(d.join("source/kernel.json")).unwrap()).unwrap()
    );
    fail(
        d,
        &["unpack", "copy.ebob", "source"],
        "new output directory",
    );
    fail(
        d,
        &["pack", "source/skill.json", "copy.ebob"],
        "cannot create",
    );
    fail(d, &run("untrusted"), "expected pin");
    // Rotate the physical rows. Logical action identity stays fixed.
    let mut bank: Value = serde_json::from_slice(&fs::read(d.join("bank.json")).unwrap()).unwrap();
    bank["rows"].as_array_mut().unwrap().rotate_left(3);
    fs::write(d.join("bank.json"), bank.to_string()).unwrap();
    fs::rename(d.join("source"), d.join("moved")).unwrap();
    let r = ok(d, &run(&id));
    assert_eq!(r["kernelCases"], 64);
    assert_eq!(r["taggedTurns"], 64);
    assert_eq!(r["finalState"], json!([0, 3]));
    assert_eq!(
        digest(&serde_json::to_vec(&r["steps"]).unwrap()),
        "09bda3ab866a770d227f24129a87f55c5c9f84e2687dda94b8a07dd8f04ed1e0"
    );
    bank["rows"][0]["indices"][0] = json!(19);
    fs::write(d.join("bank.json"), bank.to_string()).unwrap();
    fail(d, &run(&id), "invalid gather");
}

#[test]
fn well_formed_but_false_evidence_is_rejected_at_replay() {
    let temp = local();
    let d = temp.path();
    let path = d.join("source/kernel.json");
    let mut table: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    table["rows"][0]["next"][0] = json!(3);
    fs::write(path, table.to_string()).unwrap();
    let r = ok(d, &["pack", "source/skill.json", "copy.ebob"]);
    assert_eq!(r["executed"], false);
    fail(d, &run(r["sha256"].as_str().unwrap()), "kernel mismatch");
}

#[test]
fn conditional_payload_divergence_survives_tags_but_never_escapes() {
    let temp = local();
    let d = temp.path();
    let path = d.join("source/main.ebo");
    let code = fs::read_to_string(&path).unwrap();
    let call = "perform(bank, z[1], order(z[0], e))";
    assert_eq!(code.matches(call).count(), 1, "expected one payload call");
    fs::write(
        path,
        code.replace(call, &format!("if(z[1][2] == 2,{call},z[1])")),
    )
    .unwrap();
    let r = ok(d, &["pack", "source/skill.json", "copy.ebob"]);
    fail(d, &run(r["sha256"].as_str().unwrap()), "requested step 0");
}

#[test]
fn inspection_never_invokes_a_load_and_execution_has_no_reader() {
    let temp = local();
    let d = temp.path();
    let path = d.join("source/main.ebo");
    let code = fs::read_to_string(&path).unwrap();
    let shape = "shape = [4, 4, 4].";
    assert_eq!(
        code.matches(shape).count(),
        1,
        "expected one shape declaration"
    );
    fs::write(
        path,
        code.replace(shape, "shape = load(\"../secret.ttl\")."),
    )
    .unwrap();
    let r = ok(d, &["pack", "source/skill.json", "copy.ebob"]);
    assert_eq!(ok(d, &["verify", "copy.ebob"])["executed"], false);
    fail(d, &run(r["sha256"].as_str().unwrap()), "cannot load graphs");
}

#[cfg(unix)]
#[test]
fn refuses_symlinks_in_the_input_tree() {
    let temp = local();
    let d = temp.path();
    let original = d.join("source/controller");
    fs::rename(&original, d.join("external")).unwrap();
    std::os::unix::fs::symlink("../external", original).unwrap();
    fail(
        d,
        &["pack", "source/skill.json", "copy.ebob"],
        "symbolic link",
    );
    assert!(!d.join("copy.ebob").exists());
}

#[test]
fn discovery_binds_a_checked_plan_to_an_explicit_bank_and_budget() {
    let temp = local();
    let d = temp.path();
    let pin = digest(&fs::read(d.join("initial.ebob")).unwrap());
    let args = |op, flags: &[&'static str]| {
        let mut cmd = vec![op, "initial.ebob", "--expect", &pin, "--bank", "bank.json"];
        cmd.extend_from_slice(flags);
        cmd
    };
    let discover = args(
        "discover",
        &["--uses", "8", "--bytes", "544", "--output", "plan.json"],
    );
    let r = ok(d, &discover);
    let receipt = &r["selected"];
    assert_eq!(r["controller"]["widths"], json!([2, 2, 3, 3, 3, 3]));
    assert_eq!(
        r["sourceReplay"],
        json!({"kernelCases":64,"taggedTurns":64})
    );
    assert_eq!(receipt["dispatch"], "direct");
    assert_eq!(receipt["payloadBytes"], 544);
    let proof = fs::read(d.join("plan.json")).unwrap();
    assert_eq!(digest(&proof), receipt["plan"]);
    let verify = args("verify-plan", &["--plan", "plan.json"]);
    assert_eq!(&ok(d, &verify), receipt);
    let replay = args("run", &["--input", "demo.json", "--plan", "plan.json"]);
    let checked = ok(d, &replay);
    assert_eq!(
        checked["steps"],
        ok(d, &args("run", &["--input", "demo.json"]))["steps"]
    );
    assert_eq!(&checked["plan"], receipt);

    fail(d, &discover, "cannot create");
    assert_eq!(proof, fs::read(d.join("plan.json")).unwrap());
    fail(
        d,
        &args("discover", &["--bytes", "31", "--output", "forbidden.json"]),
        "smallest searched",
    );
    assert!(!d.join("forbidden.json").exists());
    fail(
        d,
        &args("discover", &["--uses", "0"]),
        "positive reuse count",
    );
    fail(
        d,
        &args("discover", &["--uses", "1", "--uses", "2"]),
        "duplicate option",
    );
    fail(
        d,
        &["discover", "initial.ebob", "--bank", "bank.json"],
        "external --expect",
    );

    let mut plan: Value = serde_json::from_slice(&proof).unwrap();
    plan["blocks"][0]["hex"] = json!("00".repeat(16));
    fs::write(d.join("plan.json"), plan.to_string()).unwrap();
    fail(d, &verify, "decoder mismatch");
    fail(d, &replay, "decoder mismatch");
    let mut plan: Value = serde_json::from_slice(&proof).unwrap();
    plan["dispatch"] = json!({"kind":"sequential","routes":"00"});
    fs::write(d.join("plan.json"), plan.to_string()).unwrap();
    fail(d, &verify, "unknown field");
}
