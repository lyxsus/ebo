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

/// A small fraction in one register, for machine code: the numerator, the
/// denominator less one in as few bits as it takes, how many those are, and a
/// bit for a decimal. Equal fractions of one kind have the same word.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(transparent)]
pub(crate) struct Packed(pub(crate) u64);

impl Packed {
    /// Stands for a number that does not fit. No fraction has this word.
    pub(crate) const NONE: Self = Self(u64::MAX);
    /// The bits of a whole number below its value.
    pub(crate) const LOW: u32 = 7;

    pub(crate) fn read(atom: &Atom) -> Self {
        Word::read(atom).map_or(Self::NONE, Self::new)
    }

    pub(crate) fn whole(n: i64) -> Self {
        Self::new(n.into())
    }

    #[inline]
    fn new(n: Word) -> Self {
        let rest = (n.bottom - 1) as u64;
        let bits = u64::BITS - rest.leading_zeros();
        let low = Self::LOW + bits;
        if low >= u64::BITS || n.top << low >> low != n.top {
            return Self::NONE;
        }
        let kind = u64::from(bits) << 1 | u64::from(n.decimal);
        Self((n.top << low) as u64 | rest << Self::LOW | kind)
    }

    /// The word of a fraction, not of `NONE`.
    #[inline]
    pub(crate) fn word(self) -> Word {
        let bits = (self.0 >> 1 & 63) as u32;
        let rest = self.0 >> Self::LOW & ((1 << bits) - 1);
        Word {
            top: self.0 as i64 >> (Self::LOW + bits),
            bottom: rest as i64 + 1,
            decimal: self.0 & 1 != 0,
        }
    }

    pub(crate) fn negative(self) -> Self {
        let n = self.word();
        if n.decimal && n.top == 0 {
            return Self::NONE;
        }
        Self::new(Word { top: -n.top, ..n })
    }

    pub(crate) fn floor(self) -> i64 {
        let n = self.word();
        n.top.div_euclid(n.bottom)
    }

    pub(crate) fn compare(self, other: Self) -> Ordering {
        let (a, b) = (self.word(), other.word());
        if a.bottom == b.bottom {
            return a.top.cmp(&b.top);
        }
        let across = |x: Word, y: Word| i128::from(x.top) * i128::from(y.bottom);
        across(a, b).cmp(&across(b, a))
    }

    /// What `apply` gives, with less work where all parts fit 64 bits.
    #[inline]
    pub(crate) fn apply(op: &Op, a: Self, b: Self) -> Self {
        let (x, y) = (a.word(), b.word());
        Self::short(op, x, y).unwrap_or_else(|| match apply(op, x, y) {
            Some(Answer::Number(n)) => Self::new(n),
            _ => Self::NONE,
        })
    }

    #[inline]
    fn short(op: &Op, a: Word, b: Word) -> Option<Self> {
        let (p, q, r, s) = (a.top, a.bottom, b.top, b.bottom);
        let (top, bottom) = match op {
            // The numerators have at most 57 bits.
            Op::Add if q == s => (p + r, q),
            Op::Sub if q == s => (p - r, q),
            Op::Add => (
                p.checked_mul(s)?.checked_add(r.checked_mul(q)?)?,
                q.checked_mul(s)?,
            ),
            Op::Sub => (
                p.checked_mul(s)?.checked_sub(r.checked_mul(q)?)?,
                q.checked_mul(s)?,
            ),
            Op::Mul => (p.checked_mul(r)?, q.checked_mul(s)?),
            Op::Div if r > 0 => (p.checked_mul(s)?, q.checked_mul(r)?),
            Op::Div if r < 0 => (p.checked_mul(s)?.checked_neg()?, q.checked_mul(-r)?),
            _ => return None,
        };
        if top == 0 {
            // Its sign can matter.
            return None;
        }
        let by = shared(top.unsigned_abs(), bottom as u64) as i64;
        Some(Self::new(Word {
            top: top / by,
            bottom: bottom / by,
            decimal: a.decimal || b.decimal,
        }))
    }
}

/// The largest common divisor of two numbers that are not zero. Shifts take
/// far less time than divisions.
fn shared(mut a: u64, mut b: u64) -> u64 {
    if a == 1 || b == 1 {
        return 1;
    }
    let twos = (a | b).trailing_zeros();
    a >>= a.trailing_zeros();
    while b != 0 {
        b >>= b.trailing_zeros();
        (a, b) = (a.min(b), a.abs_diff(b));
    }
    a << twos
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
/// zero with a sign.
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
    // A sum of zero has no sign, since no operand is a zero with one.
    let signed = matches!(op, Op::Mul | Op::Div) && (p < 0) != (r < 0);
    if decimal && top == 0 && signed {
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
                    let (m, n) = (Packed::read(a), Packed::read(b));
                    if m == Packed::NONE || n == Packed::NONE {
                        continue;
                    }
                    let packed = match expected {
                        Atom::Bool(yes) => {
                            let order = m.compare(n);
                            let same = match op {
                                Op::Eq => order.is_eq(),
                                Op::Lt => order.is_lt(),
                                Op::Le => order.is_le(),
                                _ => continue,
                            };
                            assert_eq!(same, yes, "{a} {} {b}", op.label());
                            continue;
                        }
                        known => Packed::read(&known),
                    };
                    assert_eq!(Packed::apply(op, m, n), packed, "{a} {} {b}", op.label());
                }
            }
        }
        for a in &atoms {
            let n = Packed::read(a);
            if n == Packed::NONE {
                continue;
            }
            assert_eq!(n.word().atom(), *a);
            let expected = Packed::read(&compute(&Op::Neg, &[a], None).unwrap());
            assert_eq!(n.negative(), expected, "-{a}");
            let (Atom::Num(known) | Atom::Decimal(known, _)) = a else {
                continue;
            };
            let floor = known.floor();
            assert_eq!(floor, Number::from_integer(n.floor().into()), "{a}");
        }
        assert!(answered > 300_000, "{answered} answers");
    }
}
