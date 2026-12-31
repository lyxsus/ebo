mod common;
use common::{example, failure, invoke, put, report, success};
use ebo_binary::{Archive, Scalar, Tensor};
use serde_json::{Value, json};
use std::{collections::BTreeMap, fs, path::Path, process::Command};

fn evaluate(s: &str) -> Value {
    let tmp = tempfile::tempdir().unwrap();
    let src = put(tmp.path(), "example.ebo", s);
    report(
        tmp.path(),
        &src,
        &["run", "--checked", "--json", "--select", "test"],
    )["values"]["test"]
        .clone()
}

#[test]
fn projection_broadcast_and_fold() {
    let value = evaluate(
        r#"
 x=Float32[[1,2],[3,4]].
 w=BFloat16[[2,0],[0,1],[2,1]].
 projected=x @ transpose(w,0,1).
 wt=transpose(w,0,1).
 step(x,i)=x+i.
 test=[toList(projected),projected==matmul(x,wt),toList(iterate(x,2,step)),toList((x-Float32[1,1])*2),argmax(Float32[5,5,2])].
 "#,
    );
    assert_eq!(
        value,
        json!([
            [[2., 2., 4.], [6., 4., 10.]],
            true,
            [[2., 3.], [4., 5.]],
            [[0., 2.], [4., 6.]],
            0
        ])
    );
    let t = tempfile::tempdir().unwrap();
    for name in [
        "greedy",
        "gpt2",
        "qwen3",
        "gpt2-cached",
        "qwen3-cached",
        "gpt2-int8",
        "qwen3-int8",
        "qwen3-affine",
        "adapter-feedback",
    ] {
        let path = example(&format!("transformers/{name}.ebo"));
        success(invoke(t.path(), &path, &["check"]));
        if name == "greedy" {
            let r = report(
                t.path(),
                &path,
                &["run", "--checked", "--json", "--select", "generated"],
            );
            assert_eq!(r["values"]["generated"], json!([0, 1, 2, 3, 0, 1, 2, 3]));
        }
    }
}

#[test]
fn causal_prefix_is_invariant_and_rotary_matches_split_half() {
    let r = evaluate(
        r#"
 a = Float32[[[0,0],[0,0]],[[0,0],[0,0]]].
 v = Float32[[[1,2],[3,4]],[[5,6],[7,8]]].
 changed=Float32[[[1,2],[300,400]],[[5,6],[700,800]]].
 full=causalAttention(a,a,v).
 alt=causalAttention(a,a,changed).
 test=[toList(full),slice(full,1,0,1)==slice(alt,1,0,1),toList(rope(Float32[[1,0],[1,0]],10000,0)),toList(softmax(Float32[10000,10000]))].
 "#,
    );
    assert_eq!(r[0], json!([[[1., 2.], [2., 3.]], [[5., 6.], [6., 7.]]]));
    assert_eq!(r[1], true);
    assert!((r[2][1][0].as_f64().unwrap() - 1f64.cos()).abs() < 1e-6);
    assert!((r[2][1][1].as_f64().unwrap() - 1f64.sin()).abs() < 1e-6);
    assert_eq!(r[3], json!([0.5, 0.5]));
}

#[test]
fn future_tokens_never_receive_mass_even_at_f32_min() {
    let v = evaluate(
        r#"x: Float32[2,2] = hex"ffff7fff000000000000000000000000". test=toList(softmax(causalMask(x)))."#,
    );
    assert_eq!(v, json!([[1., 0.], [0.5, 0.5]]));
}

#[test]
fn norms_and_activations() {
    let r = evaluate(
        r#"
 x=Float32[-1,0,1].
 g=Float32[1,1,1].
 test=[toList(layerNorm(x,g,g,0.00001)),toList(rmsNorm(x,g,0.00001)),toList(gelu(x)),toList(silu(x)),toList(geluNew(x))].
 "#,
    );
    for (i, y) in [2.2247357, 1.2247357, 0.8413447, 0.7310586, 0.841192]
        .iter()
        .enumerate()
    {
        assert!((r[i][2].as_f64().unwrap() - y).abs() < 1e-5, "{r}");
    }
}

