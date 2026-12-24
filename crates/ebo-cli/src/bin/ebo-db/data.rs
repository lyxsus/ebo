//! Terms and their identifiers, and the store as the Ebo program sees it.
//! The indexes themselves are built by `integration/database/store.ebo`.
use crate::R;
use ebo_binary::Tensor;
use ebo_runtime::program::{Packed, Store, Stores, Value, date, moment};
use oxrdf::{BlankNode, Literal, NamedNode, Term, vocab::xsd};
use std::{borrow::Cow, collections::BTreeMap, sync::Arc};

/// Separates the fields of a term's key. IRIs and language tags never hold it.
const MARK: char = '\u{1}';
/// Separates the three keys inside the key of a triple term. Only the last of
/// them can itself be a triple term or a literal, so it may hold it too.
const PART: char = '\u{2}';
/// The kind code of a triple term.
const QUOTED: u8 = 13;
/// These match the names in store.ebo, which describes them.
const INLINE: i64 = 16 << 56;
const INTEGER: i64 = INLINE + (1 << 55);
const TRUTH: i64 = 17 << 56;
const DAYS: i64 = 18 << 56;
const DAY: i64 = DAYS + (1 << 55);
const MOMENTS: i64 = 19 << 56;
const MOMENT: i64 = MOMENTS + (1 << 55);
const EXTRA: i64 = 1 << 62;
const WIDEST: i64 = 1_000_000_000_000;
pub const NONE: i64 = -1;
/// Milliseconds.
const DAY_LENGTH: i64 = 86_400_000;

/// The text that stands for a term in the dictionary. Keys sort by kind, then
/// by the text people read, so plain strings are in codepoint order.
pub fn key(term: &Term) -> R<String> {
    Ok(match term {
        Term::BlankNode(b) => format!("B{MARK}{}", b.as_str()),
        Term::NamedNode(n) => format!("I{MARK}{}", n.as_str()),
        Term::Literal(l) => {
            if let Some(tag) = l.language() {
                let direction = l.direction().map(|d| format!("--{d}")).unwrap_or_default();
                format!("L{MARK}{}{MARK}{tag}{direction}", l.value())
            } else if l.datatype() == xsd::STRING {
                format!("S{MARK}{}", l.value())
            } else {
                format!("T{MARK}{}{MARK}{}", l.datatype().as_str(), l.value())
            }
        }
        Term::Triple(t) => {
            let s = key(&t.subject.clone().into())?;
            let p = key(&t.predicate.clone().into())?;
            format!("Q{MARK}{s}{PART}{p}{PART}{}", key(&t.object)?)
        }
    })
}
/// The keys of the subject, predicate and object, if this is a triple term.
pub fn parts(key: &str) -> Option<[&str; 3]> {
    let mut parts = key.strip_prefix("Q\u{1}")?.splitn(3, PART);
    Some([parts.next()?, parts.next()?, parts.next()?])
}
/// The identifier of a value in its usual spelling, which needs no text.
pub fn inline(term: &Term) -> Option<i64> {
    let Term::Literal(l) = term else { return None };
    inline_text(l.datatype().as_str(), l.value())
}
fn inline_text(datatype: &str, text: &str) -> Option<i64> {
    // A year from 0001 to 9999.
    let dated = || {
        let year = text.get(..5)?.strip_suffix('-')?;
        (year.bytes().all(|b| b.is_ascii_digit()) && year != "0000").then_some(())
    };
    let id = if datatype == xsd::INTEGER.as_str() {
        if text.len() > 13 {
            return None;
        }
        let n: i64 = text.parse().ok().filter(|n: &i64| n.abs() < WIDEST)?;
        INTEGER + n
    } else if datatype == xsd::BOOLEAN.as_str() {
        TRUTH + i64::from(text == "true")
    } else if datatype == xsd::DATE.as_str() {
        dated()?;
        let (ms, zoned) = milliseconds(text)?;
        if zoned {
            return None;
        }
        DAY + ms as i64 / DAY_LENGTH
    } else if datatype == xsd::DATE_TIME.as_str() && text.ends_with('Z') {
        dated()?;
        let (ms, _) = milliseconds(text)?;
        if ms.fract() != 0.0 {
            return None;
        }
        MOMENT + ms as i64
    } else {
        return None;
    };
    // Whatever does not read back the same keeps its text.
    (value_text(id).1 == text).then_some(id)
}
/// The datatype and spelling of a value that is its own identifier.
fn value_text(id: i64) -> (oxrdf::NamedNodeRef<'static>, String) {
    if id < TRUTH {
        (xsd::INTEGER, (id - INTEGER).to_string())
    } else if id < DAYS {
        (xsd::BOOLEAN, (id > TRUTH).to_string())
    } else if id < MOMENTS {
        (xsd::DATE, date(id - DAY))
    } else {
        (xsd::DATE_TIME, moment(id - MOMENT))
    }
}
/// The same for a key, as older files store such values.
pub fn inline_key(key: &str) -> Option<i64> {
    let (datatype, text) = key.strip_prefix("T\u{1}")?.split_once(MARK)?;
    inline_text(datatype, text)
}
pub fn whole(n: i64) -> i64 {
    INTEGER + n
}
/// Whether an identifier is a row of the dictionary.
pub fn stored(id: i64) -> bool {
    (0..INLINE).contains(&id)
}
fn unkey(key: &str) -> Term {
    let (kind, rest) = key.split_at(1);
    let rest = &rest[1..];
    if let Some([s, p, o]) = parts(key) {
        let subject = match unkey(s) {
            Term::BlankNode(b) => b.into(),
            Term::NamedNode(n) => n.into(),
            _ => oxrdf::NamedOrBlankNode::from(NamedNode::new_unchecked("")),
        };
        let predicate = NamedNode::new_unchecked(&p[2..]);
        return oxrdf::Triple::new(subject, predicate, unkey(o)).into();
    }
    match kind {
        "B" => BlankNode::new_unchecked(rest).into(),
        "I" => NamedNode::new_unchecked(rest).into(),
        "S" => Literal::new_simple_literal(rest).into(),
        "L" => {
            let (text, tag) = rest.rsplit_once(MARK).unwrap_or((rest, "und"));
            match tag.split_once("--") {
                Some((tag, direction)) => {
                    let direction = if direction == "rtl" {
                        oxrdf::BaseDirection::Rtl
                    } else {
                        oxrdf::BaseDirection::Ltr
                    };
                    Literal::new_directional_language_tagged_literal_unchecked(text, tag, direction)
                }
                None => Literal::new_language_tagged_literal_unchecked(text, tag),
            }
            .into()
        }
        _ => {
            let (datatype, text) = rest.split_once(MARK).unwrap_or((rest, ""));
            Literal::new_typed_literal(text, NamedNode::new_unchecked(datatype)).into()
        }
    }
}

