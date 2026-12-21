use ebo_binary::{Bytes, digest};
use ebo_runtime::representation::{packing, routes};
use ebo_skill::{Bank, CheckedLayout, CheckedPlan, Dispatch, Input, Package, Plan, pack, read};
use serde_json::json;
use std::path::{Path, PathBuf};

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../ebo-cli/tests/fixtures/e183")
}
fn e183() -> (Package, Bank, Input) {
    let d = fixture();
    let bytes = pack("skill.json", |name| read(d.join(name))).unwrap();
    (
        Package::verify(bytes, None).unwrap(),
        Bank::parse(read(d.join("bank.json")).unwrap().as_slice()).unwrap(),
        Input::parse(read(d.join("demo.json")).unwrap().as_slice()).unwrap(),
    )
}

#[test]
fn all_boolean_truth_tables_and_axis_dependencies() {
    for mask in 0..256 {
        let rows = (0..8)
            .map(|i| vec![(mask >> i) & 1, 1, i % 2])
            .collect::<Vec<_>>();
        let p = packing::derive(&[2, 2, 2], &[2, 4, 2], &rows).unwrap();
        let depends = (0..3)
            .filter(|k| (0..8).any(|i| rows[i][0] != rows[i ^ (4 >> k)][0]))
            .collect::<Vec<_>>();
        assert_eq!(p.summary["dependsOn"], json!([depends, [], [2]]));
        assert_eq!(p.summary["widths"], json!([1, 2, 1]));
        for (i, row) in rows.iter().enumerate() {
            assert_eq!(&p.checked.lookup(&[i / 4, i / 2 % 2, i % 2]).unwrap(), row)
        }
    }
}

#[test]
fn no_implicit_injectivity_or_commutativity_in_gather_composition() {
    let maps = (0..27)
        .map(|i| vec![i / 9, i / 3 % 3, i % 3])
        .collect::<Vec<_>>();
    for a in &maps {
        for b in &maps {
            let bank = vec![a.clone(), b.clone()];
            assert_eq!(
                routes::compose(&bank, &[0, 1]).unwrap(),
                [a[b[0]], a[b[1]], a[b[2]]]
            );
            assert_eq!(
                routes::compose(&bank, &[0, 1, 0]).unwrap(),
                [a[b[a[0]]], a[b[a[1]]], a[b[a[2]]]]
            );
            assert_eq!(routes::compose(&bank, &[]).unwrap(), [0, 1, 2]);
        }
    }
    assert!(routes::compose(&[vec![1, 0], vec![2]], &[0, 1]).is_err());
    assert!(routes::compose(&[vec![1, 0]], &[1]).is_err());
    assert!(routes::compose(&[vec![2, 0]], &[0]).is_err());
}

#[test]
fn constants_non_power_of_two_and_large_arity_keep_their_contract() {
    let p = packing::derive(&[1], &[1], &[vec![0]]).unwrap();
    assert_eq!(p.checked.byte_len(), 0);
    assert_eq!(p.checked.lookup(&[0]).unwrap(), [0]);
    let values = (0..15).map(|i| vec![i % 5; 11]).collect::<Vec<_>>();
    let p = packing::derive(&[3, 5], &[5; 11], &values).unwrap();
    assert_eq!(p.summary["allPartitions"], false);
    assert_eq!(p.checked.lookup(&[2, 4]).unwrap(), [4; 11]);
    assert!(p.checked.lookup(&[0, 5]).is_err());
    assert!(packing::derive(&[2], &[2], &[vec![0]]).is_err());
    assert!(packing::derive(&[1], &[3], &[vec![3]]).is_err());
    assert!(packing::derive(&[1], &[0], &[vec![0]]).is_err());
    assert!(packing::derive(&[usize::MAX], &[1], &[]).is_err());
}

#[test]
fn changing_one_cell_can_make_a_previously_irrelevant_axis_essential() {
    let mut cells = (0..64).map(|v| vec![v / 16, v % 4]).collect::<Vec<_>>();
    let original = packing::derive(&[4, 4, 4], &[4, 4], &cells).unwrap();
    assert_eq!(original.summary["dependsOn"], json!([[0], [2]]));
    cells[4][0] = 2;
    let err = CheckedLayout::verify(&[4, 4, 4], &[4, 4], &cells, &original.blocks).unwrap_err();
    assert!(err.contains("[0, 1, 0]"), "{err}");
    let changed = packing::derive(&[4, 4, 4], &[4, 4], &cells).unwrap();
    assert_eq!(changed.summary["dependsOn"], json!([[0, 1, 2], [2]]));
}

