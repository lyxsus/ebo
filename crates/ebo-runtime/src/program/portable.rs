use super::{Value, text::Text, values::Fields};
use num_integer::Integer;
use serde_json::Value as Json;
use std::{borrow::Cow, rc::Rc, sync::Arc};
type Result<T> = std::result::Result<T, String>;
pub(super) fn signature(name: &str) -> Option<(usize, &'static [&'static str])> {
    Some(match name {
        "remember" => (1, &[]),
        "emptyMap" | "null" => (0, &[]),
        "parseXml" | "toXml" | "sortOrder" | "entries" | "fromEntries" => (1, &[]),
        "revise" | "compactDelta" | "drop" | "get" => (2, &[]),
        "put" => (3, &[]),
        "httpRequest" => (4, &[]),
        "watchChanges" | "rowRecords" | "rowTensors" | "uniqueKeys" | "reverseDelta" => (1, &[]),
        "tensorGraph" => (4, &[]),
        "fromTriples" | "triples" | "termInfo" => (1, &[]),
        "materializeCounts" | "groupByKey" | "indexByKey" | "graphDelta" | "applyDelta" => (2, &[]),
        "trim" | "upper" | "lower" | "words" | "lines" | "parseInt" | "codepoints" | "toUtf8"
        | "fromUtf8" | "sha256" | "parseJson" | "toJson" | "isNull" | "jsonKind" | "parseCsv"
        | "toCsv" | "fileName" | "extension" => (1, &[]),
        "split" | "join" | "parseFloat" | "matchesRegex" | "findRegex" | "lexRegex" | "digest"
        | "gcd" | "lcm" => (2, &[]),
        "floor" => (1, &[]),
        "replace" | "replaceRegex" => (3, &[]),
        _ => return None,
    })
}
fn digest(bytes: &[u8], algorithm: &str) -> Result<String> {
    use sha2::Digest;
    fn hex(bytes: impl AsRef<[u8]>) -> String {
        bytes.as_ref().iter().map(|b| format!("{b:02x}")).collect()
    }
    Ok(match algorithm {
        "md5" => hex(md5::Md5::digest(bytes)),
        "sha1" => hex(sha1::Sha1::digest(bytes)),
        "sha256" => hex(sha2::Sha256::digest(bytes)),
        "sha384" => hex(sha2::Sha384::digest(bytes)),
        "sha512" => hex(sha2::Sha512::digest(bytes)),
        _ => return Err(format!("unknown digest {algorithm}")),
    })
}
/// A program tends to test many texts against few patterns, and compiling one
/// takes far longer than a match. A copy of a `Regex` starts without its
/// working memory, so callers share one.
pub(super) fn regex(pattern: &str) -> Result<Arc<regex::Regex>> {
    kept(pattern, false)
}
/// The pattern for one text. Classes such as `\p{Alphabetic}` are thousands of
/// states, almost all of them for characters that an ASCII text cannot hold.
fn regex_for(pattern: &str, text: &str) -> Result<Arc<regex::Regex>> {
    kept(pattern, text.is_ascii())
}
fn kept(pattern: &str, ascii: bool) -> Result<Arc<regex::Regex>> {
    const KEPT: usize = 64;
    type Seen = std::collections::HashMap<String, Arc<regex::Regex>>;
    thread_local! {
        static SEEN: std::cell::RefCell<[Seen; 2]> = std::cell::RefCell::default();
    }
    let kind = usize::from(ascii);
    if let Some(known) = SEEN.with_borrow(|seen| seen[kind].get(pattern).cloned()) {
        return Ok(known);
    }
    let narrow = ascii
        .then(|| regex_syntax::parse(&plain(pattern)).ok())
        .flatten()
        .and_then(|hir| regex::Regex::new(&narrowed(hir).to_string()).ok());
    let made = Arc::new(match narrow {
        Some(made) => made,
        None => regex::Regex::new(pattern).map_err(|e| e.to_string())?,
    });
    SEEN.with_borrow_mut(|seen| {
        let seen = &mut seen[kind];
        if seen.len() >= KEPT {
            seen.clear();
        }
        seen.insert(pattern.to_owned(), made.clone());
    });
    Ok(made)
}
/// A pattern with the ASCII part of its largest classes, for an ASCII text.
/// Looking such a class up takes longer than the rest of a small pattern.
fn plain(pattern: &str) -> Cow<'_, str> {
    const CLASSES: [(&str, &str); 4] = [
        ("p{Alphabetic}", "[A-Za-z]"),
        ("p{L}", "[A-Za-z]"),
        ("p{N}", "[0-9]"),
        ("p{Nd}", "[0-9]"),
    ];
    // These classes are errors where a flag turns Unicode off.
    let bytes = |group: &str| {
        let flags = group.split([':', ')']).next().unwrap_or_default();
        flags
            .split_once('-')
            .is_some_and(|(_, off)| off.contains('u'))
    };
    if !pattern.contains("\\p{") || pattern.split("(?").skip(1).any(bytes) {
        return pattern.into();
    }
    let mut out = String::with_capacity(pattern.len());
    let mut rest = pattern;
    while let Some((before, after)) = rest.split_once('\\') {
        out.push_str(before);
        let class = CLASSES
            .iter()
            .find_map(|(name, class)| Some((after.strip_prefix(name)?, class)));
        if let Some((after, class)) = class {
            out.push_str(class);
            rest = after;
            continue;
        }
        // The next character belongs to the backslash.
        let next = after.chars().next().map_or(0, char::len_utf8);
        out.push('\\');
        out.push_str(&after[..next]);
        rest = &after[next..];
    }
    out.push_str(rest);
    out.into()
}
/// The same pattern with only the ASCII part of every class.
fn narrowed(pattern: regex_syntax::hir::Hir) -> regex_syntax::hir::Hir {
    use regex_syntax::hir::{Class, ClassUnicode, ClassUnicodeRange, Hir, HirKind};
    match pattern.into_kind() {
        HirKind::Empty => Hir::empty(),
        HirKind::Literal(l) => Hir::literal(l.0),
        HirKind::Look(l) => Hir::look(l),
        HirKind::Class(Class::Unicode(mut class)) => {
            class.intersect(&ClassUnicode::new([ClassUnicodeRange::new('\0', '\x7f')]));
            Hir::class(Class::Unicode(class))
        }
        HirKind::Class(class) => Hir::class(class),
        HirKind::Repetition(mut r) => {
            r.sub = Box::new(narrowed(*r.sub));
            Hir::repetition(r)
        }
        HirKind::Capture(mut c) => {
            c.sub = Box::new(narrowed(*c.sub));
            Hir::capture(c)
        }
        HirKind::Concat(parts) => Hir::concat(parts.into_iter().map(narrowed).collect()),
        HirKind::Alternation(parts) => Hir::alternation(parts.into_iter().map(narrowed).collect()),
    }
}
fn floor(v: &Value) -> Result<Value> {
    if let Value::Float(x) = v {
        return crate::tensor::Float::new(x.precision(), x.value().floor())
            .map(Value::Float)
            .map_err(|e| e.message);
    }
    let n = super::tensor::number(v).map_err(|_| "expected a number")?;
    Ok(Value::from_atom(crate::exact::Atom::Num(n.floor())))
}
/// A pattern of the form `(a)|(b)|(c)` whose parts hold no groups of their own
/// and match some text. Which part matched then says what every group holds, and
/// finding only that is several times faster than following the groups.
struct Parts {
    regex: regex_automata::meta::Regex,
    count: usize,
}
fn parts(pattern: &str, ascii: bool) -> Option<Rc<Parts>> {
    const KEPT: usize = 64;
    type Seen = std::collections::HashMap<(String, bool), Option<Rc<Parts>>>;
    thread_local! {
        static SEEN: std::cell::RefCell<Seen> = std::cell::RefCell::default();
    }
    let key = (pattern.to_owned(), ascii);
    if let Some(known) = SEEN.with_borrow(|seen| seen.get(&key).cloned()) {
        return known;
    }
    let made = split(pattern, ascii).map(Rc::new);
    SEEN.with_borrow_mut(|seen| {
        if seen.len() >= KEPT {
            seen.clear();
        }
        seen.insert(key, made.clone());
    });
    made
}
fn split(pattern: &str, ascii: bool) -> Option<Parts> {
    use regex_syntax::hir::HirKind;
    let source = if ascii {
        plain(pattern)
    } else {
        pattern.into()
    };
    let HirKind::Alternation(choices) = regex_syntax::parse(&source).ok()?.into_kind() else {
        return None;
    };
    let mut bodies = vec![];
    for choice in choices {
        let HirKind::Capture(group) = choice.into_kind() else {
            return None;
        };
        let inside = group.sub.properties();
        if inside.explicit_captures_len() > 0 || inside.minimum_len().is_none_or(|n| n == 0) {
            return None;
        }
        bodies.push(if ascii {
            narrowed(*group.sub)
        } else {
            *group.sub
        });
    }
    Some(Parts {
        count: bodies.len(),
        regex: regex_automata::meta::Builder::new()
            .configure(regex_automata::meta::Config::new().nfa_size_limit(Some(10 << 20)))
            .build_many_from_hir(&bodies)
            .ok()?,
    })
}