/// Milliseconds since 1970 and whether a zone was given.
fn milliseconds(text: &str) -> Option<(f64, bool)> {
    let (year_end, _) = text.char_indices().skip(1).find(|(_, c)| *c == '-')?;
    let year: i64 = text[..year_end].parse().ok()?;
    let rest = &text[year_end + 1..];
    let (month, rest) = rest.split_once('-')?;
    let day = rest.get(..2)?;
    let mut rest = &rest[2..];
    let (month, day): (i64, i64) = (month.parse().ok()?, day.parse().ok()?);
    let mut time = 0.0f64;
    if let Some(clock) = rest.strip_prefix('T') {
        let end = clock.find(['Z', '+', '-']).unwrap_or(clock.len());
        let mut parts = clock[..end].split(':');
        let mut minutes = || parts.next()?.parse::<i64>().ok();
        let whole = minutes()? * 60 + minutes()?;
        // Shift the point in the text, so that the parser rounds once.
        time = whole as f64 * 60_000.0 + format!("{}e3", parts.next()?).parse::<f64>().ok()?;
        rest = &clock[end..];
    }
    let zoned = !rest.is_empty();
    if zoned && rest != "Z" {
        let (h, m) = rest.get(1..)?.split_once(':')?;
        let shift = h.parse::<f64>().ok()? * 3_600_000.0 + m.parse::<f64>().ok()? * 60_000.0;
        time -= if rest.starts_with('-') { -shift } else { shift };
    }
    Some((
        days(year, month, day) as f64 * DAY_LENGTH as f64 + time,
        zoned,
    ))
}
/// Days since 1970-01-01, counted in years that start in March.
fn days(year: i64, month: i64, day: i64) -> i64 {
    let y = if month < 3 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let of_era = y - era * 400;
    let of_year = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + day - 1;
    era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468
}

