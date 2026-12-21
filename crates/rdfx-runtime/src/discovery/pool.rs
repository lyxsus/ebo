//! Counterfactual scalar search. The enumerator sees five scalar columns,
//! never the oracle's normalizer. A separate algebraic checker can use
//! the exact denotation of the resolved consumer.
use super::{Result, residual};
use num_rational::Ratio;
use num_traits::{One, Zero};
use serde_json::{Value as Json, json};
use std::collections::{BTreeMap, HashSet};

// Only used on the fixed alphabet and trees with at most four leaves.
// All leaf numerators and denominators have absolute value <= 5.
// Even an unreduced k-leaf result is bounded by 2^(k-1)*5^k.
type Q = Ratio<i64>;
const OPS: [char; 4] = ['+', '-', '*', '/'];
fn apply(op: char, x: Q, y: Q) -> Option<Q> {
    Some(match op {
        '+' => x + y,
        '-' => x - y,
        '*' => x * y,
        '/' if !y.is_zero() => x / y,
        'm' => x.min(y),
        'M' => x.max(y),
        'l' => x,
        'r' => y,
        _ => return None,
    })
}

struct Feature {
    name: String,
    values: Vec<Q>,
    tree: Option<(char, usize, usize)>,
}

const LETTERS: [(i64, i64); 6] = [(1, -1), (1, 0), (1, 1), (2, -1), (2, 0), (2, 1)];
const WIDTH: usize = LETTERS.len();

fn probes() -> Vec<Feature> {
    // Scores in log(2) units give exact weights 1,2. Only mean
    // observations before and after an extra token enter the grammar.
    let letters = &LETTERS;
    let samples: Vec<_> = letters
        .iter()
        .map(|&a| vec![a])
        .chain(
            letters
                .iter()
                .flat_map(|&a| letters.iter().map(move |&b| vec![a, b])),
        )
        .collect();
    let oracle = |s: &[(i64, i64)]| {
        Q::new(
            s.iter().map(|(w, v)| w * v).sum(),
            s.iter().map(|(w, _)| w).sum(),
        )
    };
    ["m", "p", "q", "0", "1"]
        .into_iter()
        .map(|name| {
            let values = samples
                .iter()
                .map(|s| match name {
                    "m" => oracle(s),
                    "p" | "q" => {
                        let mut t = s.clone();
                        t.push((1, i64::from(name == "q")));
                        oracle(&t)
                    }
                    "0" => Q::zero(),
                    _ => Q::one(),
                })
                .collect();
            Feature {
                name: name.into(),
                values,
                tree: None,
            }
        })
        .collect()
}

fn merges(v: &[Q]) -> Vec<char> {
    ['+', '-', '*', '/', 'm', 'M', 'l', 'r']
        .into_iter()
        .filter(|&op| {
            (0..WIDTH).all(|a| {
                (0..WIDTH).all(|b| apply(op, v[a], v[b]) == Some(v[WIDTH + a * WIDTH + b]))
            })
        })
        .collect()
}

// Sparse bivariate polynomial in independent variables N and Z.
#[derive(Clone, PartialEq, Eq)]
struct Poly(BTreeMap<(usize, usize), i64>);
impl Poly {
    fn term(i: usize, j: usize) -> Self {
        Self(BTreeMap::from([((i, j), 1)]))
    }
    fn plus(&self, b: &Self, sign: i64) -> Self {
        let mut out = self.clone();
        for (&k, &v) in &b.0 {
            *out.0.entry(k).or_default() += v * sign;
        }
        out.0.retain(|_, v| *v != 0);
        out
    }
    fn times(&self, b: &Self) -> Self {
        let mut out = BTreeMap::new();
        for (&(i, j), &x) in &self.0 {
            for (&(k, l), &y) in &b.0 {
                *out.entry((i + k, j + l)).or_default() += x * y;
            }
        }
        out.retain(|_, v| *v != 0);
        Self(out)
    }
    // Sufficient condition for non-vanishing on every real N and Z>0.
    fn fixed_sign(&self) -> bool {
        !self.0.is_empty()
            && self.0.keys().all(|k| k.0 == 0)
            && (self.0.values().all(|&x| x > 0) || self.0.values().all(|&x| x < 0))
    }
    fn scaled(&self, k: i64) -> Self {
        Self(BTreeMap::new()).plus(self, k)
    }
}

fn symbolic(all: &[Feature], id: usize) -> Option<(Poly, Poly)> {
    let n = Poly::term(1, 0);
    let z = Poly::term(0, 1);
    let one = Poly::term(0, 0);
    let Some((op, i, j)) = all[id].tree else {
        return Some(match all[id].name.as_str() {
            "m" => (n, z),
            "p" => (n, z.plus(&one, 1)),
            "q" => (n.plus(&one, 1), z.plus(&one, 1)),
            "0" => (one.scaled(0), one),
            "1" => (one.clone(), one),
            _ => return None,
        });
    };
    let (a, b) = symbolic(all, i)?;
    let (c, d) = symbolic(all, j)?;
    Some(match op {
        '+' | '-' => (
            a.times(&d)
                .plus(&c.times(&b), if op == '+' { 1 } else { -1 }),
            b.times(&d),
        ),
        '*' => (a.times(&c), b.times(&d)),
        '/' if c.fixed_sign() => (a.times(&d), b.times(&c)),
        _ => return None,
    })
}

// These two samples propose coefficients. Polynomial identity and the
// division guards establish the statement over the whole positive domain.
fn linear(all: &[Feature], id: usize) -> Option<(Q, Q)> {
    let v = &all[id].values;
    let (a, b) = (v[2] - v[1], v[1]);
    let (p, q) = symbolic(all, id)?;
    let expected = Poly::term(1, 0)
        .scaled(a.numer() * b.denom())
        .plus(&Poly::term(0, 1).scaled(b.numer() * a.denom()), 1);
    (p.scaled(a.denom() * b.denom()) == q.times(&expected)).then_some((a, b))
}

