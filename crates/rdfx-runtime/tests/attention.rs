use rdfx_runtime::{
    neural::{Tolerance, attention::*},
    tensor::Precision,
};
fn pool() -> Pool {
    serde_json::from_str(include_str!("../../../examples/neural/pool.json")).unwrap()
}

#[test]
fn high_shared_offset_survives_wire_and_empty_shards() {
    for p in [Precision::Float32, Precision::Float64] {
        let mut case = pool();
        case.context.precision = p;
        let tolerance = Tolerance::for_dtype(p);
        for _ in 0..3 {
            case.shards.rotate_left(1);
            for _ in 0..2 {
                case.shards.reverse();
                let result = case.evaluate().unwrap();
                let stats = result.stats.unwrap();
                assert_eq!((result.active, result.tokens), (3, 4));
                assert_eq!(stats.peak, 16777216.);
                tolerance
                    .check(
                        &[stats.shifted_log_mass, stats.mean[0]],
                        &[3f64.ln(), 1. / 3.],
                    )
                    .unwrap();
                assert_eq!(result.shard_bytes.len(), 3);
                for g in result.gradients.unwrap() {
                    let expected = if g.token.ends_with('3') {
                        [0., 0.]
                    } else if g.token.ends_with('2') {
                        [2. / 9., 1. / 3.]
                    } else {
                        [-1. / 9., 1. / 3.]
                    };
                    tolerance.check(&[g.logit, g.value[0]], &expected).unwrap();
                }
            }
        }
        case.shards[0].tokens.clear();
        for s in &mut case.shards {
            for t in &mut s.tokens {
                t.active = false;
            }
        }
        assert!(case.evaluate().is_err());
        case.incoming = None;
        assert!(case.evaluate().unwrap().stats.is_none());
    }
}

#[test]
fn forward_equality_does_not_authorize_lost_backward_state() {
    let mut p = pool();
    p.shards.truncate(1);
    p.shards[0].tokens[1].value = vec![2.];
    let mut other = p.clone();
    for t in &mut other.shards[0].tokens {
        t.value = vec![1.];
    }
    let a = p.shards[0].summarize(&p.context).unwrap();
    let b = other.shards[0].summarize(&other.context).unwrap();
    assert_eq!(a.stats(), b.stats());
    assert_eq!(a.pullback(&p.shards[0], &[1.]).unwrap()[0].logit, -0.5);
    assert_eq!(b.pullback(&other.shards[0], &[1.]).unwrap()[0].logit, 0.);
    assert!(a.pullback(&other.shards[0], &[1.]).is_err());
    assert!(a.pullback(&p.shards[0], &[1., 1.]).is_err());
}

#[test]
fn reject_retries_overlap_and_incompatible_consumers() {
    let p = pool();
    let source = &p.shards[0];
    let a = source.summarize(&p.context).unwrap();
    assert!(a.clone().merge(a.clone()).is_err());
    let mut retry = source.clone();
    retry.id.push('2');
    retry.tokens[0].active = false;
    assert!(
        a.clone()
            .merge(retry.summarize(&p.context).unwrap())
            .is_err()
    );
    retry.tokens[1].id = retry.tokens[0].id.clone();
    assert!(retry.summarize(&p.context).is_err());
    for field in 0..10 {
        let mut ctx = p.context.clone();
        match field {
            0 => ctx.model.push('x'),
            1 => ctx.revision.push('x'),
            2 => ctx.head.push('x'),
            3 => ctx.query.push('x'),
            4 => ctx.snapshot.push('x'),
            5 => ctx.space.push('x'),
            6 => ctx.value_keys[0].push('x'),
            7 => ctx.mask.push('x'),
            8 => ctx.draw.push('x'),
            _ => ctx.precision = Precision::Float64,
        }
        assert!(
            a.clone()
                .merge(p.shards[1].summarize(&ctx).unwrap())
                .is_err()
        );
        assert!(Summary::decode(&a.encode().unwrap(), &ctx).is_err());
    }
    let mut bytes: serde_json::Value = serde_json::from_slice(&a.encode().unwrap()).unwrap();
    bytes["stats"]["shiftedLogMass"] = serde_json::json!(2.);
    assert!(Summary::decode(&serde_json::to_vec(&bytes).unwrap(), &p.context).is_err());
    bytes["stats"] = serde_json::Value::Null;
    assert!(Summary::decode(&serde_json::to_vec(&bytes).unwrap(), &p.context).is_err());
}

#[test]
fn gradients_match_finite_differences_of_a_two_coordinate_attention_output() {
    let mut p = pool();
    p.context.precision = Precision::Float64;
    p.context.value_keys.push("urn:test:extra".into());
    p.incoming = Some(vec![0.3, -1.25]);
    for (i, t) in p
        .shards
        .iter_mut()
        .flat_map(|s| s.tokens.iter_mut())
        .enumerate()
    {
        t.logit = 0.2 * i as f64 - 1.;
        t.value.push(i as f64 - 2.);
    }
    let grads = p.evaluate().unwrap().gradients.unwrap();
    for (i, g) in grads.into_iter().enumerate() {
        for coord in 0..3 {
            let loss = |delta: f64| {
                let mut x = p.clone();
                let t = x
                    .shards
                    .iter_mut()
                    .flat_map(|s| s.tokens.iter_mut())
                    .nth(i)
                    .unwrap();
                if coord == 2 {
                    t.logit += delta;
                } else {
                    t.value[coord] += delta;
                }
                let out = x.evaluate().unwrap().stats.unwrap().mean;
                0.3 * out[0] - 1.25 * out[1]
            };
            let expected = if coord == 2 { g.logit } else { g.value[coord] };
            let got = (loss(1e-5) - loss(-1e-5)) / 2e-5;
            assert!(
                (got - expected).abs() < 1e-8,
                "{i} {coord} {got} {expected}"
            );
        }
    }
}

#[test]
fn extreme_finite_scores_and_nonfinite_inputs() {
    let mut case = pool();
    case.context.precision = Precision::Float64;
    case.shards[0].tokens[0].logit = -f64::MAX;
    case.shards[0].tokens[1].logit = -f64::MAX;
    case.shards[1].tokens[0].logit = f64::MAX;
    assert_eq!(case.evaluate().unwrap().stats.unwrap().mean, vec![1.]);
    case.shards[0].tokens[0].logit = f64::NAN;
    assert!(case.evaluate().is_err());
}

#[test]
fn even_empty_shards_pay_for_replicated_metadata() {
    let mut case = pool();
    case.shards = (0..4096)
        .map(|i| Shard {
            id: format!("urn:empty:{i}"),
            tokens: vec![],
        })
        .collect();
    case.incoming = None;
    case.context.value_keys = (0..257).map(|i| format!("urn:key:{i}")).collect();
    let error = case.evaluate().unwrap_err();
    assert!(error.message.contains("pool exceeds budget"));
    case.context.value_keys = (0..5)
        .map(|i| format!("urn:key:{i}:{}", "a".repeat(4000)))
        .collect();
    let error = case.evaluate().unwrap_err();
    assert!(error.message.contains("contexts exceed"));
}
