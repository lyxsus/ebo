use super::super::Engine;
use super::*;
use ebo_modules::{Program, Source};
use std::{collections::BTreeMap, sync::Barrier};

fn signal(h: usize, n: usize, d: usize, seed: u32) -> Array {
    let mut x = seed;
    Array {
        shape: vec![h, n, d],
        data: (0..h * n * d)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                ((x >> 8) as f32 - 8388608.) / 8388608.
            })
            .collect(),
    }
}
fn step(c: &mut KvCache, q: &Array, k: &Array, v: &Array) -> Vec<f32> {
    c.cursor = 0;
    c.count = q.shape[1];
    let args = [
        q.clone().output().unwrap(),
        k.clone().output().unwrap(),
        v.clone().output().unwrap(),
        Value::Integer(0),
    ];
    let result = c.evaluate(&args, false, 16).unwrap();
    c.position += c.count;
    Array::read(&result).unwrap().data
}

#[test]
fn exact_mha_gqa_and_independent_causal_oracle() {
    for (h, g, d) in [
        (1, 1, 1),
        (4, 1, 3),
        (4, 2, 8),
        (3, 3, 16),
        (12, 12, 64),
        (8, 2, 128),
    ] {
        let b = KvBudget::new(16 << 20);
        let mut a = KvCache::default();
        let mut c = b.cache();
        for (i, n) in [1, 30, 1, 1, 31, 33].into_iter().enumerate() {
            let seed = i as u32 * 3;
            let (q, k, v) = (
                signal(h, n, d, seed + 1),
                signal(g, n, d, seed + 2),
                signal(g, n, d, seed + 3),
            );
            let expected = step(&mut a, &q, &k, &v);
            let actual = step(&mut c, &q, &k, &v);
            assert!(
                expected
                    .iter()
                    .zip(&actual)
                    .all(|(x, y)| x.to_bits() == y.to_bits())
            );
            // No Ebo math, page access, SIMD or shared softmax in the FP64 oracle.
            let (keys, values) = a.layers[0].as_ref();
            for (r, query) in q.data.chunks_exact(d).enumerate() {
                let start = (r / n) * g / h * a.position * d;
                let end = start + (a.position - n + r % n + 1) * d;
                let weights: Vec<_> = keys.data[start..end]
                    .chunks_exact(d)
                    .map(|key| {
                        (key.iter()
                            .zip(query)
                            .map(|(&x, &y)| x as f64 * y as f64)
                            .sum::<f64>()
                            / (d as f64).sqrt())
                        .exp()
                    })
                    .collect();
                let mass = weights.iter().sum::<f64>();
                for j in 0..d {
                    let y = weights
                        .iter()
                        .enumerate()
                        .map(|(t, &x)| x * values.data[start + t * d + j] as f64)
                        .sum::<f64>()
                        / mass;
                    assert!((actual[r * d + j] as f64 - y).abs() < 2e-6);
                }
            }
        }
        assert_eq!(b.layer_calls(), 6);
        assert_eq!(b.copied_bytes(), 0);
        drop(c);
        assert_eq!(b.live_bytes(), 0);
    }
}

#[test]
fn long_seeded_history_and_page_crossings() {
    for (t, d) in [(8190, 128), (65535, 8)] {
        let b = KvBudget::new(64 << 20);
        let mut c = b.cache();
        let (k, v) = (signal(2, t, d, 41), signal(2, t, d, 91));
        let mut s = Store {
            g: 2,
            d,
            t: 0,
            pages: vec![],
        };
        s.append(&b, &k, &v).unwrap();
        c.paged.as_mut().unwrap().layers.push(s);
        c.position = t;
        let mut a = KvCache {
            position: t,
            layers: vec![Rc::new((k, v))],
            ..Default::default()
        };
        for n in [1, 3, 1] {
            let (q, k, v) = (
                signal(4, n, d, 11),
                signal(2, n, d, 12),
                signal(2, n, d, 13),
            );
            let expected = step(&mut a, &q, &k, &v);
            let actual = step(&mut c, &q, &k, &v);
            assert!(
                expected
                    .iter()
                    .zip(&actual)
                    .all(|(x, y)| x.to_bits() == y.to_bits())
            );
        }
        assert_eq!(b.layer_calls(), 3);
    }
}

