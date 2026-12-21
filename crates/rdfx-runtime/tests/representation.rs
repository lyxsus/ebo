use rdfx_runtime::representation::{Edit, Options, Policy, Representation, SetSpec, Strategy};
use serde_json::json;
use std::collections::{BTreeSet, VecDeque};

const LAYOUTS: [Strategy; 5] = [
    Strategy::Bitmap,
    Strategy::Index,
    Strategy::Quotient,
    Strategy::Residual,
    Strategy::Predictor,
];
fn keys(n: usize) -> Vec<String> {
    (0..n).map(|i| format!("urn:k:{i}")).collect()
}
fn cfg(strategy: Strategy) -> Options {
    Options {
        strategy,
        ..Options::default()
    }
}
fn count() -> SetSpec {
    SetSpec {
        size: true,
        complete: true,
        ..SetSpec::default()
    }
}
fn apply(m: usize, e: Edit) -> usize {
    if e.present {
        m | (1 << e.bit)
    } else {
        m & !(1 << e.bit)
    }
}

fn separate(a: usize, b: usize, ops: &[Edit]) -> Option<usize> {
    let mut queue = VecDeque::from([(a, b, 0)]);
    let mut seen = BTreeSet::new();
    while let Some((x, y, k)) = queue.pop_front() {
        if x.count_ones() != y.count_ones() {
            return Some(k);
        }
        if seen.insert((x, y)) {
            for &op in ops {
                queue.push_back((apply(x, op), apply(y, op), k + 1));
            }
        }
    }
    None
}

#[test]
fn independent_pair_search_checks_minimality_and_shortest_continuations() {
    for policy in [
        Policy::Snapshot,
        Policy::Insert,
        Policy::Remove,
        Policy::Mutable,
    ] {
        let p = Representation::set(keys(4), count(), policy, Options::default()).unwrap();
        assert_eq!(p.states(), if policy == Policy::Snapshot { 5 } else { 16 });
        for a in 0..16 {
            for b in 0..16 {
                let answer = p.distinguish(a, b).unwrap();
                let expected = separate(a, b, p.edits());
                assert_eq!(answer["equivalent"], expected.is_none());
                if let Some(n) = expected {
                    let changes = answer["edits"].as_array().unwrap();
                    assert_eq!(n, changes.len());
                    let mut pair = [a, b];
                    for op in changes {
                        let bit = p.key(op[1].as_str().unwrap()).unwrap();
                        let edit = Edit {
                            bit,
                            present: op[0] == "add",
                        };
                        assert!(p.edits().contains(&edit));
                        pair = pair.map(|x| apply(x, edit));
                    }
                    assert_ne!(pair[0].count_ones(), pair[1].count_ones());
                }
            }
        }
    }
}

#[test]
fn every_layout_supports_noops_and_strict_roundtrips() {
    for n in 1..=8 {
        let masks: Vec<usize> = (0..1 << n).collect();
        for strategy in LAYOUTS {
            let p = Representation::set(keys(n), count(), Policy::Mutable, cfg(strategy)).unwrap();
            let bytes = p.pack(&masks).unwrap();
            let decoded = p.unpack(&bytes, masks.len()).unwrap();
            let mut extra = bytes.clone();
            extra.push(0);
            assert!(p.unpack(&extra, masks.len()).is_err());
            assert!(p.unpack(&bytes[..bytes.len() - 1], masks.len()).is_err());
            for (&m, value) in masks.iter().zip(decoded) {
                let idx = p.index(m).unwrap();
                assert_eq!(value["size"], m.count_ones());
                assert_eq!(idx.observe(), &value);
                assert!(idx.update("stale", p.edits()).is_err());
                for &e in p.edits() {
                    let next = idx.update(idx.revision(), &[e, e]).unwrap();
                    assert_ne!(idx.revision(), next.revision());
                    assert!(next.matches(apply(m, e)).unwrap());
                }
            }
        }
    }
}

