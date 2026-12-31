//! Compare fresh Ebo CLI and standalone MLX processes on identical greedy continuations.
use serde_json::{Value, json};
use std::{env, path::PathBuf, process::Command, time::Instant};

fn main() {
    let args: Vec<_> = env::args().collect();
    let pair = args.len() == 6 && args[5] == "--mlx-only";
    assert!(
        args.len() == 5 || pair,
        "bench_mlx MODEL CHECKPOINT STEPS REPS [--mlx-only]"
    );
    let model = &args[1];
    let steps: usize = args[3].parse().unwrap();
    let reps: usize = args[4].parse().unwrap();
    assert!(matches!(model.as_str(), "gpt2" | "qwen3") && steps >= 2 && reps > 0);
    let prompts: Value =
        serde_json::from_str(include_str!("../../../conformance/decoder/tokens.json")).unwrap();
    let prompt = json!(&prompts[model].as_array().unwrap()[..5]).to_string();
    let cfg: Value = serde_json::from_slice(
        &std::fs::read(std::path::Path::new(&args[2]).join("config.json")).unwrap(),
    )
    .unwrap();
    let packed = ["quantization", "quantization_config"]
        .iter()
        .any(|k| cfg[*k]["bits"] == 4);
    let suffix = if packed { "-4bit" } else { "" };
    let format = if packed {
        "affine4"
    } else {
        cfg["torch_dtype"].as_str().unwrap_or("dense")
    };
    let bin: PathBuf = env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .into();
    let mut devices = if pair {
        vec!["mlx", "standalone"]
    } else {
        vec!["cpu", "metal", "mlx", "standalone"]
    };
    let mut reference = None;
    let mut mismatch = false;
    for rep in 0..reps {
        for &device in &devices {
            let standalone = device == "standalone";
            let mut cmd = Command::new(bin.join(if standalone { "mlx-peer" } else { "ebo" }));
            cmd.env("EBO_MLX_STATS", "1");
            if standalone {
                cmd.args([model, &args[2], &prompt, &args[3]]);
            } else {
                cmd.env("EBO_TIME_PASSES", "1").args([
                    "model",
                    "generate",
                    &format!("examples/transformers/{model}-cached{suffix}.ebo"),
                    &args[2],
                    &prompt,
                    "--steps",
                    &args[3],
                    "--kv-cache",
                    "--device",
                    device,
                ]);
            }
            let start = Instant::now();
            let output = cmd.output().unwrap();
            let wall = start.elapsed().as_secs_f64();
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(output.status.success(), "{device}: {stderr}");
            let data: Value = serde_json::from_slice(&output.stdout).unwrap();
            let ids = &data["generated"];
            assert_eq!(
                ids.as_array().unwrap().len(),
                steps,
                "early termination on {device}"
            );
            let rate = if standalone {
                data["decode_tps"].as_f64().unwrap()
            } else {
                assert_eq!(data["device"], device);
                assert!(data["fallback"].is_null());
                let ends: Vec<u64> = stderr
                    .lines()
                    .filter_map(|s| s.strip_prefix("ebo_pass_ns "))
                    .map(|s| s.split_whitespace().nth(1).unwrap().parse().unwrap())
                    .collect();
                assert_eq!(ends.len(), steps);
                (steps - 1) as f64 * 1e9 / (ends[steps - 1] - ends[0]) as f64
            };
            mismatch |= reference.get_or_insert_with(|| ids.clone()) != ids;
            let stats = stderr
                .lines()
                .find_map(|s| s.strip_prefix("mlx_stats "))
                .map(|s| serde_json::from_str::<Value>(s).unwrap());
            if standalone || device == "mlx" {
                assert!(stats.is_some(), "missing MLX memory stats")
            }
            println!(
                "{}",
                json!({"model":model,"format":format,"mlx":stats,"rep":rep,"device":device,"wall_s":wall,"decode_tps":rate,"ids":ids})
            );
        }
        devices.rotate_left(1);
    }
    assert!(!mismatch, "token mismatch; see JSONL");
}
