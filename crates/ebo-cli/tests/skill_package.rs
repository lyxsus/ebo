use ebo_binary::{Bytes, digest};
use ebo_runtime as _;
use ebo_skill::{Bank, Domain, Input, Package, pack, validate_path};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::process::Command;

fn example() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../ebo-cli/tests/fixtures/e183")
}
fn file(path: &str) -> Bytes {
    ebo_skill::read(example().join(path)).unwrap()
}
fn build() -> Bytes {
    pack("skill.json", |name| Ok(file(name))).unwrap()
}
fn checked() -> Package {
    Package::verify(build(), None).unwrap()
}
fn bank() -> Bank {
    Bank::parse(file("bank.json").as_slice()).unwrap()
}

#[test]
fn stable_bytes_and_deduplicated_dependencies() {
    let first = build();
    let package = Package::verify(first.clone(), Some(&first.sha256())).unwrap();
    assert_eq!(package.files().len(), 6);
    assert!(!package.files().contains_key("bank.json"));
    assert_eq!(
        pack("skill.json", |name| Ok(package.files()[name].clone())).unwrap(),
        first
    );
    let aliased = pack("skill.json", |name| match name {
        "main.ebo" => Ok([
            file(name).as_slice(),
            b"\na=import(\"a.ebo\"). b=import(\"b.ebo\").",
        ]
        .concat()
        .into()),
        "a.ebo" | "b.ebo" => Ok(b"empty = 1.".to_vec().into()),
        _ => Ok(file(name)),
    })
    .unwrap();
    let receipt = Package::verify(aliased, None).unwrap().receipt();
    assert_eq!(receipt["files"].as_array().unwrap().len(), 8);
    assert_eq!(receipt["blobs"], 7);
}

#[test]
fn independent_verifier_and_table_interpreter_match_the_demo() {
    let bytes = build();
    let path = std::env::temp_dir().join(format!(
        "ebo-test-{}-{}.ebob",
        std::process::id(),
        bytes.sha256()
    ));
    let mut f = std::fs::File::create_new(&path).unwrap();
    std::io::Write::write_all(&mut f, bytes.as_slice()).unwrap();
    drop(f);
    let result = Command::new(env!("CARGO_BIN_EXE_ebo-skill-verify"))
        .arg(&path)
        .args([
            "--expect",
            &bytes.sha256(),
            "--simulate",
            "bank.json",
            "demo.json",
        ])
        .current_dir(example())
        .output()
        .unwrap();
    std::fs::remove_file(path).unwrap();
    assert!(result.status.success(), "{result:?}");
    let json: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(json["executed"], false);
    let steps = &json["tableSteps"];
    assert_eq!(steps.as_array().unwrap().len(), 24);
    assert_eq!(
        digest(&serde_json::to_vec(steps).unwrap()),
        "09bda3ab866a770d227f24129a87f55c5c9f84e2687dda94b8a07dd8f04ed1e0"
    );
}