#[test]
fn e183_search_trades_payload_for_reuse_and_checks_every_dispatch() {
    let (package, bank, input) = e183();
    let pin = package.id();
    let direct = routes::discover(&package, pin, &bank, 8, 544).unwrap();
    let summary = &direct.report["controller"];
    assert_eq!(summary["widths"], json!([2, 2, 3, 3, 3, 3]));
    assert_eq!(summary["packedJointBytes"], 128);
    assert_eq!(summary["alignedJointBytes"], 384);
    assert_eq!(summary["recordBytes"], 32);
    assert_eq!(
        summary["records"],
        json!([
            {"axes":[0,2],"fields":[0,2,3],"widths":[2,3,3],"bytes":16},
            {"axes":[1,2],"fields":[1,4,5],"widths":[2,3,3],"bytes":16}
        ])
    );
    assert_eq!(direct.report["distinctRoutes"], 64);
    assert_eq!(direct.report["selected"]["routeBytes"], 512);
    let decoded = Plan::parse(&direct.plan.encode().unwrap()).unwrap();
    let verified = CheckedPlan::verify(&package, pin, &bank, &decoded).unwrap();
    assert_eq!(verified.receipt()["coordinatesChecked"], 1024);
    let expected = package.simulate(&bank, &input).unwrap();
    assert_eq!(verified.run(&input).unwrap(), expected);
    for (i, row) in package.table().rows.iter().enumerate() {
        let (state, event) = verified.domain().coords(i).unwrap();
        assert_eq!(&verified.transition(&state, event).unwrap(), row);
    }
    for (uses, budget) in [(1, 1000), (8, 32)] {
        let proposal = routes::discover(&package, pin, &bank, uses, budget).unwrap();
        assert!(matches!(proposal.plan.dispatch, Dispatch::Sequential {}));
        let plan = CheckedPlan::verify(&package, pin, &bank, &proposal.plan).unwrap();
        assert_eq!(plan.run(&input).unwrap(), expected);
    }
    assert!(routes::discover(&package, pin, &bank, 8, 31).is_err());
    assert!(routes::discover(&package, pin, &bank, 0, 544).is_err());
}

#[test]
fn changed_bytes_axes_widths_and_stale_context_do_not_verify() {
    let (package, bank, _) = e183();
    let pin = package.id();
    let original = routes::discover(&package, pin, &bank, 8, 1024)
        .unwrap()
        .plan;
    let reject = |bad: &Plan| assert!(CheckedPlan::verify(&package, pin, &bank, bad).is_err());
    for id in 0..10 {
        let mut bad = original.clone();
        match id {
            0 => bad.bank = "0".repeat(64),
            1 => bad.package = "0".repeat(64),
            2 => bad.blocks[0].axes[0] = 1,
            3 => bad.blocks[0].axes[0] = 9,
            4 => bad.blocks[0].fields[0] = 1,
            5 => bad.blocks[0].widths[0] = 3,
            6 => {
                bad.blocks.pop();
            }
            7 => bad.blocks[0].hex.push_str("00"),
            8 => bad.blocks[1].fields[0] = usize::MAX,
            _ => {
                bad.dispatch = Dispatch::Dictionary {
                    count: 0,
                    routes: String::new(),
                    codes: String::new(),
                }
            }
        }
        reject(&bad)
    }
    for i in 0..2 {
        for bit in 0..128 {
            let mut bad = original.clone();
            let mut buf = Bytes::from_hex(&bad.blocks[i].hex)
                .unwrap()
                .as_slice()
                .to_vec();
            buf[bit / 8] ^= 1 << (bit % 8);
            bad.blocks[i].hex = Bytes::from(buf).hex();
            reject(&bad)
        }
    }
    for case in 0..64 {
        let mut bad = original.clone();
        let Dispatch::Direct { routes } = &mut bad.dispatch else {
            panic!()
        };
        let mut bytes = Bytes::from_hex(routes).unwrap().as_slice().to_vec();
        bytes[case * 8 + case % 8] ^= 1;
        *routes = Bytes::from(bytes).hex();
        reject(&bad);
    }
    let mut stale = bank;
    stale.rows[0].indices.swap(0, 1);
    assert!(CheckedPlan::verify(&package, pin, &stale, &original).is_err());
}

