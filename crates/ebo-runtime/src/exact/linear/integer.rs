//! Intersect an integer lattice with one rational equation at a time.
//! A 2×2 Bézout basis change has determinant one. After each change every
//! integer parameter assignment is still represented, in both directions.
use super::{Budget, Elimination, LinearFamily, Number, One, Result, Zero, checked, invalid};
use crate::exact::{BigInt, MAX_BITS, exhausted, integer};
use num_integer::Integer;

fn bounded(n: BigInt) -> Result<BigInt> {
    if n.bits() > MAX_BITS {
        return Err(exhausted(
            "integer basis exceeds the exact arithmetic limit",
        ));
    }
    Ok(n)
}
fn dot(a: &[Number], b: &[Number]) -> Result<Number> {
    a.iter()
        .zip(b)
        .try_fold(Number::zero(), |s, (x, y)| checked(s + x * y))
}

impl Elimination {
    pub(super) fn lattice(
        &self,
        budget: &mut Budget,
        steps: &mut Vec<String>,
    ) -> Result<Option<LinearFamily>> {
        let n = self.variables.len();
        let mut origin = vec![Number::zero(); n];
        let mut basis: Vec<_> = (0..n)
            .map(|j| {
                let mut unit = vec![Number::zero(); n];
                unit[j] = Number::one();
                unit
            })
            .collect();
        for (i, row) in self.reduced.iter().take(self.pivots.len()).enumerate() {
            budget.spend(1)?;
            let rhs = checked(&row[n] - dot(row, &origin)?)?;
            let weights = basis
                .iter()
                .map(|col| dot(row, col))
                .collect::<Result<Vec<_>>>()?;
            let scale = weights
                .iter()
                .chain([&rhs])
                .try_fold(BigInt::one(), |s, x| bounded(s.lcm(x.denom())))?;
            let clear = |x: &Number| bounded(x.numer() * (&scale / x.denom()));
            let rhs = clear(&rhs)?;
            let weights = weights.iter().map(clear).collect::<Result<Vec<_>>>()?;
            let mut a = weights[0].clone();
            for (j, b) in weights.iter().enumerate().skip(1) {
                if b.is_zero() {
                    continue;
                }
                budget.spend(1)?;
                let eg = a.extended_gcd(b);
                let (p, q) = (integer(eg.x), integer(eg.y));
                let (r, s) = (integer(-b / &eg.gcd), integer(&a / &eg.gcd));
                let (left, right) = basis.split_at_mut(j);
                for (u, v) in left[0].iter_mut().zip(&mut right[0]) {
                    let first = checked(&p * &*u + &q * &*v)?;
                    let free = checked(&r * &*u + &s * &*v)?;
                    *u = first;
                    *v = free;
                }
                a = eg.gcd;
            }
            if a.is_zero() {
                return Err(invalid("expected an independent integer constraint"));
            }
            let (pin, remain) = rhs.div_rem(&a);
            steps.push(format!(
                "integer row {} · {a} must divide {rhs} · remainder {remain}",
                i + 1
            ));
            if !remain.is_zero() {
                return Ok(None);
            }
            let pin = integer(pin);
            for (base, dir) in origin.iter_mut().zip(basis.remove(0)) {
                *base = checked(&*base + &pin * dir)?;
            }
        }
        for row in &self.original {
            if dot(row, &origin)? != row[n] {
                return Err(invalid("integer origin failed replay"));
            }
            for col in &basis {
                if !dot(row, col)?.is_zero() {
                    return Err(invalid("integer kernel failed replay"));
                }
            }
        }
        steps.push("verified the integer origin and basis against every input equation".into());
        Ok(Some(LinearFamily {
            origin,
            basis,
            integral: true,
            free: (0..n).filter(|c| !self.pivots.contains(c)).collect(),
        }))
    }
}