#[test]
fn rejects_truncation_header_changes_blob_changes_and_extra_bytes() {
    let original = build();
    let raw = original.as_slice();
    let header = 16 + u64::from_le_bytes(raw[8..16].try_into().unwrap()) as usize;
    for n in [0, 1, 8, 15, 16, header - 1, header, raw.len() - 1] {
        assert!(Package::verify(original.slice(0..n).unwrap(), None).is_err())
    }
    let index: serde_json::Value = serde_json::from_slice(&raw[16..header]).unwrap();
    let mut pos = header;
    for blob in index["blobs"].as_array().unwrap() {
        let mut changed = raw.to_vec();
        changed[pos] ^= 1;
        assert!(Package::verify(changed.into(), None).is_err());
        pos += blob["bytes"].as_u64().unwrap() as usize;
    }
    assert_eq!(pos, raw.len());
    let mut extra = raw.to_vec();
    extra.push(0);
    assert!(Package::verify(extra.into(), None).is_err());
    assert!(Package::verify(original.clone(), Some(&"0".repeat(64))).is_err());
    for (a, b) in [
        ("main.ebo", "../x.ebo"),
        ("kernel.json", "../bad.json"),
        ("main.ebo", "MAIN.ebo"),
        ("skill.json", "other.json"),
    ] {
        let mut changed = raw.to_vec();
        let i = changed
            .windows(a.len())
            .position(|w| w == a.as_bytes())
            .unwrap();
        changed[i..i + a.len()].copy_from_slice(b.as_bytes());
        assert!(Package::verify(changed.into(), None).is_err(), "{b}")
    }
}
#[test]
fn rejects_hidden_files_absolute_paths_traversal_and_aliases() {
    for path in [
        "/root",
        "a/../root",
        "a//b",
        "a/./b",
        "/",
        "a\\b",
        "a:b",
        ".git/config",
        "con",
        "prn.txt",
        "nul.ebo",
        "aux",
        "COM9",
        "Tail.",
        "x\0",
        "x /c",
    ] {
        assert!(validate_path(path).is_err(), "{path}")
    }
    for req in [
        "../escape.ebo",
        "https://test.invalid/remote.ebo",
        "/absolute.ebo",
        "./.git/config",
    ] {
        let err = pack("skill.json", |name| {
            if name == "main.ebo" {
                return Ok(format!("x=import(\"{req}\").").into_bytes().into());
            }
            if name.ends_with(".ebo") {
                assert_eq!(name, "skill.ebo")
            }
            Ok(file(name))
        })
        .unwrap_err();
        assert!(err.contains("cannot link"), "{err}");
    }
}
#[test]
fn reject_short_labels_without_full_ordered_gather_content() {
    let package = checked();
    let contract = &package.spec().bank;
    let bank = bank();
    let bound = contract.bind(&bank).unwrap();
    let mut reversed = bank.clone();
    reversed.rows.reverse();
    assert_eq!(bound.rows(), contract.bind(&reversed).unwrap().rows());
    for change in 0..7 {
        let mut bad = bank.clone();
        match change {
            0 => bad.rows[0].indices.swap(0, 1),
            1 => bad.rows[0].indices[0] = 16,
            2 => bad.rows[0].id = bad.rows[1].id,
            3 => bad.probe_seed += 1,
            4 => {
                bad.rows.pop();
            }
            5 => {
                bad.rows[0].indices.pop();
            }
            _ => bad.rows[1].id = 0,
        }
        assert!(contract.bind(&bad).is_err(), "{change}");
    }
    let mut changed = contract.clone();
    changed.challenges.as_mut().unwrap()[0][0] ^= 1;
    assert!(changed.bind(&bank).is_err());
    assert_eq!(
        bank.contract(contract.challenges.clone()).unwrap(),
        *contract
    );
    assert!(bound.apply(vec![1; 16], &[8]).is_err());
    let mut invalid = Input::parse(file("demo.json").as_slice()).unwrap();
    invalid.events.push(4);
    assert!(package.simulate(&bank, &invalid).is_err());
}

#[test]
fn never_uses_a_partial_table_or_an_undeclared_tensor() {
    for change in 0..7 {
        let bad = pack("skill.json", |file_name| {
            let bytes = file(file_name);
            if file_name
                == if change < 3 {
                    "kernel.json"
                } else {
                    "skill.json"
                }
            {
                let mut v: serde_json::Value = serde_json::from_slice(bytes.as_slice()).unwrap();
                match change {
                    0 => {
                        v["rows"].as_array_mut().unwrap().pop();
                    }
                    1 => v["rows"][0]["next"][0] = json!(4),
                    2 => v["rows"][0]["actions"][0] = json!(8),
                    3 => v["tensors"][0]["shape"] = json!([32]),
                    4 => v["tensors"][1]["dtype"] = json!("Int3"),
                    5 => v["origin"]["sha256"] = json!("0".repeat(64)),
                    _ => v["permissions"] = json!(["read"]),
                }
                return Ok(v.to_string().into_bytes().into());
            }
            Ok(bytes)
        });
        assert!(bad.is_err(), "{change}");
    }
}

#[test]
fn mixed_radix_coordinates_have_no_hidden_four_by_four_assumption() {
    for states in [vec![1], vec![3, 5], vec![2, 3, 7]] {
        let d = Domain {
            states,
            events: 5,
            actions: 3,
        };
        for i in 0..d.size().unwrap() {
            let (s, e) = d.coords(i).unwrap();
            assert_eq!(d.id(&s, e).unwrap(), i);
        }
        assert!(d.coords(d.size().unwrap()).is_err());
    }
    assert!(
        Domain {
            states: vec![usize::MAX, 2],
            events: 3,
            actions: 1
        }
        .size()
        .is_err()
    )
}
