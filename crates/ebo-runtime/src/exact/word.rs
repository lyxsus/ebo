//! Fractions whose parts fit a machine word. Most programs use no others, and
//! big numbers, expressions and their reduction cost far more than the step.
use super::{Atom, Number, Op};
use num_traits::ToPrimitive;
use std::cmp::Ordering;

/// A reduced fraction with a positive denominator.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Word {
    top: i64,
    bottom: i64,
    /// Whether it is a decimal, which its results are too.
    decimal: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Answer {
    Number(Word),
    Truth(bool),
}

impl From<i64> for Word {
    fn from(n: i64) -> Self {
        Self {
            top: n,
            bottom: 1,
            decimal: false,
        }
    }
}

impl Word {
    pub(crate) fn read(atom: &Atom) -> Option<Self> {
        let (n, decimal) = match atom {
            Atom::Num(n) => (n, false),
            Atom::Decimal(n, false) => (n, true),
            // The sign of a zero is for exact arithmetic to follow.
            _ => return None,
        };
        Some(Self {
            top: n.numer().to_i64()?,
            bottom: n.denom().to_i64()?,
            decimal,
        })
    }

    pub(crate) fn integer(self) -> Option<i64> {
        (self.bottom == 1 && !self.decimal).then_some(self.top)
    }

    pub(crate) fn atom(self) -> Atom {
        // Its parts have no common divisor already.
        let n = Number::new_raw(self.top.into(), self.bottom.into());
        if self.decimal {
            Atom::Decimal(n, false)
        } else {
            Atom::Num(n)
        }
    }

    fn reduced(top: i128, bottom: i128, decimal: bool) -> Option<Self> {
        let by = i128::try_from(divisor(top.unsigned_abs(), bottom.unsigned_abs())).ok()?;
        Some(Self {
            top: (top / by).try_into().ok()?,
            bottom: (bottom / by).try_into().ok()?,
            decimal,
        })
    }
}

fn divisor(mut a: u128, mut b: u128) -> u128 {
    while b != 0 {
        // Dividing machine words is much faster.
        if let (Ok(mut x), Ok(mut y)) = (u64::try_from(a), u64::try_from(b)) {
            while y != 0 {
                (x, y) = (y, x % y);
            }
            return x.into();
        }
        (a, b) = (b, a % b);
    }
    a
}

/// The answer that exact arithmetic gives, or `None` to leave the step to it:
/// other operations, parts that do not fit, a division by zero and a decimal
/// zero, whose sign depends on the operands.
pub(crate) fn apply(op: &Op, a: Word, b: Word) -> Option<Answer> {
    let [p, q, r, s] = [a.top, a.bottom, b.top, b.bottom].map(i128::from);
    let order = |wanted: fn(Ordering) -> bool| Some(Answer::Truth(wanted((p * s).cmp(&(r * q)))));
    let (top, bottom) = match op {
        Op::Add if q == s => (p + r, q),
        Op::Sub if q == s => (p - r, q),
        Op::Add => ((p * s).checked_add(r * q)?, q * s),
        Op::Sub => ((p * s).checked_sub(r * q)?, q * s),
        Op::Mul => (p * r, q * s),
        Op::Div if r > 0 => (p * s, q * r),
        Op::Div if r < 0 => (-(p * s), -(q * r)),
        Op::Eq => return order(Ordering::is_eq),
        Op::Ne => return order(Ordering::is_ne),
        Op::Lt => return order(Ordering::is_lt),
        Op::Le => return order(Ordering::is_le),
        Op::Gt => return order(Ordering::is_gt),
        Op::Ge => return order(Ordering::is_ge),
        _ => return None,
    };
    let decimal = a.decimal || b.decimal;
    if decimal && top == 0 {
        return None;
    }
    Word::reduced(top, bottom, decimal).map(Answer::Number)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::exact::reduce::compute;

    #[test]
    fn gives_the_answers_of_exact_arithmetic() {
        const PARTS: [i64; 15] = [
            i64::MIN,
            i64::MIN + 1,
            -4_294_967_296,
            -10_000,
            -7,
            -1,
            0,
            1,
            2,
            3,
            10,
            9_999,
            4_294_967_297,
            i64::MAX - 1,
            i64::MAX,
        ];
        let mut atoms = vec![];
        for top in PARTS {
            for bottom in PARTS.into_iter().filter(|n| *n > 0) {
                let n = Number::new(top.into(), bottom.into());
                atoms.push(Atom::Decimal(n.clone(), false));
                atoms.push(Atom::Num(n));
            }
        }
        atoms.push(Atom::Decimal(Number::from_integer(0.into()), true));
        let ops = [
            Op::Add,
            Op::Sub,
            Op::Mul,
            Op::Div,
            Op::Eq,
            Op::Ne,
            Op::Lt,
            Op::Le,
            Op::Gt,
            Op::Ge,
        ];
        let mut answered = 0;
        for a in &atoms {
            for b in &atoms {
                let (Some(x), Some(y)) = (Word::read(a), Word::read(b)) else {
                    continue;
                };
                for op in &ops {
                    let Some(answer) = apply(op, x, y) else {
                        continue;
                    };
                    let answer = match answer {
                        Answer::Number(n) => n.atom(),
                        Answer::Truth(yes) => Atom::Bool(yes),
                    };
                    let expected = compute(op, &[a, b], None).unwrap();
                    assert_eq!(answer, expected, "{a} {} {b}", op.label());
                    answered += 1;
                }
            }
        }
        assert!(answered > 300_000, "{answered} answers");
    }
}
