use rdfx_runtime::discovery::{CountPlan, Edits, Profile, check_cut, choice, retry};
use serde_json::json;
use std::collections::{BTreeSet, VecDeque};

fn keys(n: usize) -> Vec<String> {
    (0..n).map(|i| format!("urn:key:{i}")).collect()
}

fn answer(mask: usize, view: Profile) -> bool {
    let displayed = match view {
        Profile::OwlSameAs if mask & 3 != 0 => mask | 3,
        Profile::Alias if mask & 3 != 0 => (mask & !3) | 1,
        _ => mask,
    };
    displayed.count_ones() <= 1
}

fn next(m: usize, i: usize, add: bool) -> usize {
    if add { m | (1 << i) } else { m & !(1 << i) }
}

// Search pairs directly, without using the discovered basis or decoder.
fn shortest(a: usize, b: usize, profile: Profile, edits: &[(bool, usize)]) -> Option<usize> {
    let mut pending = VecDeque::from([(a, b, 0)]);
    let mut seen = BTreeSet::new();
    while let Some((x, y, k)) = pending.pop_front() {
        if answer(x, profile) != answer(y, profile) {
            return Some(k);
        }
        if seen.insert((x, y)) {
            for &(add, i) in edits {
                pending.push_back((next(x, i, add), next(y, i, add), k + 1));
            }
        }
    }
    None
}

