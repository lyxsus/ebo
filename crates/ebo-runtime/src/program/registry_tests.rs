//! The runtime retains specialized argument checking in each operator family.
//! Make drift between those signatures and the standard namespace a test error.
use super::builtin_signature;
use ebo_modules::standard::{self, Native};
use std::{collections::BTreeSet, fs, path::Path};

#[test]
fn runtime_and_standard_library_agree_in_both_directions() {
    let mut pending = vec!["std".to_owned(), "host".to_owned()];
    let mut seen = BTreeSet::new();
    let mut exported = BTreeSet::new();
    while let Some(ns) = pending.pop() {
        if !seen.insert(ns.clone()) {
            continue;
        }
        for (label, binding) in standard::members(&ns).unwrap() {
            assert_eq!(Some(binding.clone()), standard::resolve(&ns, label));
            match binding {
                Native::Namespace(n) => pending.push(n.to_string()),
                Native::Declaration(name) => {
                    assert!(
                        standard::is_type(name) || builtin_signature(name, 1).is_some(),
                        "{ns}::{label} has no implementation"
                    );
                    exported.insert(name.to_string());
                }
            }
        }
    }

    // Only the actual dispatcher decides which strings are callable. This
    // catches new native operations even when their family is not registered.
    fn check(dir: &Path, exported: &BTreeSet<String>) {
        for child in fs::read_dir(dir).unwrap() {
            let path = child.unwrap().path();
            if path.is_dir() {
                check(&path, exported);
                continue;
            }
            if path.extension().is_none_or(|s| s != "rs") {
                continue;
            }
            let source = fs::read_to_string(&path).unwrap();
            for key in source.split('"') {
                if key.len() < 80 && builtin_signature(key, 1).is_some() {
                    assert!(
                        exported.contains(key),
                        "{} has no namespace for {key}",
                        path.display()
                    );
                }
            }
        }
    }
    check(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("src/program"),
        &exported,
    );
}
