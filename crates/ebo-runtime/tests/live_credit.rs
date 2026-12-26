//! A delivery belongs to one owner generation, even when revisions and payloads match.
use ebo_modules::{Program, Source};
use ebo_runtime::{
    program::{
        Engine, Value,
        live::{Process, Progress},
    },
    reactive::{Error, Receipt},
};
use serde_json::{Value as Json, json};

const FIRST: &str = "<urn:r1> <urn:test:observed> <urn:hit> .";
const NEXT: &str = "<urn:r2> <urn:test:observed> <urn:hit> .";
const IDLE: &str = "<urn:r3> <urn:test:noise> 1 .";

fn deny(_: &str, _: &str) -> Result<Source, String> {
    panic!("unexpected import or read")
}

fn program() -> Program {
    Program::link(
        Source::new(
            "credit.ebo",
            r#"
...std::prelude.
...std::rdf::prelude.
live = std::live.
:: = <urn:test:>.
source = snapshot(graph {}, incremental: true).
successor = snapshot(graph { sample observed hit. }, incremental: true).
items = pattern(?receipt, ?value) { ?receipt observed ?value. }.
stream = live::subscribe(source, items, (initial: false)).
read(e) = termInfo(e::added[0][1])::value.
record(n,v) = require(v != "urn:bad", (state:n+1, output:v), message:"bad receipt").
pub job = live::start(record, live::map(read,stream), (state:0,maxEvents:2)).
all = live::subscribe(source,items,(initial:true)).
emit(n,e) = (state:n+1, output:if(e::initial,std::json::null(),n)).
pub initial = live::start(emit,all,(state:0,maxEvents:2)).
"#,
        ),
        deny,
    )
    .unwrap()
}

#[test]
fn null_initial_output_blocks_every_edit_path_only_in_acknowledged_mode() {
    let p = program();
    let mut reader = deny;
    let mut owner = Process::open_acknowledged(&p, "initial", &mut reader).unwrap();
    let (id, output) = owner.pending_delivery().unwrap();
    assert_eq!((id.revision(), output), (0, &Json::Null));

    let mut other = deny;
    let (mut ordinary, first) = Process::open(&p, "initial", &mut other).unwrap();
    assert_eq!(first, Some(Json::Null));
    assert!(ordinary.pending_delivery().is_none());
    assert!(matches!(ordinary.acknowledge(&id), Err(Error::Closed)));
    assert_eq!(ordinary.apply(0, FIRST, "").unwrap(), Some(json!(1)));
    assert!(ordinary.pending_delivery().is_none());

    let mut read = deny;
    let Value::Snapshot(next) = Engine::new(&p, &mut read).select("successor").unwrap() else {
        panic!()
    };
    // Check the gate before even parsing an invalid edit.
    assert!(matches!(owner.begin(0, "malformed", ""), Err(e) if e.contains("unacknowledged")));
    for result in [
        owner.apply(0, IDLE, ""),
        owner.apply(0, FIRST, ""),
        owner.commit(0, next.clone()),
    ] {
        assert!(result.unwrap_err().contains("unacknowledged"));
    }
    assert_eq!(owner.revision(), 0);
    assert_eq!(owner.pending_delivery(), Some((id.clone(), &Json::Null)));
    assert_eq!(owner.acknowledge(&id).unwrap(), Receipt::Accepted(0));
    assert_eq!(owner.commit(0, next).unwrap(), Some(json!(1)));
    assert!(owner.exhausted());
    let (last, _) = owner.pending_delivery().unwrap();
    assert_eq!(owner.acknowledge(&last).unwrap(), Receipt::Accepted(1));
}

