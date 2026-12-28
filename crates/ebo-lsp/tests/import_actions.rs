use ebo_lsp::import_actions::{checked_edit, inventory};
use ebo_modules::{Program, Source, Target, standard::Native};
use ebo_runtime as _;

fn offline(source: Source) -> Option<Program> {
    Program::link(source, |_, path| Err(format!("unavailable {path}"))).ok()
}
fn link(text: &str) -> Program {
    offline(Source::new("file:///main.ebo", text)).expect(text)
}

fn rewrite(text: &str, expected: &str) -> Program {
    let before = link(text);
    let items = inventory(&before, 0);
    assert_eq!(items.len(), 1);
    let (range, replacement) = checked_edit(&before, items[0].range, offline)
        .expect("the resolved program must admit this edit");
    let mut edited = text.to_owned();
    edited.replace_range(
        usize::from(range.start())..usize::from(range.end()),
        &replacement,
    );
    assert_eq!(edited, expected);
    link(&edited)
}

#[test]
fn direct_native_call_rewrites_to_the_same_declaration() {
    let after = rewrite(
        "...std::collections. x = count([1, 2]).",
        "{ count } = std::collections. x = count([1, 2]).",
    );
    let call = after.binding(after.module(0).locals["x"]).body().unwrap();
    assert_eq!(
        after.native(0, &call.first_child().unwrap()).as_deref(),
        Some("count")
    );
    assert!(inventory(&after, 0).is_empty());
}

#[test]
fn parameter_only_use_is_excluded_and_same_named_parameter_still_wins() {
    let after = rewrite(
        "...std::collections. choose(get, count) = [get, count]. x = count([1]).",
        "{ count } = std::collections. choose(get, count) = [get, count]. x = count([1]).",
    );
    let function = after.binding(after.module(0).locals["choose"]);
    let usages = after.usages();
    for parameter in function.parameters() {
        let site = ebo_modules::Site {
            module: 0,
            range: parameter.text_range(),
        };
        assert_eq!(
            usages
                .iter()
                .filter(|u| !u.declaration && u.definitions == [site])
                .count(),
            1
        );
    }
}

#[test]
fn namespace_and_native_aliases_keep_their_distinct_roles() {
    let after = rewrite(
        "ops = std::collections. ...ops. size = count. other = ops::entries.",
        "ops = std::collections. { count } = ops. size = count. other = ops::entries.",
    );
    for (alias, native) in [("size", "count"), ("other", "entries")] {
        assert_eq!(
            after
                .declaration_target(after.module(0).locals[alias])
                .unwrap(),
            Target::Standard(Native::Declaration(Box::new(native.to_owned())))
        );
    }
}

#[test]
fn nested_parameter_local_and_qualified_references_are_distinct() {
    let text = include_str!("../../../integration/import-analysis/scopes.ebo");
    let p = link(text);
    let items = inventory(&p, 0);
    assert_eq!(items.len(), 1);
    let item = &items[0];
    assert!(item.shadowed.contains("get"));
    assert!(item.diagnostics().iter().any(|d| d.code == "L003"));
    assert_eq!(item.references.len(), 2);
    assert!(
        item.references
            .iter()
            .all(|r| r.member == "count" && p.binding(r.binding).owner == 0)
    );
    assert!(item.references.iter().any(|r| r.owner != 0));
    assert!(item.unused().contains(&"entries"));
}

#[test]
fn qualified_and_aliased_native_dont_consume_the_open() {
    let p = link("...std::collections. alias = std::collections::count. result = alias([1]).");
    let item = &inventory(&p, 0)[0];
    assert!(item.references.is_empty());
    assert_eq!(item.diagnostics()[0].code, "L002");
    assert!(checked_edit(&p, item.range, offline).is_none());
}

#[test]
fn identical_opens_do_not_double_count_or_claim_ambiguity() {
    let p = link("...std::collections. ...std::collections. x = count([1]).");
    let items = inventory(&p, 0);
    assert_eq!(items.len(), 2);
    assert_eq!(items.iter().map(|o| o.references.len()).sum::<usize>(), 1);
    for o in items {
        assert!(o.overlapping.contains("count"));
        assert!(o.ambiguous.is_empty());
        assert!(checked_edit(&p, o.range, offline).is_none());
    }
}

