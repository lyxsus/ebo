//! Names and line breaks of printed results, written by `print.ebo`.
use super::boot::link;
use crate::program::{Value, fast::Shipped};
use serde_json::Value as Json;
use std::cell::RefCell;

/// A value with places where a long one may break into lines.
pub enum Doc {
    Text(String),
    Seq(String, Vec<Doc>, &'static str),
    Field(String, Box<Doc>),
    /// A function with its arguments.
    Call(String, Vec<Doc>),
    /// A report with no notation of its own.
    Data(Json),
}

enum Part {
    Name(&'static str, String),
    Flat(Doc),
    Line(String, Doc),
    Table(Vec<String>, Vec<String>, Vec<Vec<String>>),
}

/// The parts of a page that `print.ebo` writes. A text has the number of a
/// part between two control characters in its place, and a text inside a part
/// can have parts too.
#[derive(Default)]
pub struct Page {
    parts: RefCell<Vec<Part>>,
}

const START: char = '\u{1}';
const END: char = '\u{2}';

fn list(items: impl IntoIterator<Item = Value>) -> Value {
    Value::List(items.into_iter().collect::<Vec<_>>().into())
}

fn word(text: &str) -> Value {
    Value::String(text.into())
}

thread_local! {
    static TAGS: RefCell<Vec<(&'static str, Value)>> = const { RefCell::new(Vec::new()) };
}

/// One of the few words of this module, which every value shares.
fn tag(text: &'static str) -> Value {
    TAGS.with_borrow_mut(|tags| {
        if let Some((_, v)) = tags.iter().find(|(known, _)| *known == text) {
            return v.clone();
        }
        let v = word(text);
        tags.push((text, v.clone()));
        v
    })
}

fn size(text: &str) -> Value {
    Value::Integer(text.chars().count() as i64)
}

fn plain(text: &str) -> Value {
    list([tag("t"), word(text), size(text)])
}

/// The texts of numbers keep all their digits.
fn data(v: &Json) -> Value {
    match v {
        Json::Null => list([tag("n"), tag("none")]),
        Json::String(s) => list([tag("s"), word(s)]),
        Json::Array(items) => list([tag("a"), list(items.iter().map(data))]),
        Json::Object(fields) => {
            let fields = fields.iter().map(|(k, v)| list([word(k), data(v)]));
            list([tag("o"), list(fields)])
        }
        _ => list([tag("n"), word(&v.to_string())]),
    }
}

impl Page {
    fn add(&self, part: Part) -> String {
        let mut parts = self.parts.borrow_mut();
        parts.push(part);
        format!("{START}{}{END}", parts.len() - 1)
    }

    /// A term as an expression writes it: `::bo`.
    pub fn written(&self, name: &str) -> String {
        self.add(Part::Name("written", name.into()))
    }

    /// A term as facts and headings write it: `bo`.
    pub fn short(&self, name: &str) -> String {
        self.add(Part::Name("short", name.into()))
    }

    /// A text with the IRIs in it shortened.
    pub fn names(&self, text: &str) -> String {
        self.add(Part::Name("names", text.into()))
    }

    /// The label of a relationship as the expression that makes it.
    pub fn edge(&self, label: &str) -> String {
        self.add(Part::Name("edge", label.into()))
    }

    /// A value on one line.
    pub fn flat(&self, value: Doc) -> String {
        match value {
            Doc::Text(s) => s,
            _ => self.add(Part::Flat(value)),
        }
    }

    /// Lines with a value after a lead.
    pub fn line(&self, text: &mut String, lead: &str, value: Doc) {
        match value {
            Doc::Text(s) => {
                text.push_str(lead);
                text.push_str(&s);
                text.push('\n');
            }
            _ => text.push_str(&self.add(Part::Line(lead.into(), value))),
        }
    }

    /// Rows with a heading each, under columns that may have one.
    pub fn table(
        &self,
        rows: Vec<String>,
        columns: Vec<String>,
        cells: Vec<Vec<String>>,
    ) -> String {
        self.add(Part::Table(rows, columns, cells))
    }

    /// Split a text into plain ones and its parts.
    fn split(&self, text: &str) -> Value {
        if !text.contains(START) {
            return plain(text);
        }
        let mut found = vec![];
        for (i, piece) in text.split(START).enumerate() {
            let part = piece.split_once(END).filter(|_| i > 0);
            let part = part.and_then(|(n, rest)| Some((n.parse::<usize>().ok()?, rest)));
            match part {
                Some((n, rest)) if n < self.parts.borrow().len() => {
                    found.push(self.part(n));
                    found.push(plain(rest));
                }
                // The text can come with a control character of its own.
                _ if i > 0 => found.push(plain(&format!("{START}{piece}"))),
                _ => found.push(plain(piece)),
            }
        }
        list([tag("m"), list(found)])
    }

    fn part(&self, n: usize) -> Value {
        let texts = |items: &[String]| list(items.iter().map(|s| self.split(s)));
        match &self.parts.borrow()[n] {
            Part::Name(how, text) => list([tag(how), word(text)]),
            Part::Flat(d) => list([tag("flat"), self.piece(d)]),
            Part::Line(lead, d) => {
                let body = list([self.split(lead), self.piece(d)]);
                list([tag("line"), body])
            }
            Part::Table(rows, columns, cells) => {
                let cells = list(cells.iter().map(|r| texts(r)));
                let body = list([texts(rows), texts(columns), cells]);
                list([tag("table"), body])
            }
        }
    }

    fn piece(&self, d: &Doc) -> Value {
        let all = |items: &[Doc]| list(items.iter().map(|d| self.piece(d)));
        match d {
            Doc::Text(s) => self.split(s),
            Doc::Field(name, v) => list([tag("f"), self.split(name), self.piece(v)]),
            Doc::Seq(open, items, close) => {
                let ends = size(&format!("{open}{close}"));
                list([tag("q"), word(open), all(items), tag(close), ends])
            }
            Doc::Call(name, items) => list([tag("c"), word(name), all(items), size(name)]),
            Doc::Data(v) => data(v),
        }
    }

    /// Fill in the parts of a text. `own` has the prefixes that the program
    /// declares, and `shared` the default vocabulary of an import.
    pub fn finish<'a>(
        &self,
        text: String,
        own: impl Iterator<Item = (&'a str, &'a str)>,
        shared: Option<&str>,
    ) -> Result<String, String> {
        if self.parts.borrow().is_empty() {
            return Ok(text);
        }
        thread_local! {
            static PROGRAM: Shipped = Shipped::saved(
                include_bytes!("boot/print.code"),
                || link("print.ebo", super::PRINT),
            );
        }
        let arguments = vec![
            self.split(&text),
            list(own.map(|(prefix, iri)| list([word(prefix), word(iri)]))),
            list(shared.map(word)),
        ];
        match PROGRAM.with(|program| program.call("page", arguments)) {
            Ok(Value::String(text)) => Ok(text.to_string()),
            Ok(_) => Err("the printer returned no text".into()),
            Err(e) => Err(e.to_string()),
        }
    }
}