#[test]
fn only_published_events_take_credit_and_equal_outputs_cannot_coalesce() {
    let p = program();
    let mut reader = deny;
    let mut owner = Process::open_acknowledged(&p, "job", &mut reader).unwrap();
    let Progress::Pending(edit) = owner.begin(0, FIRST, "").unwrap().step().unwrap() else {
        panic!()
    };
    drop(edit);
    let bad = FIRST.replace("urn:hit", "urn:bad");
    assert!(
        owner
            .apply(0, &bad, "")
            .unwrap_err()
            .contains("bad receipt")
    );
    assert_eq!(owner.revision(), 0);
    assert!(owner.pending_delivery().is_none());
    assert!(owner.last_delivery().is_none());

    drop(owner.apply(0, FIRST, "").unwrap());
    let hit = json!("urn:hit");
    let (first, output) = owner.pending_delivery().unwrap();
    assert_eq!((first.revision(), output), (1, &hit));
    assert!(
        owner
            .apply(1, NEXT, "")
            .unwrap_err()
            .contains("unacknowledged")
    );
    assert_eq!(owner.acknowledge(&first).unwrap(), Receipt::Accepted(1));
    assert_eq!(owner.apply(1, IDLE, "").unwrap(), None);
    assert!(owner.pending_delivery().is_none());
    assert_eq!(owner.last_delivery(), Some((1, &hit)));
    assert_eq!(owner.acknowledge(&first).unwrap(), Receipt::Duplicate(1));
    assert!(!owner.exhausted());

    drop(owner.apply(2, NEXT, "").unwrap());
    assert!(owner.exhausted());
    let (last, output) = owner.pending_delivery().unwrap();
    assert_eq!((last.revision(), output), (3, &hit));
    assert!(
        owner
            .apply(3, IDLE, "")
            .unwrap_err()
            .contains("unacknowledged")
    );
    assert_ne!(first, last);
    assert!(matches!(
        owner.acknowledge(&first),
        Err(Error::StaleAttempt)
    ));
    assert_eq!(owner.pending_delivery(), Some((last.clone(), &hit)));
    assert_eq!(owner.acknowledge(&last).unwrap(), Receipt::Accepted(3));
    assert_eq!(owner.acknowledge(&last).unwrap(), Receipt::Duplicate(3));
    assert!(matches!(
        owner.acknowledge(&first),
        Err(Error::StaleAttempt)
    ));
    assert!(owner.pending_delivery().is_none());
    assert!(owner.apply(3, IDLE, "").unwrap_err().contains("closed"));
}

#[test]
fn a_lost_return_can_only_be_overwritten_in_ordinary_mode() {
    let p = program();
    let (mut a, mut b) = (deny, deny);
    let (mut ordinary, _) = Process::open(&p, "job", &mut a).unwrap();
    let mut guarded = Process::open_acknowledged(&p, "job", &mut b).unwrap();
    for process in [&mut ordinary, &mut guarded] {
        drop(process.apply(0, FIRST, "").unwrap());
    }
    assert_eq!(ordinary.last_delivery(), guarded.last_delivery());
    let changed = NEXT.replace("urn:hit", "urn:miss");
    let result = ordinary.apply(1, &changed, FIRST).unwrap();
    assert_eq!(result, Some(json!("urn:miss")));
    assert!(guarded.apply(1, &changed, FIRST).is_err());
    let (first, retained) = guarded.pending_delivery().unwrap();
    assert_eq!((first.revision(), retained), (1, &json!("urn:hit")));
    assert_eq!(guarded.acknowledge(&first).unwrap(), Receipt::Accepted(1));
    assert_eq!(guarded.apply(1, &changed, FIRST).unwrap(), result);
    assert_eq!(ordinary.last_delivery(), guarded.last_delivery());
    assert_eq!(guarded.pending_delivery().unwrap().0.revision(), 2);
}

#[test]
fn same_revision_cannot_cross_owners_cancellation_or_restart() {
    let p = program();
    let mut reader = deny;
    let mut owner = Process::open_acknowledged(&p, "job", &mut reader).unwrap();
    drop(owner.apply(0, FIRST, "").unwrap());
    let (id, _) = owner.pending_delivery().unwrap();
    let mut other = deny;
    let mut peer = Process::open_acknowledged(&p, "job", &mut other).unwrap();
    drop(peer.apply(0, FIRST, "").unwrap());
    let (peer_id, _) = peer.pending_delivery().unwrap();
    assert_ne!(id, peer_id);
    assert!(matches!(peer.acknowledge(&id), Err(Error::StaleAttempt)));
    assert_eq!(peer.acknowledge(&peer_id).unwrap(), Receipt::Accepted(1));

    owner.cancel();
    assert!(owner.pending_delivery().is_none());
    assert_eq!(owner.last_delivery(), Some((1, &json!("urn:hit"))));
    assert!(matches!(owner.acknowledge(&id), Err(Error::Closed)));
    drop(owner);
    let mut restarted = Process::open_acknowledged(&p, "job", &mut reader).unwrap();
    drop(restarted.apply(0, FIRST, "").unwrap());
    assert!(matches!(
        restarted.acknowledge(&id),
        Err(Error::StaleAttempt)
    ));
    let (fresh, _) = restarted.pending_delivery().unwrap();
    assert_ne!(id, fresh);
    assert_eq!(restarted.acknowledge(&fresh).unwrap(), Receipt::Accepted(1));
    restarted.cancel();
    assert!(matches!(restarted.acknowledge(&fresh), Err(Error::Closed)));
}
