//! Exercise a clean offline package, compare both execution paths and replay
//! every sufficient reply. The policy and scalar gradient live in atlas.ebo.
use super::*;
fn stage(from: &Path, to: &Path) -> Result<()> {
    fs::create_dir(to)?;
    for item in fs::read_dir(from)? {
        let item = item?;
        if item.file_name() == ".ebo" {
            continue;
        }
        let target = to.join(item.file_name());
        let kind = item.file_type()?;
        if kind.is_dir() {
            stage(&item.path(), &target)?;
        } else {
            ensure!(kind.is_file(), "unexpected Atlas link");
            fs::copy(item.path(), target)?;
        }
    }
    Ok(())
}
fn list(v: &Value) -> Result<&[Value]> {
    Ok(v.as_array().context("expected array")?)
}
fn flat(tree: &Value) -> Result<Value> {
    let layers = if tree.is_array() {
        [&tree[0][0], &tree[1][0]]
    } else {
        [&tree["first"]["weights"], &tree["second"]["weights"]]
    };
    let mut values = vec![];
    for layer in layers {
        values.extend_from_slice(list(&layer["preview"])?);
    }
    Ok(Value::Array(values))
}
fn questions(cli: &Path, dir: &Path, oracle: &Value) -> Result<()> {
    let session = |args: &[&str]| -> Result<Value> {
        Ok(serde_json::from_slice(&run(Command::new(cli)
            .current_dir(dir)
            .args([
                "app",
                "session",
                args[0],
                "--locked",
                "--offline",
                "atlas/main.ebo",
            ])
            .args(&args[1..]))?)?)
    };
    for goal in ["noLeader", "strictlyAhead", "tied"] {
        let expected = &oracle[goal];
        let state = session(&["start", &format!("pending::{goal}"), "oracle", goal])?;
        let request = &state["pending"];
        if expected[0] == expected[1] && expected[1] == expected[2] {
            ensure!(
                request.is_null() && state["result"] == expected[0],
                "unnecessary request for {goal}"
            );
            continue;
        }
        let (channel, replies) = if expected[1] == expected[2] {
            ("workloadIsZero", vec![json!(true), json!(false)])
        } else {
            ("workload", vec![json!(0), json!(1), json!(2)])
        };
        ensure!(request["channel"] == channel, "wrong request for {goal}");
        for (i, value) in replies.iter().enumerate() {
            fs::write(
                dir.join("reply"),
                serde_json::to_vec(&json!({"id":request["id"],"value":value}))?,
            )?;
            let end = format!("{goal}-{i}");
            let result = session(&["resume", goal, "reply", &end, "--permit", channel])?;
            ensure!(
                result["result"] == expected[i] && result == session(&["replay", &end])?,
                "{goal} replay mismatch"
            );
        }
    }
    Ok(())
}
fn timeline(mut rows: Value, mut reference: Value, oracle: &Value) -> Result<()> {
    let frames = list(&oracle["frames"])?;
    ensure!(
        frames.len() == 7 && list(&rows)?.len() == 7 && list(&reference)?.len() == 7,
        "wrong timeline length"
    );
    for (data, n) in [(&mut rows, 4), (&mut reference, 7)] {
        let mut calls = 0;
        for frame in data.as_array_mut().unwrap() {
            calls += frame["execution"]["calls"]
                .as_u64()
                .context("missing execution calls")?;
            frame.as_object_mut().unwrap().remove("execution");
        }
        ensure!(calls == n, "expected {n} calls, got {calls}");
    }
    ensure!(rows == reference, "optimized timeline changed");
    for (frame, expected) in list(&rows)?.iter().zip(frames) {
        let pairs = list(&frame["pairs"]["keys"])?;
        let keys = list(&expected["pairs"])?;
        ensure!(
            pairs.len() == keys.len() && keys.iter().all(|key| pairs.contains(key)),
            "paper keys"
        );
        ensure!(
            frame["pairs"]["witness_count"] == expected["witnesses"]
                && frame["leaders"] == expected["leaders"],
            "witnesses or leaders"
        );
        let items = list(&frame["cards"]["items"])?;
        let want = list(&expected["items"])?;
        ensure!(items.len() == want.len(), "card count");
        for (card, row) in items.iter().zip(want) {
            ensure!(
                card["key"] == json!(["https://atlas.example/q", row["name"]]),
                "card order"
            );
            TOL.check(&card["score"], &row["score"])?;
            let detail = list(&frame["details"]["values"])?
                .iter()
                .find(|d| d["key"] == row["name"])
                .context("missing reviewer")?;
            for k in ["breadth", "workload", "observed"] {
                TOL.check(&detail[k], &row[k])?;
            }
        }
    }
    Ok(())
}
const TOL: Tolerance = Tolerance {
    atol: 1e-12,
    rtol: 0.,
};
pub(super) fn check(cli: &Path) -> Result<()> {
    let temp = tempfile::tempdir()?;
    let dir = temp.path();
    let app = dir.join("atlas");
    stage(&root().join("integration/atlas"), &app)?;
    let lock = app.join("package.lock.ebo");
    let original = fs::read(&lock)?;
    run(Command::new(cli).current_dir(dir).args([
        "package",
        "fetch",
        "--locked",
        "--offline",
        "atlas/main.ebo",
    ]))?;
    ensure!(original == fs::read(lock)?, "package lock changed");
    let oracle: Value = serde_json::from_slice(&run(Command::new(cli)
        .arg("apply")
        .arg(Path::new(BASE).join("workloads/atlas.ebo"))
        .args(["oracle", "[]"]))?)?;
    let select = |args: &[&str]| -> Result<Value> {
        let raw = run(Command::new(cli)
            .current_dir(dir)
            .args(["run", "--json", "--checked", "--offline", "--locked"])
            .args(args)
            .arg("atlas/main.ebo"))?;
        Ok(serde_json::from_slice::<Value>(&raw)?["values"].take())
    };
    let values = select(&[])?;
    let c = select(&["--select", "controls::numeric"])?["controls::numeric"].take();
    ensure!(c["packed"] == true, "lost packed training");
    for k in ["inputs", "labels"] {
        TOL.check(&values[k]["preview"], &oracle[k])?;
    }
    TOL.check(&values["losses"], &oracle["losses"])?;
    for (tree, key) in [
        (&c["firstWeights"], "firstWeights"),
        (&c["gradient"], "grad"),
        (&c["listGradient"], "grad"),
        (&c["listWeights"], "weights"),
        (&values["weights"], "weights"),
        (&values["resumedWeights"], "weights"),
    ] {
        TOL.check(&flat(tree)?, &oracle[key]).with_context(|| key)?;
    }
    TOL.check(&c["firstScores"]["preview"], &oracle["firstScores"])?;
    for k in ["predictions", "reloaded"] {
        TOL.check(&values[k]["preview"], &oracle["scores"])?;
    }
    ensure!(
        values["strictWins"] == oracle["strictlyAhead"]
            && values["strictWins"] == json!([true, false, false]),
        "ranking"
    );
    timeline(
        select(&["--select", "timeline"])?["timeline"].take(),
        select(&["--select", "timeline", "--reference"])?["timeline"].take(),
        &oracle,
    )?;
    questions(cli, dir, &oracle)
}
