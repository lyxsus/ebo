//! Lower a finite action schedule to an index map. Evaluate the schedule
//! backwards per output position, then challenge it with forward gathers.
use super::packing::{self, Writer, width};
use ebo_skill::{Bank, CheckedPlan, Dispatch, Input, Package, Plan};
use serde_json::{Value as Json, json};
use std::collections::BTreeMap;

type Result<T> = std::result::Result<T, String>;

pub struct Proposal {
    pub plan: Plan,
    pub report: Json,
}

fn backwards(bank: &[Vec<usize>], order: &[usize], size: usize) -> Vec<usize> {
    (0..size)
        .map(|mut idx| {
            for &op in order.iter().rev() {
                idx = bank[op][idx]
            }
            idx
        })
        .collect()
}

/// A gather needs no inverse. The same source index may occur many times.
pub fn compose(bank: &[Vec<usize>], order: &[usize]) -> Result<Vec<usize>> {
    let n = bank.first().ok_or("empty gather bank")?.len();
    if n == 0
        || n > 65536
        || bank.len() > (1 << 20) / n
        || order.len() > (1 << 24) / n
        || bank
            .iter()
            .any(|row| row.len() != n || row.iter().any(|&v| v >= n))
        || order.iter().any(|&id| id >= bank.len())
    {
        return Err("incompatible gather widths, index, schedule or budget".into());
    }
    let route = backwards(bank, order, n);
    let mut oracle = (0..n).collect::<Vec<_>>();
    for &op in order {
        oracle = bank[op].iter().map(|&i| oracle[i]).collect()
    }
    if route != oracle {
        return Err("composed gather differs from sequential reference".into());
    }
    Ok(route)
}

struct Routes {
    all: Writer,
    unique: Writer,
    codes: Vec<usize>,
    count: usize,
}

fn candidates(package: &Package, bank: &[Vec<usize>]) -> Routes {
    let size = package.spec().bank.width;
    let bits = width(size);
    let mut result = Routes {
        all: Writer::default(),
        unique: Writer::default(),
        codes: Vec::new(),
        count: 0,
    };
    let mut codes = BTreeMap::new();
    for step in &package.table().rows {
        let route = backwards(bank, &step.actions, size);
        for &index in &route {
            result.all.push(index, bits)
        }
        let code = *codes.entry(route.clone()).or_insert_with(|| {
            for index in route {
                result.unique.push(index, bits)
            }
            result.count += 1;
            result.count - 1
        });
        result.codes.push(code)
    }
    result
}

/// 'uses' counts visits to each input case. Work is the number of scalar
/// indexed reads, including cold construction of the route cache. It is a
/// deterministic objective, not elapsed time on any target.
pub fn discover(
    package: &Package,
    pin: &str,
    bank: &Bank,
    uses: u32,
    budget: usize,
) -> Result<Proposal> {
    if uses == 0 {
        return Err("expected a positive reuse count".into());
    }
    let spec = package.spec();
    let replay = crate::skill::replay(
        package,
        pin,
        bank,
        &Input {
            state: vec![0; spec.domain.states.len()],
            payload: vec![0; spec.bank.width],
            events: vec![],
        },
    )?;
    let bound = spec.bank.bind(bank)?;
    let table = package.table();
    let d = &spec.domain;
    let mut shape = d.states.clone();
    shape.push(d.events);
    let mut ranges = d.states.clone();
    ranges.extend(std::iter::repeat_n(bound.rows().len(), d.actions));
    let rows = table
        .rows
        .iter()
        .map(|s| s.next.iter().chain(&s.actions).copied().collect())
        .collect::<Vec<_>>();
    let packing = packing::derive(&shape, &ranges, &rows)?;
    let base = packing.checked.byte_len();
    if base > budget {
        return Err(format!(
            "no candidate within {budget} data bytes, smallest searched controller needs {base}. The reference remains available"
        ));
    }

    let options = candidates(package, bound.rows());
    let cases = d.size()?;
    let size = spec.bank.width;
    let once = cases as u64 * size as u64;
    let build = once * d.actions as u64;
    let calls = uses as u64;
    let mut alternatives = Vec::new();
    let mut consider = |kind: &str, extra: usize, reads: u64| {
        let bytes = base + extra;
        let eligible = bytes <= budget;
        alternatives.push(
            json!({"kind":kind,"payloadBytes":bytes,"indexedReads":reads,"withinBudget":eligible}),
        );
        (eligible, reads, bytes)
    };
    let direct_bytes = (cases * size * width(size)).div_ceil(8);
    let dict_bytes = (options.count * size * width(size)).div_ceil(8)
        + (cases * width(options.count)).div_ceil(8);
    let costs = [
        consider("sequential", 0, build * calls),
        consider("direct", direct_bytes, build + once * calls),
        consider(
            "dictionary",
            dict_bytes,
            build
                + once * calls
                + if options.count > 1 {
                    calls * cases as u64
                } else {
                    0
                },
        ),
    ];
    let selected = (0..3)
        .filter(|&i| costs[i].0)
        .min_by_key(|&i| (costs[i].1, costs[i].2, i))
        .unwrap();
    let dispatch = match selected {
        0 => Dispatch::Sequential {},
        1 => Dispatch::Direct {
            routes: options.all.finish().hex(),
        },
        _ => {
            let mut codes = Writer::default();
            for code in options.codes {
                codes.push(code, width(options.count))
            }
            Dispatch::Dictionary {
                count: options.count,
                routes: options.unique.finish().hex(),
                codes: codes.finish().hex(),
            }
        }
    };
    let plan = Plan {
        format: "ebo-plan/1".into(),
        package: pin.into(),
        bank: bound.contract().digest(),
        blocks: packing.blocks,
        dispatch,
    };
    let checked = CheckedPlan::verify(package, pin, bank, &plan)?;
    let report = json!({
        "controller":packing.summary,"perCaseUses":uses,"payloadBudget":budget,"distinctRoutes":options.count,
        "costUnit":"indexed scalar reads including cold route construction",
        "alternatives":alternatives,"selected":checked.receipt(),
        "sourceReplay":{"kernelCases":replay.kernel_cases,"taggedTurns":replay.tagged_turns},
    });
    Ok(Proposal { plan, report })
}
