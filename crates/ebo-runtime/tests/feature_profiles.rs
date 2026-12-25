//! The same interpreter and generic host contracts in a full or CPU-only build.
use ebo_modules::{Program, Source};
use ebo_runtime::{
    lang::{Host, Tool},
    program::{Engine, Value, native, vm::Prepared},
};

fn link(text: &str) -> Program {
    Program::link(Source::new("feature-profile.ebo", text), |_, path| {
        Err(format!("unexpected module {path}"))
    })
    .unwrap()
}

#[test]
fn cpu_runtime_keeps_value_layout_and_exact_calls() {
    assert_eq!(std::mem::size_of::<Value>(), 24);
    let program = link("...std::prelude. pub run(x: Int): Int = x * 2 + 1.");
    let mut prepared = Prepared::new(&program);
    for n in [0, 1, -5, 11] {
        let (value, _) = prepared.call("run", vec![Value::Integer(n)]).unwrap();
        assert!(matches!(value, Value::Integer(v) if v == n * 2 + 1));
    }
    let jitter = prepared.try_enable_jit();
    if cfg!(all(feature = "jit", not(target_family = "wasm"))) {
        assert!(jitter.is_ok());
    } else {
        assert!(jitter.unwrap_err().contains("not available in this build"));
    }
    assert!(matches!(
        prepared.call("run", vec![Value::Integer(6)]).unwrap().0,
        Value::Integer(13)
    ));
}

fn command_program() -> Program {
    Tool::link(
        "external-command.ebo",
        r#"...std::prelude.
        {null} = std::json.
        {ask, finish, follow} = src::steps.
        pub start(x) = ask("double", x, null(), done).
        pub resume(step, ok, answer) = follow(step, ok, answer).
        done(s, answer) = finish(answer + 1)."#,
    )
    .unwrap()
}

#[test]
fn external_command_links_and_calls_only_its_host() {
    struct Counter(usize);
    impl Host for Counter {
        fn perform(&mut self, primitive: &str, input: Value) -> Result<Value, String> {
            self.0 += 1;
            match (primitive, input) {
                ("double", Value::Integer(n)) if n >= 0 => Ok(Value::Integer(n * 2)),
                _ => Err("host refused".into()),
            }
        }
    }
    let command = Tool::external(&[], command_program);
    let mut host = Counter(0);
    assert!(matches!(
        command
            .run("start", vec![Value::Integer(7)], &mut host)
            .unwrap(),
        Value::Integer(15)
    ));
    assert_eq!(
        command
            .run("start", vec![Value::Integer(-1)], &mut host)
            .err()
            .unwrap(),
        "host refused"
    );
    assert_eq!(host.0, 2);
}

#[test]
fn reflection_and_graph_invocation_are_not_accelerators() {
    let code = serde_json::to_string("...std::prelude. pub run(x: Int): Int=x*3.").unwrap();
    let program = link(&format!(
        r#"...std::prelude. ...std::logic::prelude.
        g=reflect(parseProgram({code})).
        result=invokeGraph(g,"run",[7],(inputs:["Int"],output:"Int",fuel:1000))==21."#
    ));
    let mut denied = |_: &str, _: &str| Err("no external data".into());
    let report = Engine::new(&program, &mut denied)
        .run_checked(Some("result"))
        .unwrap();
    assert!(matches!(&report.values[0].1, Value::Bool(true)));
}

#[test]
fn shader_text_generation_does_not_require_a_device() {
    let program = link("...std::prelude. pub f(x: Float32): Float32 = x + Float32(1).");
    let function = native::lower(&program, "f").unwrap();
    assert!(!function.wgsl().unwrap().is_empty());
    assert!(!function.metal().unwrap().is_empty());
    #[cfg(all(not(feature = "webgpu"), not(target_family = "wasm")))]
    assert!(
        native::webgpu::Kernel::new(&function)
            .err()
            .unwrap()
            .contains("not enabled in this build")
    );
    #[cfg(not(feature = "metal"))]
    {
        assert!(
            native::gpu::Kernel::new(&function)
                .err()
                .unwrap()
                .contains("not enabled in this build")
        );
        assert!(
            ebo_runtime::program::probe_metal()
                .unwrap_err()
                .contains("not enabled in this build")
        );
        assert!(
            ebo_runtime::tensor::metal_counts(&[1], &[1], 1)
                .unwrap_err()
                .contains("not enabled in this build")
        );
    }
}
