//! Fault boundaries between a live owner and a separate native result feed.
//! The publication helper has no access to the expected answers or edit log.
use ebo_modules::{Program, Source};
use ebo_runtime::{
    program::{
        Engine, Value,
        live::{Process, Progress},
    },
    reactive::{Attempt, Error, Feed, Receipt, Subscription},
    view::{Data, View},
};
use serde_json::{Value as Json, json};
use std::rc::Rc;

const FIRST: &str = "<urn:r1> <urn:test:observed> <urn:miss> .";
const NEXT: &str = "<urn:r2> <urn:test:observed> <urn:hit> .";

fn program() -> Program {
    Program::link(Source::new("publication.ebo", r#"
...std::prelude.
...std::rdf::prelude.
live = std::live.
:: = <urn:test:>.
source = snapshot(graph {}, incremental: true).
inputs = pattern(?receipt, ?value) { ?receipt observed ?value. }.
results = pattern(?packet, ?payload) { ?packet carries ?payload. }.
stream = live::subscribe(source, inputs, (initial: false)).
read(e) = termInfo(e::added[0][1])::value.
record(n, v) = require(v != "urn:bad", (state: n+1, output: [n+1,v]), message:"rejected observation").
pub job = live::start(record, live::map(read, stream), (state: 0)).
initial = live::subscribe(source, inputs, (initial: true)).
empty(n,e) = (state: n, output: std::json::null()).
pub withNull = live::start(empty, initial, (state: 0)).
"#), deny).unwrap()
}

fn deny(_: &str, _: &str) -> Result<Source, String> {
    panic!("unexpected import or read")
}

fn downstream(p: &Program) -> (Feed, Subscription<Json>) {
    let mut reader = deny;
    let mut engine = Engine::new(p, &mut reader);
    let Value::Snapshot(view) = engine.select("source").unwrap() else {
        panic!()
    };
    let Value::Pattern(plan) = engine.select("results").unwrap() else {
        panic!()
    };
    let mut feed = Feed::new(view).unwrap();
    let sub = feed.subscribe(*plan, &[], 4096, Json::Null).unwrap();
    (feed, sub)
}

fn initialize(sub: &mut Subscription<Json>) {
    let first = sub.try_next().unwrap().unwrap();
    assert_eq!(
        sub.settle(&first, Json::Null).unwrap(),
        Receipt::Accepted(0)
    );
}

// Include the generation, source revision and full value. The downstream
// graph's revision is a separate counter because idle edits emit no output.
fn notice(owner: &Process<'_>, generation: &str, feed: &Feed) -> Rc<View> {
    let (revision, output) = owner.last_delivery().unwrap();
    let body = serde_json::to_string(&output.to_string()).unwrap();
    let graph = format!("<urn:{generation}:{revision}> <urn:test:carries> {body} .");
    let data = Data::load("notice.ttl", graph.as_bytes()).unwrap();
    Rc::new(feed.current().revise(data.into()).unwrap())
}

fn decode(attempt: &Attempt) -> Json {
    let [row] = attempt.batch().added.as_slice() else {
        panic!("expected one result")
    };
    let text: String = serde_json::from_str(row[1].text()).unwrap();
    let value: Json = serde_json::from_str(&text).unwrap();
    json!([row[0].text(), value])
}

#[test]
fn recover_after_acceptance_without_reapplying_the_input() {
    let p = program();
    let mut reader = deny;
    let (mut owner, _) = Process::open(&p, "job", &mut reader).unwrap();
    let (mut feed, mut sub) = downstream(&p);
    let Progress::Pending(edit) = owner.begin(0, FIRST, "").unwrap().step().unwrap() else {
        panic!()
    };
    drop(edit);
    assert_eq!(owner.revision(), 0);
    assert!(owner.last_delivery().is_none());

    // Lose the entire return value. The consumer's initial batch still
    // occupies its only slot, so even the first recovery attempt must fail.
    drop(owner.apply(0, FIRST, "").unwrap());
    assert!(matches!(
        feed.try_commit(0, notice(&owner, "g1", &feed)),
        Err(Error::Full)
    ));
    assert_eq!(feed.revision(), 0);
    assert_eq!(owner.revision(), 1);
    assert!(owner.apply(0, FIRST, "").unwrap_err().contains("stale"));
    assert_eq!(owner.apply(1, "<urn:x> <urn:other> 1 .", "").unwrap(), None);
    assert!(
        owner
            .apply(2, "<urn:bad> <urn:test:observed> <urn:bad> .", FIRST)
            .unwrap_err()
            .contains("rejected observation")
    );
    assert_eq!(owner.revision(), 2);
    assert_eq!(owner.last_delivery(), Some((1, &json!([1, "urn:miss"]))));

    initialize(&mut sub);
    // The publish call completes but the publisher loses its response.
    feed.try_commit(0, notice(&owner, "g1", &feed)).unwrap();
    assert!(matches!(
        feed.try_commit(0, notice(&owner, "g1", &feed)),
        Err(Error::StaleRevision { current: 1 })
    ));
    let old = sub.try_next().unwrap().unwrap();
    let expected = json!(["urn:g1:1", [1, "urn:miss"]]);
    assert_eq!(decode(&old), expected);
    assert!(matches!(
        feed.try_commit(1, notice(&owner, "g1", &feed)),
        Err(Error::Full)
    ));

    // Fail after claiming delivery. A retry changes only the attempt.
    let fresh = sub.retry().unwrap();
    assert!(std::ptr::eq(old.batch(), fresh.batch()));
    assert_eq!(decode(&fresh), expected);
    assert!(matches!(
        sub.settle(&old, decode(&old)),
        Err(Error::StaleAttempt)
    ));
    assert_eq!(sub.cursor(), Some(0));
    let mut effects = Vec::new();
    for expected_receipt in [Receipt::Accepted(1), Receipt::Duplicate(1)] {
        // Lose the acknowledgement once and repeat the exact settlement.
        let record = decode(&fresh);
        let receipt = sub.settle(&fresh, record.clone()).unwrap();
        assert_eq!(receipt, expected_receipt);
        if matches!(receipt, Receipt::Accepted(_)) {
            effects.push(record);
        }
    }
    assert_eq!(effects, [expected]);
    assert!(matches!(
        sub.settle(&fresh, json!(["urn:g1:1", [1, "urn:hit"]])),
        Err(Error::Conflict)
    ));
    assert_eq!(sub.state(), &effects[0]);
    assert_eq!(sub.cursor(), Some(1));
    assert!(sub.try_next().unwrap().is_none());

    // Independent source and publication counters, one state change per input.
    drop(owner.apply(2, NEXT, FIRST).unwrap());
    assert_eq!(feed.try_commit(1, notice(&owner, "g1", &feed)).unwrap(), 2);
    let second = sub.try_next().unwrap().unwrap();
    assert_eq!(decode(&second), json!(["urn:g1:3", [2, "urn:hit"]]));
    assert_eq!(
        sub.settle(&second, decode(&second)).unwrap(),
        Receipt::Accepted(2)
    );
    assert!(matches!(
        sub.settle(&fresh, decode(&fresh)),
        Err(Error::StaleAttempt)
    ));
}

#[test]
fn null_is_a_delivery_and_newer_output_replaces_unpublished_output() {
    let p = program();
    let mut reader = deny;
    let (initial, first) = Process::open(&p, "withNull", &mut reader).unwrap();
    assert_eq!(first, Some(Json::Null));
    assert_eq!(initial.last_delivery(), Some((0, &Json::Null)));
    let mut other = deny;
    let (mut owner, _) = Process::open(&p, "job", &mut other).unwrap();
    drop(owner.apply(0, FIRST, "").unwrap());
    // Deliberately violate upstream credit. There is no historical queue.
    drop(owner.apply(1, NEXT, FIRST).unwrap());
    assert_eq!(owner.last_delivery(), Some((2, &json!([2, "urn:hit"]))));
}

#[test]
fn duplicate_settlement_cannot_confirm_an_external_effect() {
    let p = program();
    let mut reader = deny;
    let (mut owner, _) = Process::open(&p, "job", &mut reader).unwrap();
    drop(owner.apply(0, FIRST, "").unwrap());
    // Two independent consumers lose their acknowledgements on opposite
    // sides of an external write. Neither has evidence from the external sink.
    for performed in [false, true] {
        let (mut feed, mut sub) = downstream(&p);
        initialize(&mut sub);
        feed.try_commit(0, notice(&owner, "g1", &feed)).unwrap();
        let token = sub.try_next().unwrap().unwrap();
        assert_eq!(
            sub.settle(&token, decode(&token)).unwrap(),
            Receipt::Accepted(1)
        );
        let mut effects = Vec::new();
        if performed {
            effects.push(sub.state().clone());
        }
        // An identical receipt in both worlds. Treating Duplicate as
        // permission to write again would double the second effect.
        assert_eq!(
            sub.settle(&token, decode(&token)).unwrap(),
            Receipt::Duplicate(1)
        );
        assert_eq!(effects.len(), usize::from(performed));
        effects.push(sub.state().clone());
        assert_eq!(effects.len(), 1 + usize::from(performed));
    }
}

#[test]
fn total_owner_loss_cannot_distinguish_a_lost_effect_from_a_completed_one() {
    let p = program();
    // An external observer counts effects. Neither fresh owner can read it.
    for already_executed in [false, true] {
        let mut effects = vec![];
        {
            let mut reader = deny;
            let (mut owner, _) = Process::open(&p, "job", &mut reader).unwrap();
            let (mut feed, mut sub) = downstream(&p);
            initialize(&mut sub);
            drop(owner.apply(0, FIRST, "").unwrap());
            feed.try_commit(0, notice(&owner, "g1", &feed)).unwrap();
            let attempt = sub.try_next().unwrap().unwrap();
            if already_executed {
                assert_eq!(
                    sub.settle(&attempt, decode(&attempt)).unwrap(),
                    Receipt::Accepted(1)
                );
                effects.push(sub.state()[1].clone());
            }
            // Drop the producer, feed, subscription, payload and token.
        }
        let mut reader = deny;
        let (mut owner, _) = Process::open(&p, "job", &mut reader).unwrap();
        let (mut feed, mut sub) = downstream(&p);
        initialize(&mut sub);
        assert_eq!(owner.revision(), 0);
        assert!(owner.last_delivery().is_none());
        assert_eq!(sub.cursor(), Some(0));
        assert!(sub.try_next().unwrap().is_none());
        // Blind replay repairs a lost effect but repeats a completed one.
        drop(owner.apply(0, FIRST, "").unwrap());
        feed.try_commit(0, notice(&owner, "g2", &feed)).unwrap();
        let new = sub.try_next().unwrap().unwrap();
        assert_eq!(decode(&new)[0], "urn:g2:1");
        assert_eq!(
            sub.settle(&new, decode(&new)).unwrap(),
            Receipt::Accepted(1)
        );
        effects.push(sub.state()[1].clone());
        assert_eq!(
            effects,
            vec![json!([1, "urn:miss"]); 1 + usize::from(already_executed)]
        );
    }
}