#[test]
fn every_pair_gets_a_shortest_separating_edit_or_the_same_state() {
    for (profile, sizes) in [
        (Profile::Asserted, [2, 6, 16]),
        (Profile::OwlSameAs, [2, 4, 16]),
        (Profile::Alias, [2, 5, 16]),
    ] {
        let aliases = if profile == Profile::Asserted {
            vec![]
        } else {
            vec![(0, 1)]
        };
        let mut edits = vec![];
        for (policy, n) in [Edits::Snapshot, Edits::Insert, Edits::Mutable]
            .into_iter()
            .zip(sizes)
        {
            if policy != Edits::Snapshot {
                edits.extend((0..4).map(|i| (policy == Edits::Insert, i)));
            }
            let plan = CountPlan::build(
                keys(4),
                profile,
                &aliases,
                policy,
                vec![true, true, false, false, false],
                15,
            )
            .unwrap();
            let report = plan.report();
            assert!(plan.verify());
            assert_eq!(report["states"], n);
            assert_eq!(report["dimensions"], n - 1);
            for a in 0..16 {
                assert_eq!(plan.run(a, &[]).unwrap(), answer(a, profile));
                for &e in &edits {
                    assert_eq!(
                        plan.run(a, &[e]).unwrap(),
                        answer(next(a, e.1, e.0), profile)
                    );
                }
                for b in 0..16 {
                    let result = plan.distinguish(a, b).unwrap();
                    let minimum = shortest(a, b, profile, &edits);
                    assert_eq!(result["equivalent"], minimum.is_none());
                    if let Some(length) = minimum {
                        let path: Vec<_> = result["edits"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .map(|op| (op[0] == "add", plan.key(op[1].as_str().unwrap()).unwrap()))
                            .collect();
                        assert_eq!(path.len(), length);
                        let outputs = [a, b].map(|mut x| {
                            for &(add, i) in &path {
                                x = next(x, i, add);
                            }
                            answer(x, profile)
                        });
                        assert_ne!(outputs[0], outputs[1]);
                        assert_eq!(result["answers"], json!(outputs));
                    }
                }
            }
        }
    }
}

#[test]
fn arbitrary_count_truth_tables_constants_and_transitive_aliases() {
    for table in 0..16 {
        let raw: Vec<bool> = (0..4).map(|k| table & (1 << k) != 0).collect();
        let plan = CountPlan::build(
            keys(3),
            Profile::Asserted,
            &[],
            Edits::Mutable,
            raw.clone(),
            7,
        )
        .unwrap();
        assert!(plan.verify());
        for mask in 0usize..8 {
            assert_eq!(
                plan.run(mask, &[]).unwrap(),
                raw[mask.count_ones() as usize]
            );
        }
        if table == 0 || table == 15 {
            assert_eq!(plan.report()["bits"], 0);
            assert_eq!(plan.report()["dimensions"], 0);
        }
        for limit in [0, 7] {
            let projected = CountPlan::build(
                keys(3),
                Profile::Alias,
                &[(0, 1), (1, 2)],
                Edits::Mutable,
                raw.clone(),
                limit,
            )
            .unwrap();
            assert_eq!(projected.run(7, &[(false, 1), (false, 0)]).unwrap(), raw[1]);
            assert_eq!(
                projected
                    .run(7, &[(false, 1), (false, 0), (false, 2)])
                    .unwrap(),
                raw[0]
            );
        }
    }
    let exhausted = CountPlan::build(
        keys(3),
        Profile::Asserted,
        &[],
        Edits::Insert,
        vec![true, true, false, false],
        0,
    )
    .unwrap();
    assert!(!exhausted.verify());
    assert_eq!(exhausted.report()["status"], "residual");
    assert!(!exhausted.run(1, &[(true, 1)]).unwrap());
    assert!(exhausted.run(2, &[(false, 1)]).is_err());
    assert!(exhausted.run(8, &[]).is_err());
}

#[test]
fn extend_a_basis_for_repeated_uses_without_a_product_primitive() {
    for (n, before, after) in [(2, 2, 3), (3, 6, 12), (4, 12, 24)] {
        let v = choice(n, 2, 256).unwrap();
        assert_eq!(v["singleDimensions"], before);
        assert_eq!(v["dimensions"], after);
        assert!(v["collision"].is_object());
        if n == 2 {
            assert_eq!(v["newCoordinates"], json!([["0", "0", "0", "1"]]));
            assert_eq!(v["decoder"][3], json!(["0", "1", "1", "-1"]));
        }
    }
    let once = choice(3, 1, 27).unwrap();
    assert!(once["collision"].is_null());
    assert_eq!(once["dimensions"], 6);
    assert_eq!(choice(4, 2, 255).unwrap()["status"], "residual");
}

#[test]
fn local_redundancy_and_absent_receipts_are_insufficient() {
    let cut = check_cut(&[(0, 0, false), (1, 1, true)]).unwrap();
    assert_eq!(cut["canDropLeft"], true);
    assert_eq!(cut["canDropRight"], true);
    assert_eq!(cut["canDropBoth"], false);
    assert_eq!(cut["distinguishingRows"], json!([0, 1]));
    assert_eq!(
        check_cut(&[(0, 0, false), (0, 1, false)]).unwrap()["canDropBoth"],
        true
    );
    assert!(check_cut(&[(0, 0, false), (0, 0, true)]).is_err());
    assert_eq!(retry(true, false)["histories"][1]["afterRetryAndDrain"], 2);
    assert_eq!(retry(true, true)["histories"][1]["afterRetryAndDrain"], 1);
    assert_eq!(
        retry(false, false)["histories"].as_array().unwrap().len(),
        1
    );
}

#[test]
fn updates_on_correlated_mixtures_match_exact_reference_and_refuse_invalid_weights() {
    use rdfx_runtime::exact::Number;
    let q = |n: i32, k: i32| Number::new(n.into(), k.into());
    for limit in [0, 15] {
        let plan = CountPlan::build(
            keys(4),
            Profile::Asserted,
            &[],
            Edits::Mutable,
            vec![true, true, false, false, false],
            limit,
        )
        .unwrap();
        // Both distributions have the same marginals for the first two
        // facts. Only the second law has exactly one of those facts.
        let a = [(0, q(1, 2)), (3, q(1, 2))];
        let b = [(1, q(1, 2)), (2, q(1, 2))];
        assert_eq!(plan.expectation(&a, &[]).unwrap(), q(1, 2));
        assert_eq!(plan.expectation(&b, &[]).unwrap(), q(1, 1));
        let edits = [
            (true, 2),
            (false, 0),
            (true, 1),
            (false, 2),
            (false, 1),
            (true, 3),
        ];
        let mixture: Vec<_> = (0..16).map(|m| (m, q(m as i32 + 1, 136))).collect();
        for k in 0..=edits.len() {
            let expected = mixture
                .iter()
                .filter(|(m, _)| {
                    let state = edits[..k]
                        .iter()
                        .fold(*m, |x, &(present, i)| next(x, i, present));
                    answer(state, Profile::Asserted)
                })
                .map(|(_, w)| w)
                .sum::<Number>();
            assert_eq!(plan.expectation(&mixture, &edits[..k]).unwrap(), expected);
        }
        assert!(plan.expectation(&[(0, q(1, 2))], &[]).is_err());
        assert!(
            plan.expectation(&[(0, q(-1, 2)), (2, q(3, 2))], &[])
                .is_err()
        );
        assert!(plan.expectation(&[(16, q(1, 1))], &[]).is_err());
        assert!(plan.expectation(&a, &[(false, 4)]).is_err());
    }
}