#[test]
fn bad_shapes_and_invalid_values_refuse() {
    let d = tempfile::tempdir().unwrap();
    for (expr, msg) in [
        ("Float32[[1]] @ Float32[[2],[3]]", "dimensions"),
        ("Float32[1,2] + Float32[1,2,3]", "broadcast"),
        ("rope(Float32[[1]],100,0)", "even"),
        ("layerNorm(Float32[1],Float32[1],Float32[1],0)", "epsilon"),
        (r#"softmax(tensor("Float32",[]))"#, "nonempty"),
        ("iterate(0,3,1)", "binary function"),
        ("chunk(Float32[1,2],3)", "divisible"),
    ] {
        let p = put(
            d.path(),
            "invalid.ebo",
            &format!("bad(x,i)=x. test={expr}."),
        );
        failure(invoke(d.path(), &p, &["run", "--checked"]), msg);
    }
}

fn generate(dir: &Path, ids: &str) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_ebo"))
        .current_dir(dir)
        .args(["model", "generate", "model.ebo", ".", ids, "--steps", "3"])
        .output()
        .unwrap()
}
#[test]
fn local_checkpoint_generation_stops_on_eos_and_checks_index() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    put(
        d,
        "model.ebo",
        r#"step(x,i)=x+0.
        hidden=iterate(gather(weights::("h.0.matrix"),tokens),2,step).
        logits=hidden."#,
    );
    put(
        d,
        "config.json",
        r#"{"vocab_size":3,"eos_token_id":2,"n_positions":8}"#,
    );
    let a = Tensor::from_values(
        "Float32".parse().unwrap(),
        vec![3, 3],
        &[0., 1., 0., 0., 0., 1., 1., 0., 0.].map(Scalar::Float),
    )
    .unwrap();
    let raw =
        Archive::encode(&BTreeMap::from([("h.0.matrix".into(), a)]), BTreeMap::new()).unwrap();
    fs::write(d.join("weights.safetensors"), raw.as_slice()).unwrap();
    put(
        d,
        "model.safetensors.index.json",
        r#"{"weight_map":{"h.0.matrix":"weights.safetensors"}}"#,
    );
    let got: Value = serde_json::from_str(&success(generate(d, "[0]"))).unwrap();
    assert_eq!(got["generated"], json!([1, 2]));
    let sampled = |p: &str| {
        Command::new(env!("CARGO_BIN_EXE_ebo"))
            .current_dir(d)
            .args([
                "model",
                "generate",
                "model.ebo",
                ".",
                "[0]",
                "--steps",
                "3",
                "--top-k",
                "1",
                "--seed",
                "42",
                "--top-p",
                p,
                "--temperature",
                "0.8",
            ])
            .output()
            .unwrap()
    };
    let report: Value = serde_json::from_str(&success(sampled("0.9"))).unwrap();
    assert_eq!(report["generated"], got["generated"]);
    assert_eq!(report["sampling"]["seed"], 42);
    failure(sampled("0"), "sampling");
    let trace = || {
        Command::new(env!("CARGO_BIN_EXE_ebo"))
            .current_dir(d)
            .args([
                "model",
                "generate",
                "model.ebo",
                ".",
                "[0]",
                "--steps",
                "3",
                "--trace",
                "trace.safetensors",
            ])
            .output()
            .unwrap()
    };
    success(trace());
    let archive = Archive::decode(fs::read(d.join("trace.safetensors")).unwrap().into()).unwrap();
    let tensors = archive.tensors();
    assert_eq!(tensors.len(), 4);
    assert_eq!(tensors["logits"].shape(), &[1, 3]);
    for key in ["state.0", "state.1", "state.2"] {
        assert_eq!(tensors[key], tensors["logits"]);
    }
    assert!(!trace().status.success());
    failure(generate(d, "[3]"), "vocabulary");
    put(
        d,
        "model.safetensors.index.json",
        r#"{"weight_map":{"h.0.matrix":"../weights.safetensors"}}"#,
    );
    failure(generate(d, "[0]"), "shard filename");
}