/// Collects matches. Positions count Unicode characters, like `codepoints`.
struct Found<'t> {
    source: &'t str,
    names: Rc<Vec<String>>,
    byte: usize,
    position: usize,
    out: Vec<Value>,
}
impl Found<'_> {
    fn advance(&mut self, to: usize) -> Value {
        self.position += self.source[self.byte..to].chars().count();
        self.byte = to;
        Value::Integer(self.position as i64)
    }
    fn add(&mut self, range: std::ops::Range<usize>, text: Text, groups: Vec<Value>) -> Result<()> {
        if self.out.len() == 1 << 22 {
            return Err("too many matches".into());
        }
        let start = self.advance(range.start);
        let end = self.advance(range.end);
        self.out.push(Value::Record(Fields::shaped(
            self.names.clone(),
            [end, Value::List(groups.into()), start, Value::String(text)].into_iter(),
        )));
        Ok(())
    }
}
/// The matches of a tokenizer as parallel lists, without those of its first
/// group. One record for each match would cost several times as much.
fn lex(text: &str, pattern: &str) -> Result<Value> {
    use regex_automata::{Anchored, Input};
    let parts = parts(pattern, text.is_ascii())
        .ok_or("lexRegex needs a pattern of the form (a)|(b)|(c), without groups inside")?;
    let [mut groups, mut starts, mut ends, mut texts] = [vec![], vec![], vec![], vec![]];
    // Where the last match ended, in bytes and in characters.
    let (mut at, mut position) = (0, 0);
    loop {
        let next = Input::new(text).range(at..).anchored(Anchored::Yes);
        let Some(m) = parts
            .regex
            .search(&next)
            .or_else(|| parts.regex.search(&next.clone().anchored(Anchored::No)))
        else {
            break;
        };
        let start = position + text[at..m.start()].chars().count();
        position = start + text[m.range()].chars().count();
        at = m.end();
        let group = m.pattern().as_usize();
        if group == 0 {
            continue;
        }
        if texts.len() == 1 << 22 {
            return Err("too many matches".into());
        }
        groups.push(Value::Integer(group as i64));
        starts.push(Value::Integer(start as i64));
        ends.push(Value::Integer(position as i64));
        texts.push(Value::String(text[m.range()].into()));
    }
    let names = ["ends", "groups", "starts", "texts"].map(String::from);
    Ok(Value::Record(Fields::shaped(
        Rc::new(names.to_vec()),
        [ends, groups, starts, texts]
            .into_iter()
            .map(|list| Value::List(list.into())),
    )))
}
/// Every match in order.
fn find(text: &str, pattern: &str) -> Result<Value> {
    let mut found = Found {
        source: text,
        names: Rc::new(
            ["end", "groups", "start", "text"]
                .map(String::from)
                .to_vec(),
        ),
        byte: 0,
        position: 0,
        out: vec![],
    };
    if let Some(parts) = parts(pattern, text.is_ascii()) {
        use regex_automata::{Anchored, Input};
        let mut at = 0;
        loop {
            // Matches often touch, and one at a known start is found sooner.
            let next = Input::new(text).range(at..).anchored(Anchored::Yes);
            let Some(m) = parts
                .regex
                .search(&next)
                .or_else(|| parts.regex.search(&next.clone().anchored(Anchored::No)))
            else {
                return Ok(Value::List(found.out.into()));
            };
            let whole = Text::from(&text[m.range()]);
            let mut groups = vec![Value::String(Text::default()); parts.count];
            groups[m.pattern().as_usize()] = Value::String(whole.clone());
            found.add(m.range(), whole, groups)?;
            at = m.end();
        }
    }
    let regex = regex_for(pattern, text)?;
    for captures in regex.captures_iter(text) {
        let whole = captures.get(0).unwrap();
        let text = Text::from(whole.as_str());
        // A group that took no part in the match reads as an empty string.
        let groups = captures
            .iter()
            .skip(1)
            .map(|g| {
                Value::String(match g {
                    Some(g) if g.range() == whole.range() => text.clone(),
                    Some(g) => g.as_str().into(),
                    None => Text::default(),
                })
            })
            .collect();
        found.add(whole.range(), text, groups)?;
    }
    Ok(Value::List(found.out.into()))
}
pub fn decode(j: Json) -> Result<Value> {
    Ok(match j {
        Json::Bool(b) => Value::Bool(b),
        Json::String(s) => Value::String(s.into()),
        Json::Number(n) => Value::Integer(
            n.as_i64()
                .ok_or("expected signed integer (parseJson reads other numbers from text)")?,
        ),
        Json::Array(a) => Value::List(a.into_iter().map(decode).collect::<Result<_>>()?),
        Json::Object(o) => Value::Record(
            o.into_iter()
                .map(|(k, v)| Ok((k, decode(v)?)))
                .collect::<Result<_>>()?,
        ),
        Json::Null => Value::Null,
    })
}
// Application results carry the already rounded finite Float value as a JSON
// number. Inputs retain their existing, stricter decoding contract.
fn encode_float(value: f64) -> Result<Json> {
    serde_json::Number::from_f64(value)
        .map(Json::Number)
        .ok_or_else(|| "nonfinite application result".into())
}