fn fits(all: &[Feature], compatible: &[(usize, Vec<char>)]) -> Option<(Json, Q)> {
    // Prefer a positive mass coordinate, but keep a sign-reversed
    // certificate when the budget stops before its positive counterpart.
    let mut reversed = None;
    for (i, laws) in compatible {
        for (j, other) in compatible {
            for op in OPS {
                if !all[*i]
                    .values
                    .iter()
                    .zip(&all[*j].values)
                    .zip(&all[0].values)
                    .all(|((&x, &y), &m)| apply(op, x, y) == Some(m))
                {
                    continue;
                }
                // This verifier accepts a ratio of two additive, linear
                // coordinates. Other successful finite fits are not proofs.
                if op != '/' || !laws.contains(&'+') || !other.contains(&'+') {
                    continue;
                }
                let (Some((a, b)), Some((c, d))) = (linear(all, *i), linear(all, *j)) else {
                    continue;
                };
                if b.is_zero() && c.is_zero() && a == d && !d.is_zero() {
                    let proof = json!({"encoder":[all[*i].name,all[*j].name],"merge":["+","+"],"decoder":"x/y",
                        "reduced":["scale*N","scale*Z"],"scale":a.to_string(),"extraScalars":1,
                        "check":"all probe divisions guarded on Z>0, cross-multiply each encoder against scale*N or scale*Z, scale nonzero"});
                    if d > Q::zero() {
                        return Some((proof, a));
                    }
                    reversed.get_or_insert((proof, a));
                }
            }
        }
    }
    reversed
}

pub fn pool(depth: usize, budget: usize) -> Result<Json> {
    search(depth, budget).map(|(r, _)| r)
}

pub(crate) fn search(depth: usize, budget: usize) -> Result<(Json, Option<crate::exact::Number>)> {
    if depth > 3 {
        return Err("pool grammar is bounded to depth 0..3 binary operations".into());
    }
    let mut all = probes();
    let mut seen: HashSet<_> = all.iter().map(|f| f.values.clone()).collect();
    let mut levels = Vec::with_capacity(depth + 1);
    levels.push(0..all.len());
    let mut attempts = 0;
    let mut exhausted = false;
    'grow: for k in 1..=depth {
        let start = all.len();
        for i in 0..k {
            for a in levels[i].clone() {
                for b in levels[k - 1 - i].clone() {
                    for op in OPS {
                        if attempts >= budget {
                            exhausted = true;
                            break 'grow;
                        }
                        attempts += 1;
                        let Some(values) = all[a]
                            .values
                            .iter()
                            .zip(&all[b].values)
                            .map(|(&x, &y)| apply(op, x, y))
                            .collect::<Option<Vec<_>>>()
                        else {
                            continue;
                        };
                        if seen.insert(values.clone()) {
                            let name = format!("({}{}{})", all[a].name, op, all[b].name);
                            all.push(Feature {
                                name,
                                values,
                                tree: Some((op, a, b)),
                            });
                        }
                    }
                }
            }
        }
        levels.push(start..all.len());
    }
    let compatible: Vec<_> = all
        .iter()
        .enumerate()
        .filter_map(|(i, f)| {
            let laws = merges(&f.values);
            (!laws.is_empty()).then_some((i, laws))
        })
        .collect();
    let found = fits(&all, &compatible);
    let scale = found
        .as_ref()
        .map(|(_, a)| crate::exact::Number::new((*a.numer()).into(), (*a.denom()).into()));
    let mut out = match found {
        Some((plan, _)) => json!({"domain":"weighted pool","status":"verified","plan":plan,
            "realization":"symbolic forward identity only, no kernel substitution"}),
        None => residual(
            "weighted pool",
            if exhausted { budget } else { depth },
            if exhausted {
                "arithmetic trees"
            } else {
                "binary operations per feature"
            },
        ),
    };
    out["search"] = json!({"inputs":["m","p","q","0","1"],"probes":"p, q append one unit-weight token of value 0, 1 respectively",
        "trees":["+","-","*","/"],"merge":["+","-","*","/","min","max","left","right"],"decoder":"one arithmetic operation on two features",
        "deduplication":"exact behavior on 6 singletons and 36 ordered pairs, first syntax kept",
        "weightAlphabet":[1,2],"valueAlphabet":[-1,0,1],"tokens":LETTERS,"completeLevels":levels.iter().map(|l|l.len()).collect::<Vec<_>>(),
        "budget":budget,"attempted":attempts,"maxOps":depth,"compatible":compatible.len()});
    out["scope"] = json!(
        "exact real forward mean, N=sum(w*v), Z=sum(w), w=exp(score), nonempty disjoint pools, fixed query and head"
    );
    out["authority"] = json!("none");
    out["fallback"] = json!("ordinary consumer, use checked M8 numerics for floating point");
    // Compute a collision rather than relying on a pre-selected pair.
    let m = &all[0].values;
    let collision = (0..WIDTH)
        .flat_map(|i| (i + 1..WIDTH).map(move |j| (i, j)))
        .find_map(|(i, j)| {
            if m[i] != m[j] {
                return None;
            }
            (0..WIDTH).find_map(|k| {
                let (a, b) = (m[WIDTH + i * WIDTH + k], m[WIDTH + j * WIDTH + k]);
                (a != b).then(|| {
                    json!({"tokens":[i,j],"partner":k,"local":m[i].to_string(),
                    "merged":[a.to_string(),b.to_string()]})
                })
            })
        });
    out["meanOnlyCollision"] = json!(collision);
    Ok((out, scale))
}
