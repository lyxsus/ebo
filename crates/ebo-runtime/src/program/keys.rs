//! Keys of maps. Two keys are the same if they are the same RDF term, and they
//! have the order of `Ground`, which compares the spellings of the terms. Most
//! keys are numbers or text, which need no spelling for that.
use super::{Value, ordered::stable, text::Text};
use crate::Ground;
use std::{cmp::Ordering, rc::Rc};

#[derive(Clone)]
pub(super) enum Key {
    Integer(Whole),
    /// Text that stands in its spelling as it is.
    Text(Text),
    /// Any other term, with the value that it came from. It can also be a number
    /// or text in the same spelling.
    Term(Rc<(Ground, Value)>),
}

/// A whole number, with what decides its place.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Whole {
    /// A minus sign comes before all digits.
    positive: bool,
    /// The digits from the left, with zeros up to `DIGITS`.
    digits: u64,
    /// The quotation mark after the number comes before all digits too, so of
    /// two numbers that start in the same way the shorter one is first.
    count: u8,
}

/// The digits of the longest `i64`.
const DIGITS: u32 = 19;

impl Whole {
    fn new(n: i64) -> Self {
        let size = n.unsigned_abs();
        let count = size.checked_ilog10().unwrap_or(0) + 1;
        Self {
            positive: n >= 0,
            digits: size * 10_u64.pow(DIGITS - count),
            count: count as u8,
        }
    }

    fn number(self) -> i64 {
        let size = self.digits / 10_u64.pow(DIGITS - u32::from(self.count));
        match self.positive {
            true => size as i64,
            false => (size as i64).wrapping_neg(),
        }
    }
}

impl Key {
    pub fn new(v: &Value) -> Result<Self, String> {
        match v {
            Value::Integer(n) => return Ok(Self::Integer(Whole::new(*n))),
            Value::String(s) if as_it_is(s) => return Ok(Self::Text(s.clone())),
            _ => {}
        }
        let term = v.as_ground().ok_or("expected an RDF scalar key")?;
        stable(&term)?;
        Ok(Self::Term(Rc::new((term, v.clone()))))
    }

    /// The value that it came from.
    pub fn value(&self) -> Value {
        match self {
            Self::Integer(n) => Value::Integer(n.number()),
            Self::Text(s) => Value::String(s.clone()),
            Self::Term(term) => term.1.clone(),
        }
    }

    fn term(&self) -> Ground {
        match self {
            Self::Term(term) => term.0.clone(),
            _ => (self.value().as_ground()).expect("a number or text is a term"),
        }
    }
}

/// Whether the spelling of text is the text between quotation marks.
fn as_it_is(text: &str) -> bool {
    (text.bytes()).all(|b| b >= b' ' && b != 0x7F && b != 0xEF && b != b'"' && b != b'\\')
}

impl Ord for Key {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self, other) {
            (Self::Integer(a), Self::Integer(b)) => a.cmp(b),
            (Self::Text(a), Self::Text(b)) => {
                let (a, b) = (a.as_bytes(), b.as_bytes());
                let both = a.len().min(b.len());
                // A quotation mark follows the text.
                let next = |s: &[u8]| s.get(both).copied().unwrap_or(b'"');
                (a[..both].cmp(&b[..both])).then_with(|| next(a).cmp(&next(b)))
            }
            (Self::Term(a), Self::Term(b)) => a.0.cmp(&b.0),
            (a, b) => a.term().cmp(&b.term()),
        }
    }
}
impl PartialOrd for Key {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl PartialEq for Key {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}
impl Eq for Key {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::exact::Atom;

    #[test]
    fn keys_have_the_order_of_their_terms() {
        let mut values = vec![Value::Bool(true), Value::Bool(false)];
        let mut n = 1_i64;
        for _ in 0..19 {
            for near in [n - 1, n, n + 1, 2 * (n / 2), 12 * (n / 10)] {
                values.extend([near, -near].map(Value::Integer));
            }
            n = n.wrapping_mul(10);
        }
        values.extend([i64::MIN, i64::MAX, i64::MIN + 1].map(Value::Integer));
        let texts = [
            "", " ", "!", "\"", "#", "a", "a ", "a b", "a!", "a\"", "a#", "ab", "a\\", "a\n",
            "a\t", "aé", "é", "\u{FFFF}", "\u{7F}", "1", "10", "-1", "日本", "~", "a~",
        ];
        values.extend(texts.map(|s| Value::String(s.into())));
        let literals = [
            "\"10\"^^<http://www.w3.org/2001/XMLSchema#integer>",
            "\"010\"^^<http://www.w3.org/2001/XMLSchema#integer>",
            "\"a\"",
            "\"a\"@en",
            "\"a b\"@en",
        ];
        values.extend(literals.map(|s| Value::Term(Ground::Other(s.into()))));
        for iri in ["urn:a", "urn:b"] {
            values.push(Value::Iri(ebo_core::Iri::new(
                oxrdf::NamedNode::new_unchecked(iri),
            )));
        }
        for a in &values {
            for b in &values {
                let (x, y) = (Key::new(a).unwrap(), Key::new(b).unwrap());
                let (p, q) = (a.as_ground().unwrap(), b.as_ground().unwrap());
                assert_eq!(x.term(), p);
                assert_eq!(x.value().as_ground().unwrap(), p);
                assert_eq!(x.cmp(&y), p.cmp(&q), "{p:?} {q:?}");
            }
        }
    }

    #[test]
    fn unstable_and_other_values_are_no_keys() {
        let blank = Value::Term(Ground::Other("_:a".into()));
        assert!(Key::new(&blank).is_err());
        assert!(Key::new(&Value::Null).is_err());
        let half = Atom::Num(num_rational::BigRational::new(1.into(), 2.into()));
        assert!(Key::new(&Value::Exact(Box::new(half))).is_err());
    }
}