pub fn encode(v: Value) -> Result<Json> {
    Ok(match v {
        Value::Null => Json::Null,
        Value::Bool(b) => b.into(),
        Value::Integer(i) => i.into(),
        Value::Float(x) => encode_float(x.value())?,
        Value::String(s) => s.as_str().into(),
        Value::List(a) => Json::Array(a.into_iter().map(encode).collect::<Result<_>>()?),
        Value::Record(o) => Json::Object(
            o.into_iter()
                .map(|(k, v)| Ok((k, encode(v)?)))
                .collect::<Result<_>>()?,
        ),
        v @ Value::Exact(_) => super::json::portable(&v)?,
        _ => return Err("nonportable application result".into()),
    })
}
fn strings<'a>(items: impl Iterator<Item = &'a str>) -> Result<Value> {
    let values = items
        .take(65537)
        .map(|s| Value::String(s.into()))
        .collect::<Vec<_>>();
    if values.len() > 65536 {
        return Err("list too long".into());
    }
    Ok(Value::List(values.into()))
}
fn row(xs: &[Value]) -> Result<Vec<&str>> {
    xs.iter()
        .map(|v| {
            if let Value::String(t) = v {
                Ok(t.as_str())
            } else {
                Err("expected string".into())
            }
        })
        .collect()
}
pub(crate) fn apply(op: &str, xs: &[Value]) -> Result<Value> {
    use Value::{Integer as I, List as L, String as S};
    Ok(match (op, xs) {
        ("parseXml", [S(s)]) => return super::xml::parse(s),
        ("toXml", [v]) => return super::xml::serialize(v).map(|s| S(s.into())),
        ("sortOrder", [L(items)]) => {
            let mut keys = (0..items.len()).collect::<Vec<_>>();
            if items.iter().all(|v| matches!(v, I(_))) {
                keys.sort_by_key(|&i| {
                    if let I(n) = items[i] {
                        n
                    } else {
                        unreachable!()
                    }
                });
            } else if items.iter().all(|v| matches!(v, S(_))) {
                keys.sort_by_key(|&i| {
                    if let S(n) = &items[i] {
                        n
                    } else {
                        unreachable!()
                    }
                });
            } else {
                return Err("sortOrder expects homogeneous integer or string keys".into());
            }
            L(keys.into_iter().map(|k| I(k as i64)).collect())
        }
        (
            "compactDelta" | "emptyMap" | "entries" | "fromEntries" | "revise" | "drop" | "get"
            | "put" | "remember",
            _,
        ) => {
            return super::collections::run(op, xs);
        }
        (
            "watchChanges" | "rowRecords" | "uniqueKeys" | "materializeCounts" | "groupByKey"
            | "indexByKey" | "graphDelta" | "applyDelta" | "reverseDelta" | "fromTriples"
            | "triples" | "termInfo" | "rowTensors" | "tensorGraph",
            _,
        ) => return super::collections::run(op, xs),
        ("trim", [S(x)]) => S(x.trim().into()),
        ("upper", [S(x)]) => S(x.to_uppercase().into()),
        ("lower", [S(x)]) => S(x.to_lowercase().into()),
        ("words", [S(x)]) => strings(x.split_whitespace())?,
        ("lines", [S(x)]) => strings(x.lines())?,
        ("split", [S(x), S(y)]) if !y.is_empty() => strings(x.split(y.as_str()))?,
        ("join", [L(xs), S(sep)]) => {
            let items = row(xs)?;
            if sep.len().saturating_mul(items.len().saturating_sub(1)) > 16 << 20 {
                return Err("separator expansion exceeds 16 MiB".into());
            }
            S(items.join(sep).into())
        }
        ("replace", [S(x), S(before), S(after)]) => {
            if x.matches(before.as_str())
                .count()
                .saturating_mul(after.len())
                > 16 << 20
            {
                return Err("replacement exceeds 16 MiB".into());
            }
            S(x.replace(before.as_str(), after).into())
        }
        ("httpRequest", _) => super::network::request(xs)?,
        ("parseInt", [S(x)]) => I(x.parse().map_err(|_| "invalid signed integer")?),
        ("parseFloat", [S(x), I(bits)]) if matches!(*bits, 32 | 64) => {
            let read = match bits {
                32 => x.parse::<f32>().ok().map(f64::from),
                _ => x.parse::<f64>().ok(),
            };
            let finite = read.filter(|v| v.is_finite());
            L(finite
                .map(|v| {
                    crate::tensor::Float::new(crate::tensor::Precision::Float64, v)
                        .map(Value::Float)
                        .map_err(|_| "not a finite number")
                })
                .transpose()?
                .into_iter()
                .collect())
        }
        ("codepoints", [S(x)]) if x.chars().count() <= 65536 => {
            L(x.chars().map(|c| I(c as i64)).collect())
        }
        ("toUtf8", [S(x)]) => Value::Bytes(ebo_binary::Bytes::from(x.as_bytes().to_vec()).into()),
        ("fromUtf8", [Value::Bytes(b)]) => S(std::str::from_utf8(b.as_slice())
            .map_err(|e| e.to_string())?
            .into()),
        ("sha256", [Value::Bytes(b)]) => S(b.sha256().into()),
        ("digest", [Value::Bytes(b), S(name)]) => S(digest(b.as_slice(), name)?.into()),
        ("matchesRegex", [S(x), S(p)]) => Value::Bool(regex_for(p, x)?.is_match(x)),
        ("floor", [x]) => floor(x)?,
        ("replaceRegex", [S(x), S(p), S(with)]) => {
            let regex = regex_for(p, x)?;
            if (regex.find_iter(x).count()).saturating_mul(with.len()) > 16 << 20 {
                return Err("replacement exceeds 16 MiB".into());
            }
            S(regex.replace_all(x, with.as_str()).into_owned().into())
        }
        ("findRegex", [S(x), S(p)]) => find(x, p)?,
        ("lexRegex", [S(x), S(p)]) => lex(x, p)?,
        ("parseJson", [S(x)]) => return super::json::parse(x),
        ("toJson", [v]) => return super::json::serialize(v).map(|s| S(s.into())),
        ("null", []) => Value::Null,
        ("jsonKind", [v]) => S(super::json::kind(v)?.into()),
        ("isNull", [v]) => Value::Bool(matches!(v, Value::Null)),
        ("parseCsv", [S(x)]) => {
            let mut rows = vec![];
            for r in csv::ReaderBuilder::new()
                .has_headers(false)
                .from_reader(x.as_bytes())
                .records()
            {
                if rows.len() == 65536 {
                    return Err("too many rows".into());
                }
                rows.push(strings(r.map_err(|e| e.to_string())?.iter())?);
            }
            L(rows.into())
        }
        ("toCsv", [L(rows)]) => {
            let mut w = csv::Writer::from_writer(vec![]);
            for r in rows {
                let L(items) = r else {
                    return Err("expected list row".into());
                };
                w.write_record(row(items)?).map_err(|e| e.to_string())?;
            }
            S(
                String::from_utf8(w.into_inner().map_err(|e| e.to_string())?)
                    .map_err(|e| e.to_string())?
                    .into(),
            )
        }
        ("gcd" | "lcm", [I(a), I(b)]) => {
            let x = a.unsigned_abs() as u128;
            let y = b.unsigned_abs() as u128;
            I(
                i64::try_from(if op == "gcd" { x.gcd(&y) } else { x.lcm(&y) })
                    .map_err(|_| "result exceeds Int64")?,
            )
        }
        ("fileName" | "extension", [S(x)]) => {
            let f = x.trim_end_matches('/').rsplit('/').next().unwrap_or("");
            S(if op == "fileName" {
                f
            } else {
                f.rsplit_once('.')
                    .filter(|(stem, _)| !stem.is_empty())
                    .map_or("", |(_, ext)| ext)
            }
            .into())
        }
        _ => return Err(format!("invalid arguments for {op}")),
    })
}
#[cfg(test)]
mod tests {
    use super::*;

