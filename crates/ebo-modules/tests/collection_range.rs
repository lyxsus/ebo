use ebo_modules::standard::{Native, home, resolve};

#[test]
fn collections_arange_is_an_alias_of_the_nn_native() {
    let native = Native::Declaration(Box::new("arange".into()));
    for namespace in [
        "std::nn",
        "std::collections",
        "std::nn::prelude",
        "std::collections::prelude",
    ] {
        assert_eq!(
            resolve(namespace, "arange").as_ref(),
            Some(&native),
            "{namespace}"
        );
    }
    assert_eq!(home("arange"), Some("std::nn"));
}
