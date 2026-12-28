//! JSON text with exact numbers. `serde_json` checks the syntax first, so the
//! reader below only has to find where each token ends.
use super::{Fields, Value};
use crate::exact::{Atom, Number, parse_number};
use num_bigint::BigInt;
use num_integer::Integer;
use num_traits::{One, Signed, Zero};
use serde::de::IgnoredAny;
use std::collections::BTreeMap;

type Result<T> = std::result::Result<T, String>;
/// The nesting that `serde_json` accepts by default.
const DEPTH: usize = 128;

pub(super) fn parse(text: &str) -> Result<Value> {
    serde_json::from_str::<IgnoredAny>(text).map_err(|e| e.to_string())?;
    Reader { text, at: 0 }.value(DEPTH)
}

struct Reader<'a> {
    text: &'a str,
    at: usize,
}

impl Reader<'_> {
    /// The next byte that is not white space. Checked syntax always has one.
    fn peek(&mut self) -> u8 {
        let bytes = self.text.as_bytes();
        while bytes[self.at].is_ascii_whitespace() {
            self.at += 1;
        }
        bytes[self.at]
    }

    /// Steps over a comma or closes the current list or object.
    fn more(&mut self, close: u8) -> bool {
        let next = self.peek();
        if next == close || next == b',' {
            self.at += 1;
        }
        next != close
    }

    fn string(&mut self) -> Result<String> {
        self.peek();
        let bytes = self.text.as_bytes();
        let start = self.at;
        self.at += 1;
        while bytes[self.at] != b'"' {
            self.at += if bytes[self.at] == b'\\' { 2 } else { 1 };
        }
        self.at += 1;
        serde_json::from_str(&self.text[start..self.at]).map_err(|e| e.to_string())
    }

    fn value(&mut self, depth: usize) -> Result<Value> {
        let depth = depth.checked_sub(1).ok_or("JSON is nested too deeply")?;
        Ok(match self.peek() {
            b'"' => Value::String(self.string()?.into()),
            b'[' => {
                self.at += 1;
                let mut items = vec![];
                while self.more(b']') {
                    items.push(self.value(depth)?);
                }
                Value::List(items.into())
            }
            b'{' => {
                self.at += 1;
                let mut fields = Fields::default();
                while self.more(b'}') {
                    let name = self.string()?;
                    self.peek();
                    self.at += 1;
                    let value = self.value(depth)?;
                    if fields.contains_key(&name) {
                        return Err(format!("JSON object repeats the key {name:?}"));
                    }
                    fields.insert(name, value);
                }
                Value::Record(fields)
            }
            _ => {
                let rest = &self.text[self.at..];
                let token = rest
                    .find(|c: char| c.is_ascii_whitespace() || matches!(c, ',' | ']' | '}'))
                    .map_or(rest, |end| &rest[..end]);
                self.at += token.len();
                match token {
                    "null" => Value::Null,
                    "true" => Value::Bool(true),
                    "false" => Value::Bool(false),
                    _ => number(token)?,
                }
            }
        })
    }
}

fn number(token: &str) -> Result<Value> {
    Ok(match parse_number(token).map_err(|e| e.to_string())? {
        Atom::Decimal(n, _) => {
            let negative_zero = n.is_zero() && token.starts_with('-');
            Value::Exact(Box::new(Atom::Decimal(n, negative_zero)))
        }
        whole => Value::from_atom(whole),
    })
}

/// The JSON Schema name for a value. A decimal such as 2.0 is an integer there.
pub(super) fn kind(value: &Value) -> Result<&'static str> {
    Ok(match value {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Integer(_) => "integer",
        Value::Exact(atom) if matches!(&**atom, Atom::Num(n) | Atom::Decimal(n, _) if n.is_integer()) => {
            "integer"
        }
        Value::Exact(atom) if matches!(**atom, Atom::Num(_) | Atom::Decimal(..)) => "number",
        Value::String(_) => "string",
        Value::List(_) => "array",
        Value::Record(_) => "object",
        _ => return Err(format!("{} has no JSON form", value.kind())),
    })
}

