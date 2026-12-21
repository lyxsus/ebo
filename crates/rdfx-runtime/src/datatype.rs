//! Lexical checks shared by type obligations and sh:datatype. Never rewrite
//! the lexical form used for graph identity or cardinality.
use crate::Ground;
use oxrdf::{
    Literal,
    vocab::{rdf, xsd},
};

pub(crate) fn literal(value: &Ground) -> Option<Literal> {
    value
        .text()
        .starts_with('"')
        .then(|| value.text().parse().ok())
        .flatten()
}

pub(crate) fn supported(datatype: &str) -> bool {
    [
        xsd::STRING,
        xsd::BOOLEAN,
        xsd::INTEGER,
        xsd::DECIMAL,
        xsd::FLOAT,
        xsd::DOUBLE,
        xsd::INT,
        xsd::LONG,
        xsd::SHORT,
        xsd::BYTE,
        xsd::UNSIGNED_INT,
        xsd::UNSIGNED_LONG,
        xsd::UNSIGNED_SHORT,
        xsd::UNSIGNED_BYTE,
        xsd::POSITIVE_INTEGER,
        xsd::NEGATIVE_INTEGER,
        xsd::NON_NEGATIVE_INTEGER,
        xsd::NON_POSITIVE_INTEGER,
        rdf::LANG_STRING,
        rdf::DIR_LANG_STRING,
    ]
    .iter()
    .any(|d| d.as_str() == datatype)
}

fn unsigned(s: &str) -> &str {
    s.strip_prefix(['+', '-']).unwrap_or(s)
}
fn digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}
fn decimal(s: &str) -> bool {
    let s = unsigned(s);
    let Some((l, r)) = s.split_once('.') else {
        return digits(s);
    };
    (!l.is_empty() || !r.is_empty()) && l.bytes().chain(r.bytes()).all(|b| b.is_ascii_digit())
}

pub(crate) fn accepts(value: &Ground, datatype: &str) -> bool {
    let Some(lit) = literal(value) else {
        return false;
    };
    if lit.datatype().as_str() != datatype {
        return false;
    }
    let s = lit.value();
    match lit.datatype() {
        xsd::STRING | rdf::LANG_STRING | rdf::DIR_LANG_STRING => true,
        xsd::BOOLEAN => matches!(s, "true" | "false" | "1" | "0"),
        xsd::DECIMAL => decimal(s),
        xsd::DOUBLE | xsd::FLOAT => {
            matches!(s, "INF" | "-INF" | "NaN")
                || s.split_once(['e', 'E'])
                    .map_or_else(|| decimal(s), |(m, e)| decimal(m) && digits(unsigned(e)))
        }
        dt if digits(unsigned(s)) => {
            let zero = unsigned(s).bytes().all(|b| b == b'0');
            let neg = s.starts_with('-') && !zero;
            let natural = if zero { "0" } else { s };
            match dt {
                xsd::INTEGER => true,
                xsd::INT => s.parse::<i32>().is_ok(),
                xsd::LONG => s.parse::<i64>().is_ok(),
                xsd::SHORT => s.parse::<i16>().is_ok(),
                xsd::BYTE => s.parse::<i8>().is_ok(),
                xsd::UNSIGNED_INT => natural.parse::<u32>().is_ok(),
                xsd::UNSIGNED_LONG => natural.parse::<u64>().is_ok(),
                xsd::UNSIGNED_SHORT => natural.parse::<u16>().is_ok(),
                xsd::UNSIGNED_BYTE => natural.parse::<u8>().is_ok(),
                xsd::NON_NEGATIVE_INTEGER => !neg,
                xsd::NON_POSITIVE_INTEGER => neg || zero,
                xsd::NEGATIVE_INTEGER => neg,
                xsd::POSITIVE_INTEGER => !neg && !zero,
                _ => false,
            }
        }
        _ => false,
    }
}