/// The kind code of a term and its value as a number. The codes are named in
/// store.ebo. A number that Float64 would round is left to exact arithmetic.
fn describe(key: &str) -> (u8, f64) {
    const OTHER: (u8, f64) = (12, f64::NAN);
    let rest = &key[2..];
    let kind = match &key[..1] {
        "B" => 0,
        "I" => 1,
        "L" => 2,
        "S" => 3,
        "Q" => return (QUOTED, f64::NAN),
        _ => 12,
    };
    if kind < 12 {
        return (kind, f64::NAN);
    }
    let Some((datatype, text)) = rest.split_once(MARK) else {
        return OTHER;
    };
    let Some(name) = datatype.strip_prefix("http://www.w3.org/2001/XMLSchema#") else {
        return OTHER;
    };
    let numeric = |extra: &[char]| {
        !text.is_empty()
            && text
                .chars()
                .all(|c| c.is_ascii_digit() || matches!(c, '+' | '-') || extra.contains(&c))
    };
    let digits = text.chars().filter(char::is_ascii_digit).count();
    let found = match name {
        "boolean" => match text {
            "true" | "1" => Some((4, 1.0)),
            "false" | "0" => Some((4, 0.0)),
            _ => None,
        },
        "integer" | "long" | "int" | "short" | "byte" | "nonNegativeInteger"
        | "positiveInteger" | "nonPositiveInteger" | "negativeInteger" | "unsignedLong"
        | "unsignedInt" | "unsignedShort" | "unsignedByte"
            if digits <= 15 && numeric(&[]) =>
        {
            text.parse().ok().map(|n| (5, n))
        }
        "decimal" if digits <= 15 && numeric(&['.']) => text.parse().ok().map(|n| (6, n)),
        "double" if numeric(&['.', 'e', 'E']) => text.parse().ok().map(|n| (7, n)),
        "float" if numeric(&['.', 'e', 'E']) => text.parse::<f32>().ok().map(|n| (8, f64::from(n))),
        "dateTime" => milliseconds(text).map(|(n, zoned)| (if zoned { 9 } else { 10 }, n)),
        // Two dates compare only when both or neither name a zone.
        "date" => milliseconds(text).and_then(|(n, zoned)| (!zoned).then_some((11, n))),
        _ => None,
    };
    found.filter(|(_, n)| n.is_finite()).unwrap_or(OTHER)
}

pub fn ints(cells: impl IntoIterator<Item = i64>) -> R<Tensor> {
    let cells: Vec<[u8; 8]> = cells.into_iter().map(i64::to_le_bytes).collect();
    let n = cells.len();
    Ok(Tensor::new(
        "Int64".parse()?,
        vec![n],
        cells.into_flattened().into(),
    )?)
}
pub fn cells(t: &Tensor) -> Vec<i64> {
    let bytes = t.bytes();
    let (cells, _) = bytes.as_slice().as_chunks();
    cells.iter().map(|c| i64::from_le_bytes(*c)).collect()
}