// Independent fixtures for state-preserving controllers. The schedule
// determines the reference table without evaluating either Ebo program.
fn controller(
    source: &[u8],
    states: usize,
    events: usize,
    maps: &[(u16, [usize; 3])],
    actions: impl Fn(usize) -> Vec<usize>,
) -> (Package, Bank) {
    let bank = Bank {
        format: "ebo-bank/1".into(),
        probe_seed: 0,
        probe_count: 0,
        rows: maps
            .iter()
            .map(|&(id, indices)| ebo_skill::Operation {
                id,
                indices: indices.to_vec(),
            })
            .collect(),
    };
    let domain = json!({"states":[states], "events":events, "actions":actions(0).len()});
    let contract = bank.contract(None).unwrap();
    let spec = json!({
        "format":"ebo-skill/1", "entry":"x.ebo",
        "origin":{"source":"x.ebo", "sha256":digest(source), "run":"tiny"},
        "evidence":"kernel.json", "tensors":[], "bank":contract, "domain":domain
    });
    let rows = (0..states * events)
        .map(|i| json!({"next":[i/events], "actions":actions(i%events)}))
        .collect::<Vec<_>>();
    let table = json!({
        "format":"ebo-trace/1","sourceSha256":digest(source),"domain":domain,
        "identifiers":contract.identifiers(),"probeSeed":0,"probeCount":0,"rows":rows
    });
    let bytes = pack("skill.json", |key| {
        Ok(match key {
            "x.ebo" => source.to_vec(),
            "skill.json" => spec.to_string().into_bytes(),
            "kernel.json" => table.to_string().into_bytes(),
            _ => panic!(),
        }
        .into())
    })
    .unwrap();
    (Package::verify(bytes, None).unwrap(), bank)
}

#[test]
fn a_different_controller_discovers_one_shared_noninvertible_route() {
    let source = br#"shape=[3,2]. identifiers=[11,22]. probeSeed=0. probeCount=0.
        kernel(s,e)=[s,[0,1,0]].
        turn(b,z,e)=[z[0],z[1][b[0]][b[1]][b[0]]]."#;
    let (p, bank) = controller(source, 3, 2, &[(11, [1, 2, 0]), (22, [0, 0, 1])], |_| {
        vec![0, 1, 0]
    });
    let pin = p.id();
    let proposal = routes::discover(&p, pin, &bank, 16, 128).unwrap();
    assert_eq!(proposal.report["distinctRoutes"], 1);
    assert_eq!(proposal.report["selected"]["dispatch"], "dictionary");
    let checked = CheckedPlan::verify(&p, pin, &bank, &proposal.plan).unwrap();
    let input = Input {
        state: vec![2],
        payload: vec![13, 7, -2],
        events: vec![1, 0, 0, 1],
    };
    assert_eq!(
        checked.run(&input).unwrap(),
        p.simulate(&bank, &input).unwrap()
    );
    let mut bad = proposal.plan.clone();
    let Dispatch::Dictionary { routes, .. } = &mut bad.dispatch else {
        panic!()
    };
    *routes = "ff".into();
    assert!(CheckedPlan::verify(&p, pin, &bank, &bad).is_err());
}

#[test]
fn a_dictionary_can_encode_more_than_one_route_and_reject_unused_codes() {
    // 3 distinct non-permutations, packed 2-bit codes and an unaligned
    // final byte in both streams. The schedule depends only on the event.
    let source = br#"shape=[5,3]. identifiers=[0,1,2]. probeSeed=0. probeCount=0.
        kernel(s,e)=[s,[e,e]].
        turn(b,z,e)=[z[0],z[1][b[e]][b[e]]]."#;
    let (p, bank) = controller(
        source,
        5,
        3,
        &[(0, [0; 3]), (1, [1; 3]), (2, [2; 3])],
        |e| vec![e, e],
    );
    let pin = p.id();
    let cold = routes::discover(&p, pin, &bank, 1, 128).unwrap();
    let base = cold.report["controller"]["recordBytes"].as_u64().unwrap() as usize;
    // 18 bits of distinct routes plus 30 bits of codes take 7 bytes.
    let hot = routes::discover(&p, pin, &bank, 8, base + 7).unwrap();
    assert_eq!(hot.report["selected"]["dispatch"], "dictionary");
    assert_eq!(hot.report["selected"]["routeBytes"], 7);
    assert_eq!(hot.report["distinctRoutes"], 3);
    let verified = CheckedPlan::verify(&p, pin, &bank, &hot.plan).unwrap();
    for event in 0..3 {
        let input = Input {
            state: vec![4],
            payload: vec![0, 9, -2],
            events: vec![event],
        };
        assert_eq!(
            verified.run(&input).unwrap(),
            p.simulate(&bank, &input).unwrap()
        );
    }
    for (invalid, why) in [
        ("27000000", "unknown dispatch code"),
        ("00000000", "unused route"),
        ("00000080", "padding"),
    ] {
        let mut bad = hot.plan.clone();
        let Dispatch::Dictionary { codes, .. } = &mut bad.dispatch else {
            panic!()
        };
        *codes = invalid.into();
        assert!(
            CheckedPlan::verify(&p, pin, &bank, &bad)
                .err()
                .unwrap()
                .contains(why)
        );
    }
}