#[test]
fn residual_preserves_only_the_declared_inputs_and_bound_is_real() {
    let mut spec = SetSpec {
        contains: vec!["urn:k:1".into()],
        ..SetSpec::default()
    };
    let p = Representation::set(
        keys(8),
        spec.clone(),
        Policy::Mutable,
        cfg(Strategy::Residual),
    )
    .unwrap();
    assert_eq!(p.states(), 2);
    let inputs: Vec<usize> = (0..256).collect();
    assert_eq!(p.pack(&inputs).unwrap(), vec![0b11001100; 32]);
    assert_eq!(
        p.index(0).unwrap().observe()["contains"]["urn:k:1"],
        json!(null)
    );
    assert!(p.index(0).unwrap().matches(253).unwrap());
    let config = Options {
        max_bits: Some(1),
        ..Options::default()
    };
    assert!(Representation::set(keys(8), spec.clone(), Policy::Mutable, config.clone()).is_ok());
    spec.size = true;
    assert!(Representation::set(keys(8), spec, Policy::Mutable, config).is_err());
}

#[test]
fn reject_undeclared_operations_and_noncanonical_payloads() {
    let p =
        Representation::set(keys(4), count(), Policy::Snapshot, cfg(Strategy::Quotient)).unwrap();
    assert!(p.unpack(&[5], 1).is_err());
    assert!(p.unpack(&[8], 1).is_err());
    assert!(p.index(16).is_err());
    let index = p.index(1).unwrap();
    assert!(
        index
            .update(
                index.revision(),
                &[Edit {
                    bit: 0,
                    present: false
                }]
            )
            .is_err()
    );
    let sparse =
        Representation::set(keys(4), count(), Policy::Insert, cfg(Strategy::Index)).unwrap();
    // length 2 followed by two equal indices
    assert!(sparse.unpack(&[2], 1).is_err());
    assert!(sparse.unpack(&[2 | (3 << 3)], 1).is_err());
    assert!(sparse.unpack(&[], 1_000_001).is_err());
    let a = sparse
        .mask(["urn:k:0", "urn:k:0", "urn:k:1"].into_iter())
        .unwrap();
    assert_eq!(a, 3);
    assert!(sparse.mask(["urn:k:5"].into_iter()).is_err());
}

#[test]
fn auto_chooses_the_cheapest_verified_program_plus_packed_data() {
    for copies in [1, 4096] {
        let p = Representation::set(
            keys(5),
            count(),
            Policy::Snapshot,
            Options {
                copies,
                ..Options::default()
            },
        )
        .unwrap();
        let c = p.report()["candidates"].as_array().unwrap();
        let min = c
            .iter()
            .map(|x| {
                x["programBytes"].as_u64().unwrap()
                    + (x["worstBits"].as_u64().unwrap() * copies as u64).div_ceil(8)
            })
            .min()
            .unwrap();
        assert_eq!(min, p.report()["costBytes"]);
        assert_eq!(
            p.report()["strategy"],
            if copies == 1 { "bitmap" } else { "quotient" }
        );
    }
}

#[test]
fn large_batches_validate_before_emitting_any_decoded_answer() {
    let p =
        Representation::set(keys(8), count(), Policy::Snapshot, cfg(Strategy::Quotient)).unwrap();
    let masks: Vec<usize> = (0..100_001).map(|i| i & 255).collect();
    let mut packed = p.pack(&masks).unwrap();
    assert_eq!(packed.len(), 50_001);
    let mut read = 0;
    p.visit(&packed, masks.len(), |value| {
        assert_eq!(value["size"], masks[read].count_ones());
        read += 1;
    })
    .unwrap();
    assert_eq!(read, masks.len());
    *packed.last_mut().unwrap() |= 0x80;
    assert!(
        p.visit(&packed, masks.len(), |_| panic!(
            "a malformed batch must emit nothing"
        ))
        .is_err()
    );
}