    /// An ASCII text matches a pattern as the whole classes would.
    #[test]
    fn plain_classes_agree_on_ascii() {
        let text: String = (0..=127u8).map(char::from).collect();
        for pattern in [
            r"\p{Alphabetic}",
            r"[^\p{L}\p{N}]",
            r"(?i)[\p{Nd}k]",
            r"[[\p{Alphabetic}\p{N}_]--[0-9]]",
            r"[\\\p{N}]",
        ] {
            let whole = regex::Regex::new(pattern).unwrap();
            let short = regex::Regex::new(&plain(pattern)).unwrap();
            let all = |r: &regex::Regex| r.find_iter(&text).map(|m| m.range()).collect::<Vec<_>>();
            assert_eq!(all(&whole), all(&short), "{pattern}");
        }
        assert_eq!(plain(r"\\p{N}"), r"\\p{N}");
        assert_eq!(plain(r"(?-u)\p{N}"), r"(?-u)\p{N}");
    }
}

#[cfg(test)]
mod application_float_tests {
    use super::*;
    use crate::tensor::{Float, Precision};

    #[test]
    fn finite_float_results_round_trip() {
        for (precision, values) in [
            (
                Precision::Float64,
                vec![0.0, -0.0, 0.1, f64::from_bits(1), -f64::MAX, f64::MAX],
            ),
            (
                Precision::Float32,
                vec![
                    0.0,
                    -0.0,
                    0.1,
                    f64::from(f32::from_bits(1)),
                    -f64::from(f32::MAX),
                    f64::from(f32::MAX),
                ],
            ),
        ] {
            for value in values {
                let scalar = Float::new(precision, value).unwrap();
                let wire = encode(Value::Float(scalar)).unwrap();
                assert!(wire.is_number());
                let decoded: f64 = wire.to_string().parse().unwrap();
                assert_eq!(decoded.to_bits(), scalar.value().to_bits());
            }
        }
    }

    #[test]
    fn nested_results_preserve_old_wire_values() {
        let old = serde_json::json!({"old":[null,true,7,"text"]});
        let scalar = Float::new(Precision::Float32, 0.1).unwrap();
        let nested = Value::Record(
            [
                ("legacy".into(), decode(old.clone()).unwrap()),
                (
                    "float".into(),
                    Value::List(vec![Value::Float(scalar)].into()),
                ),
            ]
            .into_iter()
            .collect(),
        );
        let result = encode(nested).unwrap();
        assert_eq!(result["legacy"], old);
        assert_eq!(
            result["float"][0].as_f64().unwrap().to_bits(),
            scalar.value().to_bits()
        );
        assert!(decode(serde_json::json!(0.1)).is_err());
    }

    #[test]
    fn nonfinite_application_results_are_not_null() {
        for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert_eq!(
                encode_float(value).unwrap_err(),
                "nonfinite application result"
            );
            assert!(Float::new(Precision::Float64, value).is_err());
        }
    }
}
