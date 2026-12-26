//! Synthetic comparison inputs only. No source, registry or issuer is contacted.
use ebo_runtime::execution::receipt::*;
use sha2::{Digest, Sha256};

const KEY: Selection<'static> = Selection {
    authority: "host-test",
    source: "snapshot-a",
    revision: "r7",
    selector: "event-3",
    mode: "identity",
    policy: [1; 32],
    observation: [2; 32],
    count: 2,
};
const CAP: Limits = Limits {
    ordinals: 2,
    record_bytes: 6,
    packet_bytes: 6,
};
fn decision(key: Selection<'static>, order: &'static [usize]) -> Decision<'static> {
    Decision::Accepted(Binding {
        selection: key,
        order,
        record_sha256: Sha256::digest(b"record").into(),
        packet_sha256: Sha256::digest(b"packet").into(),
    })
}
fn accepted(key: Selection<'_>) -> Decision<'static> {
    assert!(key == KEY);
    decision(KEY, &[0, 1])
}

#[test]
fn exact_binding_including_empty_inventory() {
    assert_eq!(
        verify(KEY, accepted, KEY, &[0, 1], b"record", b"packet", CAP),
        Ok(())
    );
    let empty = Selection { count: 0, ..KEY };
    assert_eq!(
        verify(
            empty,
            |_| decision(empty, &[]),
            empty,
            &[],
            b"record",
            b"packet",
            CAP
        ),
        Ok(())
    );
}

#[test]
fn candidate_cannot_select_the_lookup_or_replace_the_authority() {
    for other in [
        Selection {
            source: "snapshot-b",
            ..KEY
        },
        Selection {
            revision: "r6",
            ..KEY
        },
        Selection {
            observation: [3; 32],
            ..KEY
        },
        Selection {
            selector: "event-4",
            ..KEY
        },
        Selection {
            authority: "candidate",
            ..KEY
        },
        Selection {
            mode: "canonical",
            ..KEY
        },
        Selection {
            policy: [5; 32],
            ..KEY
        },
        Selection { count: 1, ..KEY },
    ] {
        assert_eq!(
            verify(
                KEY,
                |_| panic!("candidate reached lookup"),
                other,
                &[0, 1],
                b"record",
                b"packet",
                CAP
            ),
            Err(Error::Selection)
        );
        assert_eq!(
            verify(
                KEY,
                |_| decision(other, &[0, 1]),
                KEY,
                &[0, 1],
                b"record",
                b"packet",
                CAP
            ),
            Err(Error::Selection)
        );
    }
}

#[test]
fn self_issued_acceptance_cannot_replace_a_missing_or_refused_decision() {
    // Even the exact accepted bytes and witness carry no decision authority.
    for (answer, error) in [
        (Decision::Unavailable, Error::Unavailable),
        (Decision::Refused, Error::Refused),
    ] {
        assert_eq!(
            verify(KEY, |_| answer, KEY, &[0, 1], b"record", b"packet", CAP),
            Err(error)
        );
    }
}

#[test]
fn identical_record_and_packet_do_not_authorize_another_order() {
    assert_eq!(
        verify(KEY, accepted, KEY, &[1, 0], b"record", b"packet", CAP),
        Err(Error::Order)
    );
    for order in [&[0, 0][..], &[1, 2], &[1], &[usize::MAX, 0]] {
        assert_eq!(
            verify(
                KEY,
                |_| decision(KEY, order),
                KEY,
                order,
                b"record",
                b"packet",
                CAP
            ),
            Err(Error::Order)
        );
    }
}

#[test]
fn raw_bytes_are_checked_and_limits_precede_lookup() {
    assert_eq!(
        verify(KEY, accepted, KEY, &[0, 1], b"change", b"packet", CAP),
        Err(Error::Record)
    );
    assert_eq!(
        verify(KEY, accepted, KEY, &[0, 1], b"record", b"change", CAP),
        Err(Error::Packet)
    );
    for cap in [
        Limits { ordinals: 1, ..CAP },
        Limits {
            record_bytes: 5,
            ..CAP
        },
        Limits {
            packet_bytes: 5,
            ..CAP
        },
    ] {
        assert_eq!(
            verify(
                KEY,
                |_| panic!("budget bypass"),
                KEY,
                &[0, 1],
                b"record",
                b"packet",
                cap
            ),
            Err(Error::Limit)
        );
    }
}

#[test]
fn replaying_a_once_valid_receipt_cannot_select_an_old_snapshot() {
    for current in [
        Selection {
            revision: "r8",
            ..KEY
        },
        Selection {
            observation: [4; 32],
            ..KEY
        },
    ] {
        // A matching old packet, old claim and old grant still cannot select
        // their own observation. A stale host cache must also be detected.
        assert_eq!(
            verify(current, accepted, KEY, &[0, 1], b"record", b"packet", CAP),
            Err(Error::Selection)
        );
        assert_eq!(
            verify(
                current,
                |requested| {
                    assert!(requested == current);
                    decision(KEY, &[0, 1])
                },
                current,
                &[0, 1],
                b"record",
                b"packet",
                CAP
            ),
            Err(Error::Selection)
        );
    }
}

const SCHEME: &str = "E694-dense-ordinals-v1";
fn hex(pin: [u8; 32]) -> String {
    pin.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[test]
fn sparse_orders_match_the_independent_decimal_vector() {
    let table = ["0", "1", "3", "5"];
    let map = OrdinalMap::new(SCHEME, &table, 32, 128).unwrap();
    assert_eq!(
        hex(map.digest()),
        "fc82a29c51da93eda9b07e077f84f89508534f7a5dc006cbf8f85ce75cad5eaf"
    );
    let key = map.bind(Selection { count: 4, ..KEY }).unwrap();
    assert_eq!(
        hex(key.observation),
        "be830d1b6ff32d5a6bd45fcfb217212b04ae2b758fa8ab61a17b0639a0080546"
    );
    let original = ["0", "3", "1", "5"];
    let dense = map.dense(&original).unwrap();
    assert_eq!(dense, [0, 2, 1, 3]);
    assert_eq!(
        dense.iter().map(|&i| table[i]).collect::<Vec<_>>(),
        original
    );
    let other = map.dense(&["1", "5", "0", "3"]).unwrap();
    assert_eq!(other, [1, 3, 0, 2]);
    let limits = Limits { ordinals: 4, ..CAP };
    let check = |order: &[usize]| {
        verify(
            key,
            |_| decision(key, &[0, 2, 1, 3]),
            key,
            order,
            b"record",
            b"packet",
            limits,
        )
    };
    assert_eq!(check(&dense), Ok(()));
    assert_eq!(check(&other), Err(Error::Order));
    assert!(matches!(map.bind(KEY), Err(Error::Selection)));
}

#[test]
fn identical_dense_orders_do_not_merge_wide_domains() {
    let max = "9".repeat(128);
    let prior = format!("{}8", "9".repeat(127));
    let a = ["301", max.as_str()];
    let b = ["301", prior.as_str()];
    let first = OrdinalMap::new(SCHEME, &a, 32, 128).unwrap();
    let second = OrdinalMap::new(SCHEME, &b, 32, 128).unwrap();
    assert_eq!(
        hex(first.digest()),
        "fe68376547762ca0f73ca4acdaf971ec97a788fd08ae7502b31a3394007a9f62"
    );
    assert_eq!(
        hex(second.digest()),
        "6e64716c138ea69ac172ebf68eb5a1104e48a0ca825cbb237f6d6adf431645b8"
    );
    let expected = first.bind(KEY).unwrap();
    let dense = first.dense(&a).unwrap();
    assert_eq!(second.dense(&b).unwrap(), dense);
    assert_eq!(first.dense(&b), Err(Error::Order));
    for substituted in [
        second.bind(KEY).unwrap(),
        first
            .bind(Selection {
                revision: "r6",
                ..KEY
            })
            .unwrap(),
        first
            .bind(Selection {
                authority: "self",
                ..KEY
            })
            .unwrap(),
        first
            .bind(Selection {
                observation: [9; 32],
                ..KEY
            })
            .unwrap(),
        OrdinalMap::new("alternate", &a, 32, 128)
            .unwrap()
            .bind(KEY)
            .unwrap(),
        KEY,
    ] {
        assert_eq!(
            verify(
                expected,
                |_| panic!("wrong key reached lookup"),
                substituted,
                &dense,
                b"record",
                b"packet",
                CAP
            ),
            Err(Error::Selection)
        );
        assert_eq!(
            verify(
                expected,
                |_| decision(substituted, &[0, 1]),
                expected,
                &dense,
                b"record",
                b"packet",
                CAP
            ),
            Err(Error::Selection)
        );
    }
}

#[test]
fn reject_decimal_aliases_and_non_permutations() {
    let empty = OrdinalMap::new(SCHEME, &[], 32, 128).unwrap();
    assert_eq!(
        hex(empty.digest()),
        "1b865ba46f297b3f319334d248cbbf2352339d33d1fe4c8f867e85d0ac496e85"
    );
    assert!(empty.dense(&[]).unwrap().is_empty());
    let map = OrdinalMap::new(SCHEME, &["0", "2", "10"], 32, 128).unwrap();
    for bad in ["", "00", "02", "+2", "-0", " 2", "2.0", "2e0", "２", "٢"] {
        assert!(OrdinalMap::new(SCHEME, &[bad], 32, 128).is_err());
        assert_eq!(map.dense(&["0", bad, "10"]), Err(Error::Order));
    }
    for table in [["10", "2"], ["2", "2"]] {
        assert!(OrdinalMap::new(SCHEME, &table, 32, 128).is_err());
    }
    assert_eq!(map.dense(&["0", "2", "2"]), Err(Error::Order));
    assert_eq!(map.dense(&["0", "2"]), Err(Error::Order));
    assert!(matches!(
        OrdinalMap::new(SCHEME, &["0", "1"], 1, 128),
        Err(Error::Limit)
    ));
    assert!(matches!(
        OrdinalMap::new(SCHEME, &[&"1".repeat(129)], 32, 128),
        Err(Error::Limit)
    ));
    assert!(OrdinalMap::new("x\"", &[], 32, 128).is_err());
}