/// A value made of columns that threads can share and files can hold.
#[derive(Clone)]
pub enum Tree {
    Number(i64),
    Flag(bool),
    Cells(Tensor),
    List(Vec<Tree>),
    Record(BTreeMap<String, Tree>),
}
impl Tree {
    pub fn record<const N: usize>(fields: [(&str, Tree); N]) -> Self {
        Self::Record(fields.into_iter().map(|(k, v)| (k.to_owned(), v)).collect())
    }
    pub fn of(value: &Value) -> R<Self> {
        Ok(match value {
            Value::Integer(n) => Self::Number(*n),
            Value::Bool(b) => Self::Flag(*b),
            Value::Dense(t) => Self::Cells(*t.clone()),
            Value::List(xs) => Self::List(xs.iter().map(Self::of).collect::<R<_>>()?),
            Value::Record(r) => Self::Record(
                r.iter()
                    .map(|(k, v)| Ok((k.to_string(), Self::of(v)?)))
                    .collect::<R<_>>()?,
            ),
            _ => return Err("expected columns".into()),
        })
    }
    pub fn value(&self) -> Value {
        match self {
            Self::Number(n) => Value::Integer(*n),
            Self::Flag(b) => Value::Bool(*b),
            Self::Cells(t) => Value::Dense(Box::new(t.clone())),
            Self::List(xs) => Value::List(xs.iter().map(Self::value).collect()),
            Self::Record(r) => {
                Value::Record(r.iter().map(|(k, v)| (k.clone(), v.value())).collect())
            }
        }
    }
    pub fn get(&self, name: &str) -> R<&Self> {
        match self {
            Self::Record(r) => r.get(name),
            _ => None,
        }
        .ok_or_else(|| format!("a part of the store lacks {name}").into())
    }
    fn number(&self) -> R<usize> {
        match self {
            Self::Number(n) => Ok(usize::try_from(*n)?),
            _ => Err("expected a number".into()),
        }
    }
    fn list(&self) -> R<&[Self]> {
        match self {
            Self::List(xs) => Ok(xs),
            _ => Err("expected a list".into()),
        }
    }
    /// Split into named tensors and a description that says where each goes.
    pub fn split(&self, path: &str, out: &mut BTreeMap<String, Tensor>) -> serde_json::Value {
        let inner = |k: &str| {
            if path.is_empty() {
                k.to_owned()
            } else {
                format!("{path}/{k}")
            }
        };
        match self {
            Self::Number(n) => (*n).into(),
            Self::Flag(b) => (*b).into(),
            Self::Cells(t) => {
                out.insert(path.to_owned(), t.clone());
                path.into()
            }
            Self::List(xs) => xs
                .iter()
                .enumerate()
                .map(|(i, x)| x.split(&inner(&i.to_string()), out))
                .collect(),
            Self::Record(r) => serde_json::Value::Object(
                r.iter()
                    .map(|(k, x)| (k.clone(), x.split(&inner(k), out)))
                    .collect(),
            ),
        }
    }
    pub fn join(shape: &serde_json::Value, tensors: &BTreeMap<String, Tensor>) -> R<Self> {
        use serde_json::Value as Json;
        Ok(match shape {
            Json::Number(n) => Self::Number(n.as_i64().ok_or("expected a whole number")?),
            Json::Bool(b) => Self::Flag(*b),
            Json::String(name) => {
                Self::Cells(tensors.get(name).ok_or("a column is missing")?.clone())
            }
            Json::Array(xs) => Self::List(
                xs.iter()
                    .map(|x| Self::join(x, tensors))
                    .collect::<R<_>>()?,
            ),
            Json::Object(r) => Self::Record(
                r.iter()
                    .map(|(k, x)| Ok((k.clone(), Self::join(x, tensors)?)))
                    .collect::<R<_>>()?,
            ),
            Json::Null => return Err("a part of the store is damaged".into()),
        })
    }
    fn bytes(&self) -> usize {
        match self {
            Self::Cells(t) => t.byte_len(),
            Self::List(xs) => xs.iter().map(Self::bytes).sum(),
            Self::Record(r) => r.values().map(Self::bytes).sum(),
            _ => 0,
        }
    }
}

/// A term file or a layer. It never changes.
#[derive(Clone)]
pub struct Part {
    pub tree: Arc<Tree>,
    /// Its terms, or the quads that it adds and removes.
    pub size: usize,
    /// The file that holds it. Without one it is still in the log.
    pub file: Option<Arc<str>>,
}
impl Part {
    pub fn terms(mut tree: Tree, file: Option<Arc<str>>) -> R<Self> {
        // Files written before there were triple terms have none.
        if let Tree::Record(fields) = &mut tree
            && !fields.contains_key("quoted")
        {
            let none = || ints([]).map(Tree::Cells);
            let columns = (0..4).map(|_| none()).collect::<R<_>>()?;
            fields.insert("quoted".to_owned(), Tree::List(columns));
        }
        let Tree::Cells(classes) = tree.get("classes")? else {
            return Err("a term file has no classes".into());
        };
        Ok(Self {
            size: classes.len(),
            tree: Arc::new(tree),
            file,
        })
    }
    pub fn layer(mut tree: Tree, file: Option<Arc<str>>) -> R<Self> {
        // Layers written before there were two layouts keep the graph last.
        if let Tree::Record(sides) = &mut tree {
            for side in sides.values_mut() {
                if let Tree::Record(fields) = side
                    && !fields.contains_key("few")
                {
                    fields.insert("few".to_owned(), Tree::Flag(false));
                    fields.insert("graphs".to_owned(), Tree::Cells(ints([])?));
                }
            }
        }
        let side = |name: &str| tree.get(name)?.get("size")?.number();
        Ok(Self {
            size: side("added")? + side("removed")?,
            tree: Arc::new(tree),
            file,
        })
    }
    pub fn is_empty(&self) -> bool {
        self.size == 0
    }
    /// The quads that a layer adds, as four columns.
    pub fn added(&self) -> R<Vec<Vec<i64>>> {
        self.side("added")
    }
    /// The quads that a layer removes, as four columns.
    pub fn removed(&self) -> R<Vec<Vec<i64>>> {
        self.side("removed")
    }
    fn side(&self, name: &str) -> R<Vec<Vec<i64>>> {
        let side = self.tree.get(name)?;
        let size = side.get("size")?.number()?;
        let read = |c: &Tree| -> R<Vec<i64>> {
            let cells = Packed::read(&c.value())?.span(0, size)?;
            Ok(cells.into_iter().map(i64::from_le_bytes).collect())
        };
        if let Tree::Flag(true) = side.get("few")? {
            let order = side.get("gspo")?.list()?;
            return [1, 2, 3, 0].iter().map(|k| read(&order[*k])).collect();
        }
        side.get("spo")?.list()?.iter().map(read).collect()
    }
}

