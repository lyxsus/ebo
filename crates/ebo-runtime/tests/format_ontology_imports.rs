use ebo_runtime::lang::format;
use ebo_syntax::{Entry, Kind, labels, parse};

const SOURCE: &str = include_str!("../../../examples/ontology/imported.ebo");

#[test]
fn named_import_is_lossless_contextual_and_formatter_stable() {
    for entry in [Entry::Dataset, Entry::Program] {
        let tree = parse(SOURCE, entry);
        assert!(tree.diagnostics.is_empty(), "{:?}", tree.diagnostics);
        assert_eq!(tree.root().to_string(), SOURCE);
        let imports = tree
            .root()
            .children()
            .filter(|node| node.kind() == Kind::VocabularyImport)
            .collect::<Vec<_>>();
        assert_eq!(imports.len(), 2);
        assert_eq!(imports[0].last_token().unwrap().text(), "rdfs");
        assert_eq!(
            labels(&imports[0])
                .map(|token| token.text().to_owned())
                .collect::<Vec<_>>(),
            ["comment"]
        );
        let formatted = format(&tree).unwrap();
        assert_eq!(format(&parse(&formatted, entry)).unwrap(), formatted);
    }
    let module = parse("import { comment } from \"relative.ebo\".", Entry::Program);
    assert!(module.diagnostics.is_empty());
    assert_eq!(module.root().first_child().unwrap().kind(), Kind::Import);
    assert!(
        !parse("import { comment } from \"relative.ebo\".", Entry::Dataset)
            .diagnostics
            .is_empty()
    );
}

#[test]
fn alias_lists_and_conflicts_have_exact_syntax() {
    let source = "rdfs:: = <http://www.w3.org/2000/01/rdf-schema#>. import { comment, label } from rdfs. class Person { comment \"x\"; label \"y\" }.";
    assert!(parse(source, Entry::Dataset).diagnostics.is_empty());
    for entry in [Entry::Dataset, Entry::Program] {
        for invalid in [
            "import {} from rdfs.",
            "import { comment, } from rdfs.",
            "import { comment, comment } from rdfs.",
            "import { comment } from rdfs. import { comment } from owl.",
            "comment:: = <urn:conflict:>. import { comment } from rdfs.",
            "import { comment } from rdfs::term.",
        ] {
            let tree = parse(invalid, entry);
            assert!(!tree.diagnostics.is_empty(), "{invalid}");
            assert_eq!(tree.root().to_string(), invalid);
        }
    }
    for invalid in [
        "import { comment } from rdfs. comment = 1.",
        "import { comment } from rdfs. import { comment } from \"relative.ebo\".",
    ] {
        assert!(!parse(invalid, Entry::Program).diagnostics.is_empty());
    }
}
