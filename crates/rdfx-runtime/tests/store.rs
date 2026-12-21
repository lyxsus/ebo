use oxrdf::{GraphName, NamedNode};
use rdfx_runtime::store::{Document, Edit, Store};
use std::{
    fs,
    sync::{Arc, Barrier},
    thread,
};
use tempfile::tempdir;

fn doc(s: &str) -> Document {
    Document::new("delta.rdfx", format!(":: = <urn:r:>. {s}"))
}
fn insert(s: &str) -> Edit {
    Edit {
        add: Some(doc(s)),
        ..Edit::default()
    }
}

#[test]
fn store_preserves_graph_scopes_history_and_duplicate_sources() {
    let d = tempdir().unwrap();
    let store = Store::at(d.path());
    let start = store
        .initialize(doc("a p b. graph g {a p b. _:x p [a,b].}."))
        .unwrap();
    let next = store
        .apply(
            &start.id,
            "remove in g",
            Edit {
                graph: Some("urn:r:g".into()),
                remove: Some(doc("a p b.")),
                ..Edit::default()
            },
        )
        .unwrap();
    assert_eq!(next.data.dataset.default_graph().triples().len(), 1);
    let g = GraphName::NamedNode(NamedNode::new("urn:r:g").unwrap());
    let first = start.data.dataset.graph(&g).unwrap();
    let second = next.data.dataset.graph(&g).unwrap();
    assert_eq!(second.triples().len(), 5);
    assert_eq!(first.triples().len(), 6);
    assert!(second.triples().all(|t| first.contains(t)));
    let added = store
        .apply(
            &next.id,
            "new graph",
            Edit {
                graph: Some("urn:r:new".into()),
                ..insert("a p b.")
            },
        )
        .unwrap();
    assert_eq!(added.data.dataset.named_graphs().len(), 2);
    let fresh = Store::at(d.path()).head().unwrap();
    assert_eq!(fresh.id, added.id);
    assert!(fresh.data.dataset.is_isomorphic_to(&added.data.dataset));
    assert!(
        store
            .apply(
                &added.id,
                "bad removal",
                Edit {
                    remove: Some(doc("_:x p b.")),
                    ..Edit::default()
                }
            )
            .is_err()
    );
    assert!(
        store
            .apply(&added.id, "bad add", insert("graph g {}."))
            .is_err()
    );
    assert!(
        store
            .apply(&added.id, "bad data", insert("x=load(\"file\")."))
            .is_err()
    );
    assert!(store.apply(&added.id, "empty", Edit::default()).is_err());
    assert_eq!(store.head().unwrap().id, added.id);
    let mut sequence = vec![];
    store
        .replay(|r| {
            sequence.push(r.name.clone());
            Ok(())
        })
        .unwrap();
    assert_eq!(sequence, ["initial", "remove in g", "new graph"]);
}

#[test]
fn pending_record_is_ignored_but_committed_damage_is_reported() {
    let d = tempdir().unwrap();
    let store = Store::at(d.path());
    let a = store.initialize(doc("a p b.")).unwrap();
    let b = store.apply(&a.id, "second", insert("a p c.")).unwrap();
    fs::write(d.path().join(".pending-interrupted"), b"{\"base\":\"").unwrap();
    let reopened = Store::at(d.path());
    assert_eq!(reopened.head().unwrap().id, b.id);
    assert_eq!(
        reopened
            .apply(&a.id, "stale", insert("b p b."))
            .err()
            .unwrap()
            .code,
        "J003"
    );
    let file = fs::read_dir(d.path())
        .unwrap()
        .flatten()
        .find(|f| f.file_name().to_string_lossy().contains(&b.id))
        .unwrap();
    fs::write(file.path(), "{}").unwrap();
    assert!(reopened.head().err().unwrap().message.contains("checksum"));
}

#[test]
fn exactly_one_writer_can_publish_from_a_shared_base() {
    let d = tempdir().unwrap();
    let store = Store::at(d.path());
    let base = store.initialize(doc("a p b.")).unwrap();
    let barrier = Arc::new(Barrier::new(4));
    let threads: Vec<_> = (0..4)
        .map(|i| {
            let id = base.id.clone();
            let here = d.path().to_owned();
            let ready = barrier.clone();
            thread::spawn(move || {
                ready.wait();
                Store::at(here)
                    .apply(&id, &format!("writer {i}"), insert("a p c."))
                    .map(|r| r.id)
                    .map_err(|e| e.code)
            })
        })
        .collect();
    let r: Vec<_> = threads.into_iter().map(|t| t.join().unwrap()).collect();
    assert_eq!(r.iter().filter(|v| v.is_ok()).count(), 1);
    assert_eq!(
        r.iter()
            .filter(|v| v.as_ref().err() == Some(&"J003"))
            .count(),
        3
    );
    assert_eq!(store.head().unwrap().sequence, 1);
}