#[test]
fn fused_paths_preserve_results_and_name_resolution() {
    let got = evaluate(
        "x=Float32[[1,2],[3,4]]. b=Float32[1,-1]. masked=causalMask(x). test=[addmm(b,x,x)==((x @ x)+b),softmax(causalMask(x))==softmax(masked)].",
    );
    assert_eq!(got, json!([true, true]));
    assert_eq!(
        evaluate(
            "causalMask(x)=x. x=Float32[[1,2],[3,4]]. test=softmax(causalMask(x))==softmax(x)."
        ),
        json!(true)
    );
}
#[test]
fn prompt_chunks_preserve_absolute_positions_full_logits_and_sampling_state() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    put(
        d,
        "config.json",
        r#"{"vocab_size":3,"max_position_embeddings":100}"#,
    );
    let w = Tensor::from_values(
        "Float32".parse().unwrap(),
        vec![3, 3],
        &[1., 0., 0., 0., 1., 0., 0., 0., 1.].map(Scalar::Float),
    )
    .unwrap();
    let raw = Archive::encode(&BTreeMap::from([("w".into(), w)]), BTreeMap::new()).unwrap();
    fs::write(d.join("model.safetensors"), raw.as_slice()).unwrap();
    put(
        d,
        "test.ebo",
        r#"
    n=count(tokens).
    x=reshape(gather(weights::w,tokens),[1,n,3]).
    h=reshape(cachedAttention(x,x,x,0),[n,3]).
    logits=h+reshape(toFloat32(arange(position,position+n,1)),[n,1]).
    "#,
    );
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_ebo"))
            .current_dir(d)
            .args([
                "model",
                "generate",
                "test.ebo",
                ".",
                "[2,2,1,0,1,2,1]",
                "--steps",
                "4",
                "--temperature",
                "0.8",
                "--seed",
                "23",
                "--plan",
            ])
            .args(args)
            .output()
            .unwrap()
    };
    let reference: Value =
        serde_json::from_str(&success(run(&["--kv-cache", "--logits", "ref"]))).unwrap();
    for size in [1, 2, 3, 4, 7, 10] {
        let file = format!("out{size}");
        let result: Value = serde_json::from_str(&success(run(&[
            "--kv-cache",
            "--prefill-chunk",
            &size.to_string(),
            "--logits",
            &file,
        ])))
        .unwrap();
        assert_eq!(result["tokens"], reference["tokens"]);
        assert_eq!(
            fs::read(d.join(file)).unwrap(),
            fs::read(d.join("ref")).unwrap()
        );
        assert_eq!(result["plan"]["prefill"]["passes"], 7usize.div_ceil(size));
    }
    failure(run(&["--prefill-chunk", "1"]), "--kv-cache");
    failure(run(&["--prefill-chunk", "0", "--kv-cache"]), "between");
    failure(
        run(&["--prefill-chunk", "2", "--kv-cache", "--trace", "bad"]),
        "single prefill",
    );
    assert!(!d.join("bad").exists());
}

