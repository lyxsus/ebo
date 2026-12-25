use ebo_modules::{Profile, Program, Source};
use ebo_runtime as _;

#[test]
fn both_quoted_module_import_forms_resolve_exact_path() {
    for (source, profile) in [
        (
            "import { value } from \"child\\\n    .ebo\". pub result = value.",
            Profile::Explicit,
        ),
        (
            "child = import(\"child\\\n    .ebo\"). result = child::value.",
            Profile::Legacy,
        ),
    ] {
        let mut paths = Vec::new();
        let program = Program::link(
            Source::new("main.ebo", source).with_profile(profile),
            |_, path| {
                paths.push(path.to_owned());
                assert_eq!(path, "child.ebo");
                Ok(Source::new("child.ebo", "pub value = 7."))
            },
        )
        .unwrap();
        assert_eq!(paths, ["child.ebo"]);
        assert_eq!(program.modules().len(), 2);
    }
}
