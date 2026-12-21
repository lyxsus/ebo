use rdfx_data::Dataset;
use rdfx_modules::{Program, Source};
use rdfx_runtime::{
    exact::{Atom, Number},
    exchange::{Authority, Description, KERNEL},
    program::{Engine, Value},
};

const SQUARE: &str = include_str!("../../../examples/data/program.rdfx");
fn decode(s: &str) -> Result<Description, String> {
    Description::decode(&Dataset::parse(s).unwrap())
}
fn arg(n: i64) -> Atom {
    Atom::Num(Number::from_integer(n.into()))
}
fn deny(_: &str, _: &str) -> Result<Source, String> {
    panic!("attempt to read host data")
}
fn selected(s: &str, name: &str) -> Result<Value, String> {
    let p = Program::link(Source::new("code.rdfx", s.to_owned()), deny).unwrap();
    Engine::new(&p, &mut deny)
        .select(name)
        .map_err(|e| e.to_string())
}

#[test]
fn decoded_authority_is_never_self_granted() {
    let d = decode(SQUARE).unwrap();
    let args = [arg(7)];
    assert!(
        d.invoke(&Authority::default(), &args)
            .unwrap_err()
            .contains("authority")
    );
    let mut host = Authority::exact();
    let reduction = d.invoke(&host, &args).unwrap();
    assert_eq!(reduction.result.value(), Some(&arg(49)));
    assert_eq!(reduction.steps.last().unwrap().inputs, vec![0, 0]);
    assert!(d.invoke(&host, &[Atom::Bool(true)]).is_err());
    host.versions.insert(KERNEL.into(), "2".into());
    assert!(d.invoke(&host, &args).unwrap_err().contains("dependency"));
    for extra in ["requires <urn:unsafe>", "dependency { a <urn:unused> }"] {
        let source = SQUARE.replace("body product;", &format!("body product; {extra};"));
        if extra.starts_with("requires") {
            let d = decode(&source).unwrap();
            assert!(
                d.invoke(&Authority::exact(), &args)
                    .unwrap_err()
                    .contains("urn:unsafe")
            );
        } else {
            assert!(decode(&source).is_err())
        }
    }
}

#[test]
fn structural_validation_checks_all_references_and_rejects_unknowns() {
    for (old, new) in [
        ("version \"1\"", "version \"2\""),
        ("operator multiply", "operator fetch"),
        ("[arg, arg]", "[arg]"),
        ("[arg, arg]", "[arg, product]"),
        ("[arg, arg]", "[arg, other]"),
        ("body product", "body product, arg"),
        ("body product", "body product; grant true"),
        ("parameters [arg]", "parameters [arg, arg]"),
        ("domain Int", "domain Nat"),
        ("[arg, arg]", "[arg, \"1/0\"^^Rational]"),
        ("capability:exact", "capability:read"),
    ] {
        assert!(decode(&SQUARE.replace(old, new)).is_err(), "{new}");
    }
    assert!(decode(&format!("{SQUARE}\ngraph hidden {{}}.")).is_err());
    assert!(decode(&format!("{SQUARE}\nhidden: Other.")).is_err());
}

#[test]
fn quotation_never_demands_captured_names_and_substitution_preserves_identity() {
    let src = r#"scale=load("forbidden"). affine(x:Int)=scale*x+1. wire=encode(affine,scale:3). d=decode(wire)."#;
    let Value::Description(d) = selected(src, "d").unwrap() else {
        panic!()
    };
    assert_eq!(
        d.invoke(&Authority::exact(), &[arg(7)])
            .unwrap()
            .result
            .value(),
        Some(&arg(22))
    );
    let copy = decode(&d.encode().to_rdfx()).unwrap();
    assert!(copy.alpha_equivalent(&d));
    assert!(
        selected(&src.replace(",scale:3", ""), "d")
            .err()
            .unwrap()
            .contains("explicit capture")
    );
    let s = include_str!("../../../examples/math/binders.rdfx");
    let Value::Description(d) = selected(s, "restored").unwrap() else {
        panic!()
    };
    let Value::Description(expected) = selected(s, "expected").unwrap() else {
        panic!()
    };
    assert_eq!(d.free().into_iter().collect::<Vec<_>>(), ["?y"]);
    assert_eq!(d.expression_text(), "?y != @0");
    assert!(d.alpha_equivalent(&expected));
    assert!(decode(&d.encode().to_rdfx()).unwrap().alpha_equivalent(&d));
    assert!(d.invoke(&Authority::exact(), &[]).is_err());
}

#[test]
fn inert_quotations_do_not_evaluate_partial_terms() {
    let src = "f(x)=1/0+x. d=decode(encode(f)).";
    let Value::Description(d) = selected(src, "d").unwrap() else {
        panic!()
    };
    assert!(
        d.invoke(&Authority::exact(), &[arg(1)])
            .unwrap_err()
            .contains("zero")
    );
    let src = "d=decode(encode(?x+(1/3))). filled=substitute(d,x:2).";
    let Value::Description(d) = selected(src, "filled").unwrap() else {
        panic!()
    };
    assert_eq!(
        d.invoke(&Authority::exact(), &[])
            .unwrap()
            .result
            .to_string(),
        "7/3"
    );
    assert!(selected("f(x)=load(x). d=encode(f).", "d").is_err());
    assert!(selected("f(x)=x. d=decode(encode(f)). y=d(1).", "y").is_err());
}