#[test]
fn conflicting_origins_are_diagnosed_even_without_a_call() {
    let p = link("...std::live. ...std::collections. x = count([1]).");
    let items = inventory(&p, 0);
    assert_eq!(items.len(), 2);
    for item in items {
        assert!(item.ambiguous.contains("map"));
        assert!(item.diagnostics().iter().any(|d| d.code == "L004"));
        assert!(
            checked_edit(&p, item.range, |_| panic!(
                "ambiguous opening reached relink"
            ))
            .is_none()
        );
    }
    let err = Program::link(
        Source::new(
            "file:///main.ebo",
            "...std::live. ...std::collections. f = map.",
        ),
        |_, _| Err("unexpected dependency".into()),
    )
    .err()
    .expect("ambiguous call target must not link");
    assert_eq!(err.code, "M004");
}

#[test]
fn no_rewrite_of_public_quoted_or_dynamic_programs() {
    for text in [
        "pub ...std::collections. x = count([1]).",
        "...std::collections. pub { count }. x = count([1]).",
        "...std::collections. x = count([1]). code = << count([2]) >>.",
        "...std::collections. x = count([1]). pick(ns, key) = ns::(key).",
    ] {
        let p = link(text);
        assert!(
            checked_edit(&p, inventory(&p, 0)[0].range, offline).is_none(),
            "{text}"
        );
    }
}

#[test]
fn only_ellipsis_changes_and_native_alias_survives() {
    let text = "# 🐈\r\n...std::collections. # retained\r\nalias = count. x = alias([1]).";
    let p = link(text);
    let item = &inventory(&p, 0)[0];
    assert_eq!(item.references.len(), 1);
    let (span, replacement) = checked_edit(&p, item.range, offline).unwrap();
    let mut edited = text.to_owned();
    edited.replace_range(
        usize::from(span.start())..usize::from(span.end()),
        &replacement,
    );
    assert_eq!(edited, text.replacen("...", "{ count } = ", 1));
}

#[test]
fn consumer_keeps_the_exported_native_but_cannot_see_private_members() {
    fn with_client(entry: Source) -> Option<Program> {
        let client = Source::new(
            "file:///client.ebo",
            r#"library = import("main.ebo"). pub measure = library::size."#,
        );
        Program::link_with_clients(entry.clone(), [client], |_, path| {
            assert_eq!(path, "main.ebo");
            Ok(entry.clone())
        })
        .ok()
    }
    let source = Source::new("file:///main.ebo", "...std::collections. pub size = count.");
    let before = with_client(source).unwrap();
    let mut candidate = None;
    let item = &inventory(&before, 0)[0];
    let (_, replacement) = checked_edit(&before, item.range, |entry| {
        candidate = Some(entry.clone());
        with_client(entry)
    })
    .unwrap();
    assert_eq!(replacement, "{ count } = ");
    let after = with_client(candidate.unwrap()).unwrap();
    for program in [&before, &after] {
        assert_eq!(program.module(0).exports().collect::<Vec<_>>(), ["size"]);
        let consumer = program.module(1);
        assert_eq!(consumer.exports().collect::<Vec<_>>(), ["measure"]);
        assert_eq!(
            program
                .declaration_target(consumer.locals["measure"])
                .unwrap(),
            Target::Standard(Native::Declaration(Box::new("count".to_owned())))
        );
    }
}

#[test]
fn dependency_references_do_not_leak_and_changed_or_missing_buffers_veto_edits() {
    let text = "...std::collections. m = import(\"dep.ebo\"). x = count([1]).";
    let load = |source, body: &str| {
        Program::link(source, |_, _| Ok(Source::new("file:///dep.ebo", body))).ok()
    };
    let dep = "...std::collections. pub f = entries.";
    let p = load(Source::new("file:///main.ebo", text), dep).unwrap();
    let item = &inventory(&p, 0)[0];
    assert!(item.unused().contains(&"entries"));
    assert!(checked_edit(&p, item.range, offline).is_none());
    // The same exports and native targets cannot establish snapshot freshness.
    let changed = format!("{dep} # revised\n");
    assert!(checked_edit(&p, item.range, |entry| load(entry, &changed)).is_none());
    assert!(checked_edit(&p, item.range, |entry| load(entry, "pub f = 42.")).is_none());
    assert!(checked_edit(&p, item.range, |entry| load(entry, dep)).is_some());
}