/// A checkpoint whose next token depends only on the current one, with a
/// word-level tokenizer and a template that forgets nothing.
fn chat_model(d: &Path) {
    let words = ["<u>", "<a>", "<e>", "hello", "there", "friend"];
    let vocab: serde_json::Map<String, Value> = words
        .iter()
        .enumerate()
        .map(|(i, w)| (w.to_string(), json!(i)))
        .collect();
    let special: Vec<_> = (0..3)
        .map(|i| {
            json!({"id":i,"content":words[i],"single_word":false,"lstrip":false,"rstrip":false,
                "normalized":false,"special":true})
        })
        .collect();
    let tokenizer = json!({"version":"1.0","truncation":null,"padding":null,"added_tokens":special,
        "normalizer":null,"pre_tokenizer":{"type":"Whitespace"},"post_processor":null,"decoder":null,
        "model":{"type":"WordLevel","vocab":vocab,"unk_token":"<e>"}});
    put(d, "tokenizer.json", &tokenizer.to_string());
    put(
        d,
        "tokenizer_config.json",
        r#"{"chat_template":"{% for m in messages %}{{ '<u>' if m.role == 'user' else '<a>' }} {{ m.content }} <e> {% endfor %}<a>"}"#,
    );
    put(
        d,
        "config.json",
        r#"{"vocab_size":6,"eos_token_id":2,"max_position_embeddings":64}"#,
    );
    // <a> -> hello -> there -> friend -> <e>.
    let next = [0, 3, 0, 4, 5, 2];
    let table: Vec<_> = (0..36)
        .map(|i| Scalar::Float(if i % 6 == next[i / 6] { 1. } else { 0. }))
        .collect();
    let w = Tensor::from_values("Float32".parse().unwrap(), vec![6, 6], &table).unwrap();
    let raw = Archive::encode(&BTreeMap::from([("w".into(), w)]), BTreeMap::new()).unwrap();
    fs::write(d.join("model.safetensors"), raw.as_slice()).unwrap();
    // Zero values make attention a no-op that still checks every position.
    put(
        d,
        "chat.ebo",
        r#"
    n=count(tokens).
    x=reshape(gather(weights::w,tokens),[1,n,6]).
    hidden=reshape(x+cachedAttention(x,x,x*0,0),[n,6]).
    logits=hidden.
    "#,
    );
}
fn chat(d: &Path, input: &str, flags: &[&str]) -> std::process::Output {
    use std::io::Write;
    let mut child = Command::new(env!("CARGO_BIN_EXE_ebo"))
        .current_dir(d)
        .args(["chat", ".", "--device", "cpu"])
        .args(flags)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    // The process may refuse its options before it reads any input.
    let _ = child.stdin.take().unwrap().write_all(input.as_bytes());
    child.wait_with_output().unwrap()
}

#[test]
fn chat_streams_replies_across_turns_and_stops_at_eos() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    chat_model(d);
    let program = ["--program", "chat.ebo"];
    assert_eq!(
        success(chat(d, "hello\n\nthere friend\n/reset\nhello\n", &program)),
        "hello there friend\n".repeat(3)
    );
    assert_eq!(
        success(chat(
            d,
            "hello\n/exit\nhello\n",
            &["--program", "chat.ebo", "--max-tokens", "2"]
        )),
        "hello there\n"
    );
    let stats = chat(d, "hello\n", &["--program", "chat.ebo", "--stats"]);
    let line = String::from_utf8(stats.stderr).unwrap();
    // Prompt <u> hello <e> <a>, then three reply tokens.
    assert!(
        line.contains("[3 tokens") && line.contains("context 7/64"),
        "{line}"
    );
}

#[test]
fn chat_refuses_unknown_models_bad_flags_and_a_full_context() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    chat_model(d);
    failure(chat(d, "hello\n", &[]), "no bundled program");
    failure(
        chat(d, "", &["--program", "chat.ebo", "--top-p", "0"]),
        "sampling",
    );
    failure(chat(d, "", &["--program"]), "Usage: ebo chat");
    failure(
        chat(d, "hello\n", &["--program", "chat.ebo", "--context", "4"]),
        "context holds 4",
    );
}