/// A number for a host that stores JSON numbers in 64 bits. The host prints
/// the shortest text for those bits, so check that this text is still exact.
pub(super) fn portable(value: &Value) -> Result<serde_json::Value> {
    let exact = serialize(value)?;
    let number: serde_json::Value = serde_json::from_str(&exact).map_err(|e| e.to_string())?;
    if serialize(&parse(&number.to_string())?)? != exact {
        return Err(format!(
            "{exact} needs more digits than a 64-bit JSON number keeps. Return its text"
        ));
    }
    Ok(number)
}

pub(super) fn serialize(value: &Value) -> Result<String> {
    let mut out = String::new();
    write(value, &mut out)?;
    Ok(out)
}

fn quote(text: &str, out: &mut String) {
    // Most record keys and identifiers need no JSON escapes. Write those
    // directly and keep serde_json as the authority for escaped strings.
    if text.bytes().any(|b| b < 32 || b == b'"' || b == b'\\') {
        out.push_str(&serde_json::to_string(text).expect("string serialization"));
    } else {
        out.push('"');
        out.push_str(text);
        out.push('"');
    }
}

fn write(value: &Value, out: &mut String) -> Result<()> {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Integer(n) => out.push_str(&n.to_string()),
        Value::Exact(atom)
            if let Atom::Num(n) = &**atom
                && n.is_integer() =>
        {
            out.push_str(&n.to_string())
        }
        Value::Exact(atom) if let Atom::Num(n) = &**atom => out.push_str(&digits(n)?),
        Value::Exact(atom) if let Atom::Decimal(n, negative_zero) = &**atom => {
            if *negative_zero && n.is_zero() {
                out.push('-');
            }
            out.push_str(&digits(n)?);
        }
        Value::String(s) => quote(s, out),
        Value::List(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write(item, out)?;
            }
            out.push(']');
        }
        Value::Record(fields) => {
            // Sorted names give equal records equal text.
            let fields: BTreeMap<_, _> = fields.iter().collect();
            out.push('{');
            for (i, (name, item)) in fields.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                quote(name, out);
                out.push(':');
                write(item, out)?;
            }
            out.push('}');
        }
        _ => return Err(format!("{} has no JSON form", value.kind())),
    }
    Ok(())
}

/// All the digits of a number, with at least one after the point so that it
/// reads back as a decimal.
fn digits(n: &Number) -> Result<String> {
    let mut rest = n.denom().clone();
    let mut places = [0usize; 2];
    for (count, factor) in places.iter_mut().zip([2, 5]) {
        let factor = BigInt::from(factor);
        while rest.is_multiple_of(&factor) {
            rest /= &factor;
            *count += 1;
        }
    }
    if !rest.is_one() {
        return Err(format!("{n} has no finite decimal form for JSON"));
    }
    let places = places[0].max(places[1]).max(1);
    let scaled = n.numer().abs() * BigInt::from(10).pow(places as u32) / n.denom();
    let text = format!("{scaled:0>width$}", width = places + 1);
    let (whole, part) = text.split_at(text.len() - places);
    let sign = if n.is_negative() { "-" } else { "" };
    Ok(format!("{sign}{whole}.{part}"))
}

#[cfg(test)]
mod quote_tests {
    #[test]
    fn exact_escaping_when_appending() {
        for text in ["", "urn:test:abc", "λ東京", "\u{2028}", "x\ny", "\\", "\""] {
            let mut out = String::from("[");
            super::quote(text, &mut out);
            assert_eq!(out, format!("[{}", serde_json::to_string(text).unwrap()));
        }
        for byte in 0..=127u8 {
            let s = char::from(byte).to_string();
            let mut out = String::new();
            super::quote(&s, &mut out);
            assert_eq!(out, serde_json::to_string(&s).unwrap());
        }
    }
}
