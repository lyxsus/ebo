//! The parser written in Ebo, started from saved syntax trees of its own
//! sources, so that running it needs no other parser.
use crate::program::{Value, offline_calls};
use ebo_modules::{Program, Source};
use ebo_syntax::{
    Diagnostic, Entry, Kind, Parse, TextRange, TextSize,
    image::{self, Piece},
};

const LEXER: &[u8] = include_bytes!("boot/lexer.tree");
const PARSER: &[u8] = include_bytes!("boot/parser.tree");

fn saved(name: &str, bytes: &[u8]) -> Result<Source, String> {
    Ok(Source::parsed(name, image::decode(Entry::Program, bytes)?))
}

fn program() -> Result<Program, String> {
    Program::link(saved("parser.ebo", PARSER)?, |_, path| match path {
        "src::lexer" => saved("lexer.ebo", LEXER),
        _ => Err(format!("unsupported embedded dependency {path}")),
    })
    .map_err(|e| e.to_string())
}

/// Parses one source.
pub type Parser<'a> = dyn FnMut(&str, Entry) -> Result<Parse, String> + 'a;

/// Start the parser once and parse any number of sources with it.
pub fn with_parser<T>(work: impl FnOnce(&mut Parser<'_>) -> T) -> Result<T, String> {
    let program = program()?;
    offline_calls(&program, |call| {
        work(&mut |source, entry| {
            let arguments = vec![
                Value::String(source.into()),
                Value::String(format!("{entry:?}")),
            ];
            let answer = call("parse", arguments).map_err(|e| e.to_string())?;
            tree(&answer, entry)
        })
    })
    .map_err(|e| e.to_string())
}

const BAD: &str = "the parser returned an unexpected value";

fn field<'a>(value: &'a Value, name: &str) -> Result<&'a Value, String> {
    match value {
        Value::Record(fields) => fields.get(name).ok_or_else(|| BAD.into()),
        _ => Err(BAD.into()),
    }
}
fn list<'a>(value: &'a Value, name: &str) -> Result<&'a [Value], String> {
    match field(value, name)? {
        Value::List(items) => Ok(items),
        _ => Err(BAD.into()),
    }
}
fn text<'a>(value: &'a Value, name: &str) -> Result<&'a str, String> {
    match field(value, name)? {
        Value::String(s) => Ok(s),
        _ => Err(BAD.into()),
    }
}
fn number(value: &Value) -> Result<usize, String> {
    match value {
        Value::Integer(n) => usize::try_from(*n).map_err(|_| BAD.into()),
        _ => Err(BAD.into()),
    }
}

/// The parser keeps only the significant tokens in its tree. Each space and
/// comment belongs to the innermost node around it, so it goes in before the
/// next node or token starts.
struct Weave {
    tokens: Vec<(Kind, String)>,
    /// Where each significant token stands among all of them.
    raw: Vec<usize>,
    next: usize,
    pieces: Vec<Piece>,
}

impl Weave {
    fn take(&mut self) {
        let (kind, text) = &self.tokens[self.next];
        self.pieces.push(Piece::Token(*kind, text.clone()));
        self.next += 1;
    }
    fn trivia(&mut self) {
        while self
            .tokens
            .get(self.next)
            .is_some_and(|(k, _)| matches!(k, Kind::Space | Kind::Comment))
        {
            self.take();
        }
    }
    fn node(&mut self, node: &Value, parent: Option<Kind>, entry: Entry) -> Result<(), String> {
        let name = text(node, "node")?;
        let at = number(field(node, "at")?)?;
        match name {
            "" | "PubKw" => {
                let position = *self.raw.get(at).ok_or(BAD)?;
                self.trivia();
                if position != self.next || position >= self.tokens.len() {
                    return Err("the tree skips a token".into());
                }
                if name == "PubKw" {
                    self.tokens[position].0 = Kind::PubKw;
                }
                self.take();
            }
            "QuotedText" => {
                let end = number(list(node, "kids")?.first().ok_or(BAD)?)?;
                let body = self.tokens.get(at..end).ok_or(BAD)?;
                let body = body.iter().map(|(_, t)| t.as_str()).collect();
                self.pieces.push(Piece::Token(Kind::QuotedText, body));
                self.next = end;
            }
            "Spaces" => self.trivia(),
            _ => {
                let kind = Kind::named(name).ok_or(BAD)?;
                // What is left after an expression keeps the spaces before it.
                let rest =
                    entry == Entry::Expression && kind == Kind::Error && parent == Some(Kind::Root);
                if parent.is_some() && !rest {
                    self.trivia();
                }
                self.pieces.push(Piece::Open(kind));
                for child in list(node, "kids")? {
                    self.node(child, Some(kind), entry)?;
                }
                if parent.is_none() {
                    self.trivia();
                }
                self.pieces.push(Piece::Close);
            }
        }
        Ok(())
    }
}

fn tree(answer: &Value, entry: Entry) -> Result<Parse, String> {
    let mut tokens = vec![];
    for token in list(answer, "tokens")? {
        let kind = Kind::named(text(token, "kind")?).ok_or(BAD)?;
        tokens.push((kind, text(token, "text")?.to_string()));
    }
    let mut starts = vec![0];
    for (_, text) in &tokens {
        starts.push(starts[starts.len() - 1] + text.len());
    }
    let raw = list(answer, "raw")?
        .iter()
        .map(number)
        .collect::<Result<Vec<_>, _>>()?;
    let mut diagnostics = vec![];
    for d in list(answer, "diagnostics")? {
        let at = *raw.get(number(field(d, "token")?)?).ok_or(BAD)?;
        let start = *starts.get(at).ok_or(BAD)?;
        // A name bound twice by `::` marks its whole statement.
        let length = tokens.get(at).map_or(0, |(_, t)| t.len());
        let size = |n: usize| TextSize::try_from(n).map_err(|_| "source too long");
        diagnostics.push(Diagnostic {
            code: match text(d, "code")? {
                "S001" => "S001",
                "S002" => "S002",
                _ => return Err(BAD.into()),
            },
            range: TextRange::at(size(start)?, size(length)?),
            message: text(d, "message")?.to_string(),
        });
    }
    let mut weave = Weave {
        tokens,
        raw,
        next: 0,
        pieces: vec![],
    };
    weave.node(field(answer, "root")?, None, entry)?;
    Ok(image::build(entry, weave.pieces, diagnostics)?)
}