/// The store: term files that continue each other's rows, and two stacks of
/// layers from the oldest to the newest, one of stated quads and one of those
/// that follow from them. Threads share it.
#[derive(Clone)]
pub struct Data {
    pub terms: Vec<Part>,
    pub layers: Vec<Part>,
    pub derived: Vec<Part>,
    /// Derived quads that only the rules see.
    pub helpers: Vec<Part>,
    pub texts: Arc<Stores>,
}
impl Data {
    pub fn new(
        terms: Vec<Part>,
        layers: Vec<Part>,
        derived: Vec<Part>,
        helpers: Vec<Part>,
    ) -> R<Self> {
        let read = |part: &Part| -> R<Store> {
            let texts = part.tree.get("texts")?;
            Ok(Store::read(|name| match texts.get(name) {
                Ok(Tree::Cells(t)) => Some(t.clone()),
                _ => None,
            })?)
        };
        let texts = Stores::new(terms.iter().map(read).collect::<R<_>>()?);
        if texts.len() != terms.iter().map(|t| t.size).sum::<usize>() {
            return Err("a term file has the wrong number of texts".into());
        }
        Ok(Self {
            texts: Arc::new(texts),
            terms,
            layers,
            derived,
            helpers,
        })
    }
    pub fn empty() -> R<Self> {
        Self::new(vec![], vec![], vec![], vec![])
    }
    pub fn bytes(&self) -> usize {
        let parts = self.terms.iter().chain(&self.layers).chain(&self.derived);
        let parts = parts.chain(&self.helpers);
        parts.map(|p| p.tree.bytes()).sum()
    }
    /// The bytes of the sorted quads alone.
    pub fn index_bytes(&self) -> usize {
        let layers = self.layers.iter().chain(&self.derived).chain(&self.helpers);
        layers.map(|p| p.tree.bytes()).sum()
    }
    /// The record that store.ebo and sparql.ebo work on.
    pub fn value(&self) -> Value {
        let list = |parts: &[Part]| Value::List(parts.iter().map(|p| p.tree.value()).collect());
        Value::Record(
            [
                ("terms".to_owned(), list(&self.terms)),
                ("layers".to_owned(), list(&self.layers)),
                ("derived".to_owned(), list(&self.derived)),
                ("helpers".to_owned(), list(&self.helpers)),
            ]
            .into_iter()
            .collect(),
        )
    }
    pub fn reader(&self) -> Reader {
        Reader {
            texts: self.texts.clone(),
            extra: vec![],
        }
    }
}

/// Turns the identifiers of an answer back into terms.
pub struct Reader {
    texts: Arc<Stores>,
    pub extra: Vec<String>,
}
impl Reader {
    pub fn term(&self, id: i64) -> Option<Term> {
        if id < 0 {
            None
        } else if id >= EXTRA {
            self.extra.get((id - EXTRA) as usize).map(|k| unkey(k))
        } else if id >= INLINE {
            let (datatype, text) = value_text(id);
            Some(Literal::new_typed_literal(text, datatype).into())
        } else {
            let text: Cow<str> = self.texts.get(id).ok()??;
            Some(unkey(&text))
        }
    }
}

