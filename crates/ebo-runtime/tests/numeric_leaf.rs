use ebo_modules::{Program, Source};
use ebo_runtime::program::{Engine, Value};

fn verify(source: &str) {
    let program = Program::link(Source::new("numeric-leaf.ebo", source), |_, _| {
        Err("unexpected external module".into())
    })
    .unwrap();
    let mut deny = |_: &str, _: &str| Err("unexpected read".into());
    let report = Engine::new(&program, &mut deny)
        .run_checked(Some("result"))
        .unwrap();
    assert!(matches!(&report.values[0].1, Value::Bool(true)));
}

#[test]
fn checked_tensor_products_keep_exact_answers() {
    for dtype in ["Float32", "Float64"] {
        verify(&format!(
            r#"...std::prelude. ...std::nn::prelude.
            a={dtype}[[1,2],[3,4]].
            b={dtype}[[5,6],[7,8]].
            result=toList(a @ b)==toList({dtype}[[19,22],[43,50]])
                &toList(a @ transpose(b,0,1))==toList({dtype}[[17,23],[39,53]])."#
        ));
    }
}

#[test]
fn checked_scalar_math_and_fusion_share_the_same_numeric_leaf() {
    verify(
        r#"...std::prelude. ...std::nn::prelude.
        a=Float32[[1,2],[3,4]].
        result=toList(a*a+Float32[[3,2],[1,0]])==toList(Float32[[4,6],[10,16]])
            &toList(softmax(Float32[[0,0]]))==toList(Float32[[0.5,0.5]])."#,
    );
}
