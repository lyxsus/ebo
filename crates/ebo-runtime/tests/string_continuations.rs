use ebo_modules::{Program, Source};
use ebo_runtime::program::{Engine, Value};

fn run(source: &str) -> Value {
    let program = Program::link(Source::new("continued.ebo", source), |_, _| {
        Err("no imports".into())
    })
    .unwrap();
    let mut deny = |_: &str, _: &str| Err("no reads".into());
    let report = Engine::new(&program, &mut deny)
        .run_checked(Some("result"))
        .unwrap();
    report.values[0].1.clone()
}

#[test]
fn native_plain_string_preserves_literal_newline_and_escaped_space() {
    let value = run("pub result = \"hello \\\n    \\u0020world\\nreal newline 😀\".");
    assert!(matches!(value,Value::String(ref text) if text=="hello  world\nreal newline 😀"));
}

#[test]
fn native_continued_binary_literal_is_same_byte_sequence() {
    let value =
        run("...std::prelude. ...std::binary::prelude. pub result = toHex(hex\"ab\\\n    cd\").");
    assert!(matches!(value,Value::String(ref text) if text=="abcd"));
}

#[test]
fn plus_joins_strings() {
    let value = run("name = \"Ada\". pub result = \"hello, \" + name + \"!\".");
    assert!(matches!(value,Value::String(ref text) if text=="hello, Ada!"));
}

#[test]
fn plus_joins_strings_in_compiled_loops() {
    let value = run("...std::prelude. ...std::nn. ...std::collections.
         add(all, i) = all + \"ab\".
         greet(a: String, b: String): String = a + b.
         pub result = greet(iterate(\"\", 5000, add), \"!\").");
    assert!(matches!(value,Value::String(ref text) if *text == ("ab".repeat(5000) + "!").as_str()));
}

#[test]
#[should_panic(expected = "expected")]
fn plus_does_not_join_a_string_and_a_number() {
    run("pub result = \"layer \" + 3.");
}
