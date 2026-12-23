//! Reading RDF files, numbering their terms and keeping the store on disk.
//! The indexes themselves are built by `integration/database/store.ebo`.
use crate::R;
use ebo_binary::{Archive, Bytes, Tensor};
use ebo_runtime::program::{Texts, Value, pack_texts, prefixes};
use oxigraph::io::{RdfFormat, RdfParser};
use oxrdf::{BlankNode, GraphName, Literal, NamedNode, NamedOrBlankNode, Quad, Term, vocab::xsd};
use std::{
    borrow::Cow,
    collections::{BTreeMap, HashMap},
    fs::{self, File},
    io::{BufReader, Read, Write},
    ops::Range,
    path::Path,
};

/// Separates the fields of a term's key. IRIs and language tags never hold it.
const MARK: char = '\u{1}';
/// These three match the names in store.ebo.
const INTEGER: i64 = 1 << 61;
const EXTRA: i64 = 1 << 62;
const WIDEST: i64 = 1_000_000_000_000;
pub const NONE: i64 = -1;

const FILE: &str = "data.safetensors";
const FORMAT: &str = "ebo.database.2";
const ORDERS: [&str; 4] = ["spo", "pos", "osp", "gspo"];
/// The columns of bytes: the term texts and the prefixes they share.
const BYTE_COLUMNS: [&str; 2] = ["heap", "prefixes"];
/// The columns about terms, the text index among them.
const TERM_COLUMNS: [&str; 6] = ["starts", "numbers", "classes", "grams", "ends", "postings"];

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
        Term::Triple(_) => return Err("triple terms are not supported".into()),
    })
}
/// A whole number in its shortest spelling is its own identifier.
pub fn whole(term: &Term) -> Option<i64> {
    let Term::Literal(l) = term else { return None };
    let text = l.value();
    if l.datatype() != xsd::INTEGER || text.len() > 13 {
        return None;
    }
    let n: i64 = text.parse().ok()?;
    (n.abs() < WIDEST && n.to_string() == text).then_some(n)
}
fn unkey(key: &str) -> Term {
    let (kind, rest) = key.split_at(1);
    let rest = &rest[1..];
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

/// Seconds since 1970 and whether a zone was given.
fn seconds(text: &str) -> Option<(f64, bool)> {
    let (year_end, _) = text.char_indices().skip(1).find(|(_, c)| *c == '-')?;
    let year: i64 = text[..year_end].parse().ok()?;
    let rest = &text[year_end + 1..];
    let (month, rest) = rest.split_once('-')?;
    let day = rest.get(..2)?;
    let mut rest = &rest[2..];
    let (month, day): (i64, i64) = (month.parse().ok()?, day.parse().ok()?);
    let mut time = 0.0;
    if let Some(clock) = rest.strip_prefix('T') {
        let end = clock.find(['Z', '+', '-']).unwrap_or(clock.len());
        let mut parts = clock[..end].split(':');
        let mut next = || parts.next()?.parse::<f64>().ok();
        time = next()? * 3600.0 + next()? * 60.0 + next()?;
        rest = &clock[end..];
    }
    let zoned = !rest.is_empty();
    if zoned && rest != "Z" {
        let (h, m) = rest.get(1..)?.split_once(':')?;
        let shift = h.parse::<f64>().ok()? * 3600.0 + m.parse::<f64>().ok()? * 60.0;
        time -= if rest.starts_with('-') { -shift } else { shift };
    }
    let y = if month < 3 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let of_era = y - era * 400;
    let of_year = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + day - 1;
    let days = era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468;
    Some((days as f64 * 86400.0 + time, zoned))
}

/// The kind code of a term and its value as a number. The codes are named in
/// store.ebo. A number that Float64 would round is left to exact arithmetic.
fn describe(key: &str) -> (i64, f64) {
    const OTHER: (i64, f64) = (12, f64::NAN);
    let rest = &key[2..];
    let kind = match &key[..1] {
        "B" => 0,
        "I" => 1,
        "L" => 2,
        "S" => 3,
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
        "dateTime" => seconds(text).map(|(n, zoned)| (if zoned { 9 } else { 10 }, n)),
        // Two dates compare only when both or neither name a zone.
        "date" => seconds(text).and_then(|(n, zoned)| (!zoned).then_some((11, n))),
        _ => None,
    };
    found.filter(|(_, n)| n.is_finite()).unwrap_or(OTHER)
}

fn ints(cells: impl IntoIterator<Item = i64>) -> R<Tensor> {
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

/// A store as named columns. They are immutable and shared between threads.
#[derive(Clone, Default)]
pub struct Data(BTreeMap<String, Tensor>);
impl Data {
    pub fn quads(&self) -> usize {
        self.0["spo0"].len()
    }
    pub fn terms(&self) -> usize {
        self.0["classes"].len() - 1
    }
    fn bytes(&self) -> usize {
        self.0.values().map(Tensor::byte_len).sum()
    }
    pub fn summary(&self) -> serde_json::Value {
        let mut graphs = self.0.get("gspo0").map_or(vec![], cells);
        graphs.dedup();
        graphs.retain(|g| *g >= 0);
        serde_json::json!({
            "quads": self.quads(),
            "terms": self.terms(),
            "namedGraphs": graphs.len(),
            "bytes": self.bytes(),
        })
    }
    pub fn open(dir: &Path) -> R<Option<Self>> {
        let path = dir.join(FILE);
        if !path.exists() {
            return Ok(None);
        }
        let archive = Archive::decode(Bytes::snapshot(&path)?)?;
        if archive.metadata().get("format").map(String::as_str) != Some(FORMAT) {
            return Err(format!("{} is not an {FORMAT} file", dir.join(FILE).display()).into());
        }
        Ok(Some(Self(archive.tensors().clone())))
    }
    /// Replace the file in one step, so a crash leaves the old one intact.
    pub fn save(&self, dir: &Path) -> R<()> {
        fs::create_dir_all(dir)?;
        let metadata = [("format".to_owned(), FORMAT.to_owned())].into();
        let bytes = Archive::encode(&self.0, metadata)?;
        let mut file = tempfile::NamedTempFile::new_in(dir)?;
        file.write_all(bytes.as_slice())?;
        file.as_file().sync_all()?;
        file.persist(dir.join(FILE))?;
        #[cfg(unix)]
        File::open(dir)?.sync_all()?;
        Ok(())
    }
    /// The four columns of one sort order.
    pub fn index(&self, name: &str) -> [&Tensor; 4] {
        [0, 1, 2, 3].map(|k| &self.0[&format!("{name}{k}")])
    }
    /// The record that store.ebo and sparql.ebo work on.
    pub fn value(&self) -> R<Value> {
        let order = |name: &str| -> Value {
            let named = self.0.contains_key("gspo0");
            let column = |name: &str, k: usize| Value::Dense(self.0[&format!("{name}{k}")].clone());
            Value::List(if name == "gspo" && !named {
                [3, 0, 1, 2].iter().map(|k| column("spo", *k)).collect()
            } else {
                (0..4).map(|k| column(name, k)).collect()
            })
        };
        let mut fields: Vec<(String, Value)> = TERM_COLUMNS
            .iter()
            .map(|n| ((*n).to_owned(), Value::Dense(self.0[*n].clone())))
            .collect();
        for name in BYTE_COLUMNS {
            fields.push((name.into(), Value::Bytes(self.0[name].bytes())));
        }
        fields.push(("named".into(), Value::Bool(self.0.contains_key("gspo0"))));
        fields.extend(ORDERS.map(|n| (n.to_owned(), order(n))));
        Ok(Value::Record(fields.into_iter().collect()))
    }
    /// Take the columns that store.ebo built.
    pub fn from_value(value: Value) -> R<Self> {
        let Value::Record(mut record) = value else {
            return Err("build returned no record".into());
        };
        let mut out = BTreeMap::new();
        let named = matches!(record.get("named"), Some(Value::Bool(true)));
        for name in ORDERS {
            let Some(Value::List(columns)) = record.remove(name) else {
                return Err("build returned no index".into());
            };
            if name == "gspo" && !named {
                continue;
            }
            for (k, c) in columns.iter().enumerate() {
                let Value::Dense(t) = c else {
                    return Err("an index column is not a tensor".into());
                };
                out.insert(format!("{name}{k}"), t.clone());
            }
        }
        for name in TERM_COLUMNS {
            let Some(Value::Dense(t)) = record.remove(name) else {
                return Err("build lost a term column".into());
            };
            out.insert(name.into(), t);
        }
        for name in BYTE_COLUMNS {
            let Some(Value::Bytes(bytes)) = record.remove(name) else {
                return Err("build lost the term texts".into());
            };
            let bytes = Tensor::new("UInt8".parse()?, vec![bytes.len()], bytes)?;
            out.insert(name.into(), bytes);
        }
        Ok(Self(out))
    }
    pub fn reader(&self) -> R<Reader> {
        let heap = self.0["heap"].bytes();
        let table = self.0["prefixes"].bytes();
        Ok(Reader {
            prefixes: prefixes(table.as_slice())?,
            table,
            heap,
            starts: self.0["starts"].bytes(),
            extra: vec![],
        })
    }
}

/// Turns the identifiers of an answer back into terms.
pub struct Reader {
    table: Bytes,
    prefixes: Vec<Range<usize>>,
    heap: Bytes,
    starts: Bytes,
    pub extra: Vec<String>,
}
impl Reader {
    fn text(&self, id: usize) -> Cow<'_, str> {
        let starts = self.starts.as_slice().as_chunks().0;
        Texts::with(
            self.heap.as_slice(),
            starts,
            self.table.as_slice(),
            &self.prefixes,
        )
        .get(id)
        .unwrap_or_default()
    }
    pub fn term(&self, id: i64) -> Option<Term> {
        if id < 0 {
            None
        } else if id >= EXTRA {
            self.extra.get((id - EXTRA) as usize).map(|k| unkey(k))
        } else if id > INTEGER - WIDEST {
            Some(Literal::from(id - INTEGER).into())
        } else {
            Some(unkey(&self.text(id as usize)))
        }
    }
}

/// Quads whose terms are numbered in the order they were first seen.
#[derive(Default)]
pub struct Loader {
    ids: HashMap<Box<str>, i64>,
    rows: Vec<[i64; 4]>,
    /// The last subject and predicate, which files tend to repeat.
    last: [Option<(Term, i64)>; 2],
}
impl Loader {
    pub fn from_data(data: &Data) -> R<Self> {
        let reader = data.reader()?;
        let ids = (0..data.terms())
            .map(|i| (reader.text(i).as_ref().into(), i as i64))
            .collect();
        let columns: Vec<Vec<i64>> = (0..4).map(|k| cells(&data.0[&format!("spo{k}")])).collect();
        Ok(Self {
            ids,
            rows: (0..data.quads())
                .map(|i| [0, 1, 2, 3].map(|k| columns[k][i]))
                .collect(),
            last: [None, None],
        })
    }
    fn id(&mut self, term: &Term) -> R<i64> {
        if let Some(n) = whole(term) {
            return Ok(INTEGER + n);
        }
        let key = key(term)?;
        if let Some(id) = self.ids.get(key.as_str()) {
            return Ok(*id);
        }
        let id = self.ids.len() as i64;
        self.ids.insert(key.into(), id);
        Ok(id)
    }
    fn repeated(&mut self, slot: usize, term: Term) -> R<i64> {
        if let Some((seen, id)) = &self.last[slot]
            && *seen == term
        {
            return Ok(*id);
        }
        let id = self.id(&term)?;
        self.last[slot] = Some((term, id));
        Ok(id)
    }
    fn row(&mut self, quad: Quad) -> R<[i64; 4]> {
        let subject = match quad.subject {
            NamedOrBlankNode::NamedNode(n) => Term::from(n),
            NamedOrBlankNode::BlankNode(b) => b.into(),
        };
        Ok([
            self.repeated(0, subject)?,
            self.repeated(1, quad.predicate.into())?,
            self.id(&quad.object)?,
            match quad.graph_name {
                GraphName::DefaultGraph => NONE,
                GraphName::NamedNode(n) => self.id(&n.into())?,
                GraphName::BlankNode(b) => self.id(&b.into())?,
            },
        ])
    }
    pub fn insert(&mut self, quad: Quad) -> R<()> {
        let row = self.row(quad)?;
        self.rows.push(row);
        Ok(())
    }
    pub fn remove(&mut self, quads: Vec<Quad>) -> R<()> {
        let gone = quads
            .into_iter()
            .map(|q| self.row(q))
            .collect::<R<std::collections::HashSet<_>>>()?;
        self.rows.retain(|r| !gone.contains(r));
        Ok(())
    }
    /// Drop whole graphs. `None` is the default graph.
    pub fn clear(&mut self, hit: impl Fn(Option<&Term>) -> bool) {
        let names: HashMap<i64, Term> = {
            let used: std::collections::HashSet<i64> = self.rows.iter().map(|r| r[3]).collect();
            self.ids
                .iter()
                .filter(|(_, id)| used.contains(id))
                .map(|(k, id)| (*id, unkey(k)))
                .collect()
        };
        self.rows.retain(|r| !hit(names.get(&r[3])));
    }
    pub fn len(&self) -> usize {
        self.rows.len()
    }
    /// Read one document. Its blank nodes are kept apart from all others.
    pub fn read(
        &mut self,
        format: RdfFormat,
        base: Option<&str>,
        graph: Option<&NamedNode>,
        input: impl Read,
    ) -> R<()> {
        let mut parser = RdfParser::from_format(format).rename_blank_nodes();
        if let Some(base) = base {
            parser = parser.with_base_iri(base)?;
        }
        if let Some(graph) = graph {
            parser = parser.with_default_graph(graph.clone());
        }
        for quad in parser.for_reader(input) {
            self.insert(quad?)?;
        }
        Ok(())
    }
    /// Read a file, going by its extension. A final .gz is unpacked.
    pub fn read_file(&mut self, path: &Path, graph: Option<&NamedNode>) -> R<()> {
        let name = path.to_string_lossy();
        let packed = name.strip_suffix(".gz");
        let extension = Path::new(packed.unwrap_or(&name))
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_owned();
        let format = match extension.as_str() {
            "owl" => Some(RdfFormat::RdfXml),
            e => RdfFormat::from_extension(e),
        }
        .ok_or_else(|| {
            format!(
                "{name}: expected .nt, .nq, .ttl, .trig, .rdf, .owl or .jsonld, optionally with .gz"
            )
        })?;
        let base = url::Url::from_file_path(fs::canonicalize(path)?)
            .map_err(|()| "expected a file path")?;
        let file = BufReader::with_capacity(1 << 20, File::open(path)?);
        let result = if packed.is_some() {
            let input = BufReader::new(flate2::bufread::MultiGzDecoder::new(file));
            self.read(format, Some(base.as_str()), graph, input)
        } else {
            self.read(format, Some(base.as_str()), graph, file)
        };
        result.map_err(|e| format!("{name}: {e}").into())
    }
    /// Renumber the terms in text order, as store.ebo expects them. Terms that
    /// no quad uses any more are dropped.
    pub fn columns(self) -> R<Value> {
        let mut used = vec![false; self.ids.len()];
        for id in self.rows.iter().flatten() {
            if let Some(slot) = usize::try_from(*id).ok().and_then(|i| used.get_mut(i)) {
                *slot = true;
            }
        }
        let mut terms: Vec<(Box<str>, i64)> = self
            .ids
            .into_iter()
            .filter(|(_, id)| used[*id as usize])
            .collect();
        terms.sort_unstable();
        let mut rank = vec![NONE; used.len()];
        let (mut classes, mut numbers) = (vec![], vec![]);
        for (i, (key, id)) in terms.iter().enumerate() {
            rank[*id as usize] = i as i64;
            let (class, number) = describe(key);
            classes.push(class);
            numbers.push(number);
        }
        // One entry after the last term, read for identifiers outside it.
        let mut texts: Vec<&str> = terms.iter().map(|t| &*t.0).collect();
        texts.push("~");
        let packed = pack_texts(&texts);
        drop(texts);
        drop(terms);
        classes.push(12);
        numbers.push(f64::NAN);
        let renamed = |id: i64| {
            usize::try_from(id)
                .ok()
                .and_then(|i| rank.get(i))
                .copied()
                .unwrap_or(id)
        };
        let column = |k: usize| -> R<Value> {
            Ok(Value::Dense(ints(self.rows.iter().map(|r| renamed(r[k])))?))
        };
        let numbers: Vec<[u8; 8]> = numbers.into_iter().map(f64::to_le_bytes).collect();
        let fields = [
            ("s", column(0)?),
            ("p", column(1)?),
            ("o", column(2)?),
            ("g", column(3)?),
            ("heap", Value::Bytes(packed.heap.into())),
            ("prefixes", Value::Bytes(packed.prefixes.into())),
            ("starts", Value::Dense(ints(packed.starts)?)),
            ("classes", Value::Dense(ints(classes)?)),
            (
                "numbers",
                Value::Dense(Tensor::new(
                    "Float64".parse()?,
                    vec![numbers.len()],
                    numbers.into_flattened().into(),
                )?),
            ),
        ];
        Ok(Value::Record(
            fields.into_iter().map(|(k, v)| (k.to_owned(), v)).collect(),
        ))
    }
}