#[test]
fn choices_override_the_highest_score_and_skip_forced_passes() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    chat_model(d);
    let run = |prompt: &[&str], choices: &str, flags: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_ebo"))
            .current_dir(d)
            .args(["model", "generate", "chat.ebo", "."])
            .args(prompt)
            .args(["--steps", "4", "--kv-cache", "--choices", choices])
            .args(flags)
            .output()
            .unwrap()
    };
    let read = |out| serde_json::from_str::<Value>(&success(out)).unwrap();
    let text = ["--prompt", "<a>"];
    // Unconstrained, <a> continues with hello there friend <e>.
    for flags in [&[][..], &["--temperature", "0.8", "--seed", "5"]] {
        let got = read(run(&text, r#"["friend hello", "there"]"#, flags));
        let choice = got["choice"].as_str().unwrap();
        assert!(["friend hello", "there"].contains(&choice), "{got}");
        assert_eq!(got["text"], choice);
    }
    // The model prefers to continue, or to stop where hello leads nowhere.
    let got = read(run(&text, r#"["hello", "hello there"]"#, &[]));
    assert_eq!(got["choice"], "hello there");
    assert_eq!(got["generated"], json!([3, 4]));
    let got = read(run(&text, r#"["friend", "friend there"]"#, &[]));
    assert_eq!(got["choice"], "friend");
    assert_eq!(got["generated"], json!([5, 2]));
    // After the first choice, the forced 5 is read without scores and the
    // next token alone predicts.
    let got = read(run(
        &["[1]"],
        "[[3,5,4],[3,5,3,3]]",
        &["--plan", "--prefill-chunk", "1"],
    ));
    // Tied scores resolve to the lowest allowed ID.
    assert_eq!(got["choice"], json!([3, 5, 3, 3]));
    let one = read(run(&["[1]"], "[[3,5,4,4]]", &["--plan"]));
    assert_eq!(one["generated"], json!([3, 5, 4, 4]));
    let passes = |r: &Value| -> u64 {
        let plan = r["plan"]["operations"].as_object().unwrap();
        plan.iter()
            .filter(|(name, _)| name.starts_with("attention"))
            .map(|(_, n)| n.as_u64().unwrap())
            .sum()
    };
    assert_eq!((passes(&got), passes(&one)), (3, 1));

    put(d, "ids.json", r#"["there"]"#);
    assert_eq!(read(run(&text, "@ids.json", &[]))["choice"], "there");
    failure(run(&text, r#"["missing"]"#, &[]), "cannot reproduce");
    failure(run(&["[1]"], "[[3,3,3,3,3]]", &[]), "--steps 5");
}

#[test]
fn chat_choices_restrict_every_turn() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    chat_model(d);
    let with = |choices, more: &[&str]| {
        let flags = [&["--program", "chat.ebo", "--choices", choices], more].concat();
        chat(d, "hello\nthere\n", &flags)
    };
    assert_eq!(
        success(with(r#"["friend there hello", "friend there there"]"#, &[])),
        "friend there hello\n".repeat(2)
    );
    assert_eq!(
        success(with(r#"["friend", "friend there"]"#, &[])),
        "friend\n".repeat(2)
    );
    failure(with(r#"["there"]"#, &["--think"]), "--think");
    failure(
        with(r#"["there there"]"#, &["--max-tokens", "1"]),
        "--max-tokens 2",
    );
    failure(
        with(r#"["there there there"]"#, &["--context", "6"]),
        "context holds 6",
    );
}

#[test]
fn records_hold_allowed_values_in_the_written_order() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    chat_model(d);
    // One token per character. The scores always prefer the next ID, which
    // is rarely a permitted one.
    let letters: Vec<char> = (' '..='~').collect();
    let vocab: serde_json::Map<String, Value> = letters
        .iter()
        .enumerate()
        .map(|(i, c)| (c.to_string(), json!(i)))
        .collect();
    let n = letters.len();
    let tokenizer = json!({"version":"1.0","truncation":null,"padding":null,"added_tokens":[],
        "normalizer":null,"pre_tokenizer":null,"post_processor":null,"decoder":{"type":"Fuse"},
        "model":{"type":"BPE","vocab":vocab,"merges":[],"dropout":null,"unk_token":null,
            "continuing_subword_prefix":null,"end_of_word_suffix":null,"fuse_unk":false}});
    put(d, "tokenizer.json", &tokenizer.to_string());
    put(
        d,
        "config.json",
        &json!({"vocab_size":n,"max_position_embeddings":256}).to_string(),
    );
    let table: Vec<_> = (0..n * n)
        .map(|i| Scalar::Float(if i % n == (i / n + 1) % n { 1. } else { 0. }))
        .collect();
    let w = Tensor::from_values("Float32".parse().unwrap(), vec![n, n], &table).unwrap();
    let raw = Archive::encode(&BTreeMap::from([("w".into(), w)]), BTreeMap::new()).unwrap();
    fs::write(d.join("model.safetensors"), raw.as_slice()).unwrap();
    let program = fs::read_to_string(d.join("chat.ebo")).unwrap();
    put(d, "chat.ebo", &program.replace("n,6]", &format!("n,{n}]")));
    let record = r#"{"source":["doc-1","doc-17","doc-23"],"ok":[true,false],"a":[1,null]}"#;
    let run = |flags: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_ebo"))
            .current_dir(d)
            .args(["model", "generate", "chat.ebo", ".", "--prompt", "?"])
            .args(flags)
            .arg("--kv-cache")
            .output()
            .unwrap()
    };
    for more in [&[][..], &["--temperature", "2", "--seed", "4"]] {
        let flags = [&["--steps", "60", "--record", record], more].concat();
        let got: Value = serde_json::from_str(&success(run(&flags))).unwrap();
        let text = got["text"].as_str().unwrap().strip_prefix('?').unwrap();
        assert!(text.starts_with(r#"{"source": "doc-"#), "{text}");
        assert_eq!(serde_json::from_str::<Value>(text).unwrap(), got["record"]);
        assert!(text.find("ok") < text.find(r#""a""#), "{text}");
        let ids = json!(["doc-1", "doc-17", "doc-23"]);
        assert!(ids.as_array().unwrap().contains(&got["record"]["source"]));
    }
    failure(run(&["--steps", "9", "--record", record]), "--steps");
    failure(
        run(&["--steps", "9", "--record", record, "--choices", "[]"]),
        "exclude",
    );
    failure(
        run(&["--steps", "9", "--record", r#"{"a":[1],"a":[2]}"#]),
        "repeats",
    );
}

#[cfg(unix)]
#[test]
fn protected_prefix_is_opt_in_atomic_and_bound_to_the_request() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path().canonicalize().unwrap();
    chat_model(&d);
    let dir = d.join("prefix");
    let key = d.join("key");
    fs::create_dir(&dir).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
    fs::write(&key, [41u8; 32]).unwrap();
    fs::set_permissions(&key, fs::Permissions::from_mode(0o600)).unwrap();
    let command = |backend: &str, profile: &str| {
        let mut c = Command::new(env!("CARGO_BIN_EXE_ebo"));
        c.current_dir(&d)
            .env("EBO_KV_BACKEND", backend)
            .env("EBO_KV_PREFIX_DIR", &dir)
            .env("EBO_KV_KEY_FILE", &key)
            .env("EBO_KV_PROFILE", profile)
            .env("EBO_KV_STATS", "1")
            .env_remove("EBO_KV_DISK_BYTES")
            .args([
                "model",
                "generate",
                "chat.ebo",
                ".",
                "[3,4,5,1]",
                "--steps",
                "2",
                "--kv-cache",
                "--device",
                "cpu",
                "--prefill-chunk",
                "3",
                "--plan",
            ]);
        c
    };
    let check = |o: std::process::Output, needle: &str| {
        let stderr = String::from_utf8(o.stderr).unwrap();
        assert!(o.status.success() && stderr.contains(needle), "{stderr}");
        serde_json::from_slice::<Value>(&o.stdout).unwrap()["tokens"].clone()
    };
    let uncached_profile = command("auto", "A")
        .env_remove("EBO_KV_PREFIX_DIR")
        .env_remove("EBO_KV_BYTES")
        .output()
        .unwrap();
    check(uncached_profile, "contiguous");
    let reference = check(
        command("contiguous", "A")
            .args(["--logits", "ref"])
            .output()
            .unwrap(),
        "contiguous",
    );
    check(
        command("paged", "A")
            .env_remove("EBO_KV_PREFIX_DIR")
            .output()
            .unwrap(),
        "\"saved\":false",
    );
    failure(
        command("paged", "A")
            .env_remove("EBO_KV_PROFILE")
            .output()
            .unwrap(),
        "EBO_KV_PROFILE",
    );
    failure(
        command("paged", "A")
            .env("EBO_KV_DISK_BYTES", "40")
            .output()
            .unwrap(),
        "quota",
    );
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
    let (a, b) = std::thread::scope(|s| {
        let x = s.spawn(|| command("paged", "A").output().unwrap());
        let y = command("paged", "A").output().unwrap();
        (x.join().unwrap(), y)
    });
    for o in [a, b] {
        assert_eq!(check(o, "paged"), reference);
    }
    let files: Vec<_> = fs::read_dir(&dir)
        .unwrap()
        .map(|x| x.unwrap().path())
        .collect();
    assert_eq!(files.len(), 1);
    let file = &files[0];
    assert_eq!(file.metadata().unwrap().permissions().mode() & 0o077, 0);
    let raw = fs::read(file).unwrap();
    assert!(!raw.windows(8).any(|x| x == b"EBOKV001"));
    for output in [false, true] {
        let mut c = command("paged", "A");
        if output {
            c.args(["--logits", "warm"]);
        }
        assert_eq!(check(c.output().unwrap(), "\"restored\":true"), reference);
    }
    assert_eq!(
        fs::read(d.join("warm")).unwrap(),
        fs::read(d.join("ref")).unwrap()
    );
    check(
        command("paged", "B").output().unwrap(),
        "\"restored\":false",
    );
    fs::set_permissions(&key, fs::Permissions::from_mode(0o644)).unwrap();
    failure(command("paged", "A").output().unwrap(), "private");
    fs::set_permissions(&key, fs::Permissions::from_mode(0o600)).unwrap();
    let mut corrupt = raw.clone();
    corrupt[45] ^= 1;
    for bad in [
        corrupt,
        raw[..raw.len() - 1].to_vec(),
        [&raw[..], &[1]].concat(),
    ] {
        fs::write(file, bad).unwrap();
        let out = command("paged", "A").output().unwrap();
        assert!(!out.status.success() && out.stdout.is_empty());
        assert!(String::from_utf8_lossy(&out.stderr).contains("\"liveBytes\":0"));
    }
    fs::remove_file(file).unwrap();
    symlink(&key, file).unwrap();
    failure(command("paged", "A").output().unwrap(), "KV prefix I/O");
    fs::remove_file(file).unwrap();
    fs::write(file, raw).unwrap();
    fs::set_permissions(file, fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(
        check(command("paged", "A").output().unwrap(), "\"restored\":true"),
        reference
    );
    let graph = d.join("chat.ebo");
    let source = fs::read_to_string(&graph).unwrap();
    fs::write(graph, format!("{source}\n# epoch\n")).unwrap();
    check(
        command("paged", "A").output().unwrap(),
        "\"restored\":false",
    );

    fs::write(d.join("chat.ebo"), source).unwrap();
    let weights = d.join("model.safetensors");
    let original = fs::read(&weights).unwrap();
    let mut modified = original.clone();
    let offset = 8 + u64::from_le_bytes(original[..8].try_into().unwrap()) as usize;
    modified[offset] ^= 1;
    fs::write(&weights, modified).unwrap();
    check(
        command("paged", "A").output().unwrap(),
        "\"restored\":false",
    );
    fs::write(weights, original).unwrap();
    failure(
        command("paged", "A")
            .env("EBO_KV_BYTES", "1")
            .output()
            .unwrap(),
        "invalid KV layer count",
    );
    // The header fits. One byte below the physical 32 x 6 x 2 FP32 page
    // must fail at allocation even though only three rows were serialized.
    failure(
        command("paged", "A")
            .env("EBO_KV_BYTES", "1535")
            .output()
            .unwrap(),
        "KV page budget exhausted",
    );
    fs::write(&key, [42u8; 32]).unwrap();
    check(
        command("paged", "A").output().unwrap(),
        "\"restored\":false",
    );
    fs::write(&key, [41u8; 32]).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
    failure(command("paged", "A").output().unwrap(), "private");
}

#[test]
fn chat_pages_are_released_after_turns_and_reset() {
    use std::io::Write;
    use std::process::Stdio;
    let tmp = tempfile::tempdir().unwrap();
    chat_model(tmp.path());
    let mut child = Command::new(env!("CARGO_BIN_EXE_ebo"))
        .current_dir(tmp.path())
        .args(["chat", ".", "--device", "cpu", "--program", "chat.ebo"])
        .env("EBO_KV_BACKEND", "paged")
        .env("EBO_KV_STATS", "1")
        .env_remove("EBO_KV_PREFIX_DIR")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"hello\nthere friend\n/reset\nhello\n")
        .unwrap();
    let out = child.wait_with_output().unwrap();
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert!(out.status.success(), "{stderr}");
    assert_eq!(out.stdout, b"hello there friend\n".repeat(3));
    let stats: Value =
        serde_json::from_str(stderr.trim().strip_prefix("ebo_kv ").unwrap()).unwrap();
    assert_eq!(stats["backend"], "paged");
    assert!(stats["layers"].as_u64().unwrap() >= 3);
    assert_eq!(stats["liveBytes"], 0);
    assert_eq!(stats["saved"], false);
}