/// The columns about new terms that store.ebo joins into a term file.
pub fn term_columns(
    first: i64,
    keys: &[impl AsRef<str>],
    mut find: impl FnMut(&str) -> R<i64>,
) -> R<Tree> {
    let (mut classes, mut numbers) = (vec![], vec![]);
    // Each triple term and its three parts, by rising identifier.
    let mut quoted: [Vec<i64>; 4] = Default::default();
    let mut from = None;
    for (i, key) in keys.iter().enumerate() {
        let (class, number) = describe(key.as_ref());
        classes.push(class);
        if let Some(parts) = parts(key.as_ref()) {
            quoted[0].push(first + i as i64);
            for (column, part) in quoted[1..].iter_mut().zip(parts) {
                column.push(find(part)?);
            }
        }
        if number.is_nan() {
            continue;
        }
        let start = *from.get_or_insert(i);
        numbers.resize(i - start, 0.0);
        numbers.push(number);
    }
    let texts = ebo_runtime::program::pack_texts(keys.len(), |i| Ok(keys[i].as_ref().into()))?;
    let texts = texts
        .iter()
        .map(|(k, v)| Ok(((*k).to_owned(), Tree::of(v)?)))
        .collect::<R<_>>()?;
    let numbers: Vec<[u8; 8]> = numbers.into_iter().map(f64::to_le_bytes).collect();
    Ok(Tree::record([
        ("texts", Tree::Record(texts)),
        (
            "classes",
            Tree::Cells(Tensor::new(
                "UInt8".parse()?,
                vec![classes.len()],
                classes.into(),
            )?),
        ),
        (
            "numbers",
            Tree::Cells(Tensor::new(
                "Float64".parse()?,
                vec![numbers.len()],
                numbers.into_flattened().into(),
            )?),
        ),
        ("first", Tree::Number(first + from.unwrap_or(0) as i64)),
        (
            "quoted",
            Tree::List(
                quoted
                    .into_iter()
                    .map(|c| Ok(Tree::Cells(ints(c)?)))
                    .collect::<R<_>>()?,
            ),
        ),
    ]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usual_spellings_are_identifiers_that_read_back_and_rise() {
        let id = |datatype: oxrdf::NamedNodeRef, text: &str| {
            inline(&Literal::new_typed_literal(text, datatype).into())
        };
        for (datatype, texts) in [
            (
                xsd::INTEGER,
                &["-999999999999", "-1", "0", "7", "999999999999"][..],
            ),
            (xsd::BOOLEAN, &["false", "true"]),
            (
                xsd::DATE,
                &[
                    "0001-01-01",
                    "1969-12-31",
                    "1970-01-01",
                    "2000-02-29",
                    "9999-12-31",
                ],
            ),
            (
                xsd::DATE_TIME,
                &[
                    "0001-01-01T00:00:00Z",
                    "1969-12-31T23:59:59.999Z",
                    "2024-02-29T10:11:12Z",
                    "2024-02-29T10:11:12.05Z",
                    "2024-02-29T10:11:12.5Z",
                    "9999-12-31T23:59:59Z",
                ],
            ),
        ] {
            let ids: Vec<i64> = texts.iter().map(|t| id(datatype, t).unwrap()).collect();
            assert!(ids.is_sorted_by(|a, b| a < b));
            for (text, id) in texts.iter().zip(ids) {
                assert_eq!(value_text(id), (datatype, (*text).to_owned()));
            }
        }
        for (datatype, text) in [
            (xsd::INTEGER, "007"),
            (xsd::INTEGER, "+7"),
            (xsd::INTEGER, "-0"),
            (xsd::INTEGER, "1000000000000"),
            (xsd::BOOLEAN, "1"),
            (xsd::DATE, "2023-02-29"),
            (xsd::DATE, "2024-01-01Z"),
            (xsd::DATE, "12024-01-01"),
            (xsd::DATE, "0000-01-01"),
            (xsd::DATE_TIME, "2024-01-01T00:00:00"),
            (xsd::DATE_TIME, "2024-01-01T24:00:00Z"),
            (xsd::DATE_TIME, "2024-01-01T00:00:60Z"),
            (xsd::DATE_TIME, "2024-01-01T00:00:00.10Z"),
            (xsd::DATE_TIME, "2024-01-01T00:00:00.0001Z"),
            (xsd::DATE_TIME, "2024-01-01T00:00:00+00:00"),
            (xsd::DATE_TIME, "Z"),
            (xsd::LONG, "7"),
        ] {
            assert_eq!(id(datatype, text), None, "{text}");
        }
    }
}