fn export(c: &KvCache) -> Vec<Vec<u8>> {
    let mut records = vec![];
    c.write_prefix(|x| {
        records.push(x.to_vec());
        Ok(())
    })
    .unwrap();
    records
}
#[test]
fn fork_trim_restore_and_torn_record_rollback() {
    let b = KvBudget::new(1 << 20);
    let mut c = b.cache();
    let x = signal(2, 63, 8, 2);
    step(&mut c, &x, &x, &x);
    let original = export(&c);
    let mut child = c.clone();
    child.truncate(33);
    let records = export(&child);
    assert_eq!(records.last().unwrap().len(), 2 * 8 * 8);
    let read = |v: Vec<Vec<u8>>| {
        let mut it = v.into_iter();
        b.read_prefix(33, |_| it.next().ok_or("missing".into()))
    };
    let before = b.live_bytes();
    for i in 0..records.len() {
        let mut broken = records.clone();
        broken[i].pop();
        assert!(read(broken).is_err());
        assert_eq!(b.live_bytes(), before);
    }
    let mut bad = records.clone();
    bad[3][..4].copy_from_slice(&f32::NAN.to_le_bytes());
    assert!(read(bad).is_err());
    assert_eq!(b.live_bytes(), before);
    let mut recovered = read(records).unwrap();
    let y = signal(2, 4, 8, 3);
    assert_eq!(
        step(&mut child, &y, &y, &y),
        step(&mut recovered, &y, &y, &y)
    );
    assert_eq!(b.copied_bytes(), 2 * 8 * 8);
    assert_eq!(original, export(&c));
    drop((c, child, recovered));
    assert_eq!(b.live_bytes(), 0);
}

#[test]
fn budget_is_shared_by_threads_and_released() {
    let b = KvBudget::new(3 * P * 8);
    let barrier = Barrier::new(8);
    std::thread::scope(|scope| {
        let jobs: Vec<_> = (0..8)
            .map(|_| {
                scope.spawn(|| {
                    let mut c = b.cache();
                    let x = signal(1, 1, 1, 1);
                    let ok = c
                        .paged
                        .as_mut()
                        .unwrap()
                        .run(0, 0, x.clone(), x.clone(), x)
                        .is_ok();
                    barrier.wait();
                    drop(c);
                    ok as usize
                })
            })
            .collect();
        assert_eq!(
            jobs.into_iter().map(|j| j.join().unwrap()).sum::<usize>(),
            3
        );
    });
    assert_eq!((b.live_bytes(), b.peak_bytes()), (0, 3 * P * 8));
}

#[test]
fn interrupted_sessions_never_publish_or_damage_siblings() {
    let p = Program::link(
        Source::new(
            "test.ebo",
            "a=cachedAttention(x,x,x,0). b=cachedAttention(x,x,x,1).",
        ),
        |_, _| Err("no imports".into()),
    )
    .unwrap();
    let inputs = BTreeMap::from([("x".into(), signal(1, 1, 1, 41).output().unwrap())]);
    let mut deny = |_: &str, _: &str| Err("no graph".to_string());
    let b = KvBudget::new(3 * P * 8);
    let mut e = Engine::inference(&p, &mut deny, inputs.clone());
    e.begin_decode(b.cache(), 1);
    e.select("a").unwrap();
    e.select("b").unwrap();
    let root = e.finish_decode().unwrap();
    let bytes = export(&root);
    for cancel in [false, true] {
        let (scope, stop) = ebo_memory::read_scope();
        let result = scope.run(|| {
            let mut deny = |_: &str, _: &str| Err("no graph".to_string());
            let mut e = Engine::inference(&p, &mut deny, inputs.clone());
            e.begin_decode(root.clone(), 1);
            e.select("a").unwrap();
            if cancel {
                assert!(stop.cancel());
            } else {
                assert!(e.select("b").is_err());
            }
            assert!(e.finish_decode().is_err());
            assert!(e.finish_decode().is_err());
        });
        assert_eq!(result.is_err(), cancel);
        assert_eq!(b.live_bytes(), 2 * P * 8);
        assert_eq!(export(&root), bytes);
    }
    let mut e = Engine::inference(&p, &mut deny, inputs);
    e.begin_decode(root, 1);
    e.select("a").unwrap();
    e.select("b").unwrap();
    assert_eq!(e.finish_decode().unwrap().position(), 2);
    assert_eq!(b.live_bytes(), 0);
}
