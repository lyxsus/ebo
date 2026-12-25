//! The parser written in Ebo, started from saved syntax trees of its own
//! sources, so that running it needs no other parser.
//
// `ebo_syntax::parse` and `ebo_syntax::is_name` are declared there and defined
// here, because the evaluator that runs them sits above that crate.
use crate::program::{Fields, Near, Value, fast::Shipped};
use ebo_modules::{Program, Source};
use ebo_syntax::{
    Diagnostic, Entry, Kind, NodeOrToken, Parse, TextRange, TextSize, WalkEvent,
    image::{self, Piece},
};
#[cfg(not(target_family = "wasm"))]
use std::{
    cell::RefCell,
    sync::mpsc::{Receiver, Sender, channel},
};

const SHIPPED: [(&str, &[u8]); 48] = [
    ("lexer.ebo", include_bytes!("boot/lexer.tree")),
    ("parser.ebo", include_bytes!("boot/parser.tree")),
    ("format.ebo", include_bytes!("boot/format.tree")),
    ("editor.ebo", include_bytes!("boot/editor.tree")),
    ("print.ebo", include_bytes!("boot/print.tree")),
    ("report.ebo", include_bytes!("boot/report.tree")),
    ("package.ebo", include_bytes!("boot/package.tree")),
    ("calls.ebo", include_bytes!("boot/calls.tree")),
    ("names.ebo", include_bytes!("boot/names.tree")),
    ("lock.ebo", include_bytes!("boot/lock.tree")),
    ("sources.ebo", include_bytes!("boot/sources.tree")),
    ("project.ebo", include_bytes!("boot/project.tree")),
    ("resolve.ebo", include_bytes!("boot/resolve.tree")),
    ("packages.ebo", include_bytes!("boot/packages.tree")),
    ("actors.ebo", include_bytes!("boot/actors.tree")),
    ("limit.ebo", include_bytes!("boot/limit.tree")),
    ("stream.ebo", include_bytes!("boot/stream.tree")),
    ("session.ebo", include_bytes!("boot/session.tree")),
    ("model.ebo", include_bytes!("boot/model.tree")),
    ("neural.ebo", include_bytes!("boot/neural.tree")),
    ("play.ebo", include_bytes!("boot/play.tree")),
    ("plan.ebo", include_bytes!("boot/plan.tree")),
    ("skill.ebo", include_bytes!("boot/skill.tree")),
    ("apply.ebo", include_bytes!("boot/apply.tree")),
    ("inspect.ebo", include_bytes!("boot/inspect.tree")),
    ("reflect.ebo", include_bytes!("boot/reflect.tree")),
    ("parallel.ebo", include_bytes!("boot/parallel.tree")),
    ("discover.ebo", include_bytes!("boot/discover.tree")),
    ("synthesize.ebo", include_bytes!("boot/synthesize.tree")),
    ("trace.ebo", include_bytes!("boot/trace.tree")),
    ("tools.ebo", include_bytes!("boot/tools.tree")),
    ("commands.ebo", include_bytes!("boot/commands.tree")),
    ("generate.ebo", include_bytes!("boot/generate.tree")),
    ("choices.ebo", include_bytes!("boot/choices.tree")),
    ("cluster.ebo", include_bytes!("boot/cluster.tree")),
    ("http.ebo", include_bytes!("boot/http.tree")),
    ("db.ebo", include_bytes!("boot/db.tree")),
    ("functions.ebo", include_bytes!("boot/functions.tree")),
    ("revisions.ebo", include_bytes!("boot/revisions.tree")),
    ("maintain.ebo", include_bytes!("boot/maintain.tree")),
    ("process.ebo", include_bytes!("boot/process.tree")),
    ("grants.ebo", include_bytes!("boot/grants.tree")),
    ("io.ebo", include_bytes!("boot/io.tree")),
    ("steps.ebo", include_bytes!("boot/steps.tree")),
    ("state.ebo", include_bytes!("boot/state.tree")),
    ("shacl.ebo", include_bytes!("boot/shacl.tree")),
    ("rules.ebo", include_bytes!("boot/rules.tree")),
    ("sparql.ebo", include_bytes!("boot/sparql.tree")),
];

/// A program that ships with Ebo. Parsing the larger ones takes seconds, so
/// they use their saved trees. A source that has no tree of its own text is
/// parsed as any other.
pub(crate) fn shipped(name: &str, text: &str) -> Source {
    SHIPPED
        .iter()
        .find(|(known, _)| *known == name)
        .and_then(|(_, bytes)| image::decode(Entry::Program, bytes).ok())
        .filter(|tree| tree.root().text() == text)
        .map_or_else(
            || Source::new(name, text),
            |tree| Source::parsed(name, text, tree),
        )
}

/// The same without comparing the texts, for what most runs load. The test
/// `the_parser_rebuilds_the_trees_it_starts_from` compares them.
pub(super) fn saved(name: &str, text: &str) -> Result<Source, String> {
    let known = SHIPPED.iter().find(|(known, _)| *known == name);
    let (_, bytes) = known.ok_or("no saved tree")?;
    let tree = image::decode(Entry::Program, bytes)?;
    Ok(Source::parsed(name, text, tree))
}

/// Link one of the tools beside this file from its saved trees.
pub(super) fn link(name: &str, text: &str) -> Program {
    saved(name, text)
        .and_then(|root| {
            Program::link(root, |_, path| match path {
                "src::lexer" => saved("lexer.ebo", super::LEXER),
                "src::parser" => saved("parser.ebo", super::PARSER),
                "src::print" => saved("print.ebo", super::PRINT),
                "src::grants" => saved("grants.ebo", super::GRANTS),
                "src::revisions" => saved("revisions.ebo", super::REVISIONS),
                "src::functions" => saved("functions.ebo", super::FUNCTIONS),
                "src::calls" => saved("calls.ebo", super::CALLS),
                "src::names" => saved("names.ebo", super::NAMES),
                "src::lock" => saved("lock.ebo", super::LOCK),
                "src::sources" => saved("sources.ebo", super::SOURCES),
                "src::project" => saved("project.ebo", super::PROJECT),
                "src::resolve" => saved("resolve.ebo", super::RESOLVE),
                "src::package" => saved("package.ebo", super::PACKAGE),
                "src::steps" => saved("steps.ebo", super::STEPS),
                "src::choices" => saved("choices.ebo", super::CHOICES),
                _ => Err(format!("unsupported embedded dependency {path}")),
            })
            .map_err(|e| e.to_string())
        })
        .unwrap_or_else(|e| panic!("{name} does not load: {e}"))
}

/// Link a tool that another program ships as its source.
pub(super) fn external(name: &str, text: &str) -> Result<Program, String> {
    Program::link(super::shipped(name, text), |_, path| match path {
        "src::steps" => saved("steps.ebo", super::STEPS),
        _ => Err(format!("unsupported embedded dependency {path}")),
    })
    .map_err(|e| e.to_string())
}

/// Stands for all that decides which tree a source gets, besides the code of
/// this file.
#[cfg(not(target_family = "wasm"))]
pub(super) const PARSED_BY: u64 = {
    let mut sum = fingerprint(0, include_bytes!("boot/lexer.tree"));
    sum = fingerprint(sum, include_bytes!("boot/parser.tree"));
    sum = fingerprint(sum, include_bytes!("boot/parser.code"));
    fingerprint(sum, env!("CARGO_PKG_VERSION").as_bytes())
};

#[cfg(not(target_family = "wasm"))]
const fn fingerprint(sum: u64, bytes: &[u8]) -> u64 {
    let mut sum = sum ^ 0xcbf2_9ce4_8422_2325;
    let mut i = 0;
    while i < bytes.len() {
        sum = (sum ^ bytes[i] as u64).wrapping_mul(0x0100_0000_01b3);
        i += 1;
    }
    sum
}

fn program() -> Shipped {
    Shipped::saved(include_bytes!("boot/parser.code"), || {
        link("parser.ebo", super::PARSER)
    })
}

fn run(program: &Shipped, source: &str, entry: Entry) -> Parse {
    let arguments = vec![
        Value::String(source.into()),
        Value::String(format!("{entry:?}").into()),
    ];
    program
        .call("parse", arguments)
        .map_err(|e| e.to_string())
        .and_then(|answer| tree(&answer, entry))
        .unwrap_or_else(|failure| unparsed(source, entry, &failure))
}

/// The tree for a source the parser gave up on: all of it, as one error.
fn unparsed(source: &str, entry: Entry, failure: &str) -> Parse {
    let pieces = [
        Piece::Open(Kind::Root),
        Piece::Open(Kind::Error),
        Piece::Token(Kind::Invalid, source.into()),
        Piece::Close,
        Piece::Close,
    ];
    let end = TextSize::try_from(source.len()).unwrap_or_default();
    let diagnostic = Diagnostic {
        code: "S002",
        range: TextRange::up_to(end),
        message: format!("cannot parse this source: {failure}"),
    };
    image::build(entry, pieces, vec![diagnostic]).expect("a single error is a tree")
}

enum Job {
    Parse(String, Entry),
    IsName(String),
}
enum Answer {
    Parse(Parse),
    IsName(bool),
}

fn answer(program: &Shipped, job: Job) -> Answer {
    match job {
        Job::Parse(source, entry) => Answer::Parse(run(program, &source, entry)),
        Job::IsName(text) => Answer::IsName(matches!(
            program.call("isName", vec![Value::String(text.into())]),
            Ok(Value::Bool(true))
        )),
    }
}

#[cfg(not(target_family = "wasm"))]
type Request = (Job, Sender<Answer>);

/// Parsers of one calling thread at most. Each takes about 5 MB.
#[cfg(not(target_family = "wasm"))]
const PARSERS: usize = 4;
/// Starting another parser takes as long as parsing this many bytes.
#[cfg(not(target_family = "wasm"))]
const START: usize = 1000;

#[cfg(not(target_family = "wasm"))]
thread_local! {
    static WORKERS: RefCell<Vec<Sender<Request>>> = const { RefCell::new(Vec::new()) };
}

/// Hand a job to one of the parsers of the calling thread. Each has a stack
/// deep enough for any nesting the parser accepts.
#[cfg(not(target_family = "wasm"))]
fn begin(worker: usize, job: Job) -> Receiver<Answer> {
    let (reply, result) = channel();
    WORKERS.with_borrow_mut(|workers| {
        while workers.len() <= worker {
            let (send, receive) = channel::<Request>();
            std::thread::Builder::new()
                .name("ebo-parser".into())
                .stack_size(256 << 20)
                .spawn(move || {
                    let program = program();
                    for (job, reply) in receive {
                        let _ = reply.send(answer(&program, job));
                    }
                })
                .expect("the parser thread starts");
            workers.push(send);
        }
        let sent = workers[worker].send((job, reply));
        sent.expect("the parser thread runs");
    });
    result
}

#[cfg(not(target_family = "wasm"))]
fn ask(job: Job) -> Answer {
    begin(0, job).recv().expect("the parser answers")
}

/// Give each source to the parser that finishes it first, long ones first.
#[cfg(not(target_family = "wasm"))]
pub(super) fn all(sources: &[&str], entry: Entry) -> Vec<Parse> {
    let running = WORKERS.with_borrow(|workers| workers.len());
    let mut busy: Vec<_> = (0..parsers())
        .map(|i| if i < running { 0 } else { START })
        .collect();
    let mut order: Vec<_> = (0..sources.len()).collect();
    order.sort_by_key(|&i| std::cmp::Reverse(sources[i].len()));
    let mut answers: Vec<_> = sources.iter().map(|_| None).collect();
    for i in order {
        let worker = (0..busy.len()).min_by_key(|&w| busy[w]).unwrap_or(0);
        busy[worker] += sources[i].len();
        answers[i] = Some(begin(worker, Job::Parse(sources[i].into(), entry)));
    }
    let parsed = answers.into_iter().flatten().map(|answer| {
        match answer.recv().expect("the parser answers") {
            Answer::Parse(parsed) => parsed,
            Answer::IsName(_) => unreachable!("a parse answers a parse"),
        }
    });
    parsed.collect()
}

#[cfg(not(target_family = "wasm"))]
pub(super) fn parsers() -> usize {
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
    cores.min(PARSERS)
}

#[cfg(not(target_family = "wasm"))]
#[unsafe(no_mangle)]
fn ebo_parse_all(sources: &[&str], entry: Entry) -> Vec<Parse> {
    super::trees::parse(sources, entry, |texts| all(texts, entry))
}

#[cfg(target_family = "wasm")]
#[unsafe(no_mangle)]
fn ebo_parse_all(sources: &[&str], entry: Entry) -> Vec<Parse> {
    let parse = |source: &&str| ebo_parse_source(source, entry);
    sources.iter().map(parse).collect()
}

#[cfg(target_family = "wasm")]
fn ask(job: Job) -> Answer {
    thread_local! {
        static PROGRAM: Shipped = program();
    }
    PROGRAM.with(|program| answer(program, job))
}

#[unsafe(no_mangle)]
fn ebo_parse_source(source: &str, entry: Entry) -> Parse {
    #[cfg(not(target_family = "wasm"))]
    if entry == Entry::Program {
        let mut parsed = ebo_parse_all(&[source], entry);
        return parsed.pop().expect("a tree for each source");
    }
    match ask(Job::Parse(source.into(), entry)) {
        Answer::Parse(parsed) => parsed,
        Answer::IsName(_) => unreachable!("a parse answers a parse"),
    }
}

#[unsafe(no_mangle)]
fn ebo_is_name(text: &str) -> bool {
    matches!(ask(Job::IsName(text.into())), Answer::IsName(true))
}

const BAD: &str = "the parser returned an unexpected value";

/// A field by its name. The records of one kind keep it in the same place.
struct Field(&'static str, Near);
impl Field {
    fn new(name: &'static str) -> Self {
        Self(name, Near::default())
    }
    fn of<'a>(&self, value: &'a Value) -> Result<&'a Value, String> {
        match value {
            Value::Record(fields) => fields.near(self.0, &self.1).ok_or_else(|| BAD.into()),
            _ => Err(BAD.into()),
        }
    }
}

fn field<'a>(value: &'a Value, name: &'static str) -> Result<&'a Value, String> {
    Field::new(name).of(value)
}
fn list(value: &Value) -> Result<&[Value], String> {
    match value {
        Value::List(items) => Ok(items),
        _ => Err(BAD.into()),
    }
}
fn text(value: &Value) -> Result<&str, String> {
    match value {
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
    name: Field,
    at: Field,
    kids: Field,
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
        let name = text(self.name.of(node)?)?;
        let at = number(self.at.of(node)?)?;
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
                let end = number(list(self.kids.of(node)?)?.first().ok_or(BAD)?)?;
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
                for child in list(self.kids.of(node)?)? {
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
    let (kind, body) = (Field::new("kind"), Field::new("text"));
    for token in list(field(answer, "tokens")?)? {
        let kind = Kind::named(text(kind.of(token)?)?).ok_or(BAD)?;
        tokens.push((kind, text(body.of(token)?)?.to_string()));
    }
    let mut starts = vec![0];
    for (_, text) in &tokens {
        starts.push(starts[starts.len() - 1] + text.len());
    }
    let raw = list(field(answer, "raw")?)?
        .iter()
        .map(number)
        .collect::<Result<Vec<_>, _>>()?;
    let mut diagnostics = vec![];
    for d in list(field(answer, "diagnostics")?)? {
        let at = *raw.get(number(field(d, "token")?)?).ok_or(BAD)?;
        let start = *starts.get(at).ok_or(BAD)?;
        // A name bound twice by `::` marks its whole statement.
        let length = tokens.get(at).map_or(0, |(_, t)| t.len());
        let size = |n: usize| TextSize::try_from(n).map_err(|_| "source too long");
        diagnostics.push(Diagnostic {
            code: match text(field(d, "code")?)? {
                "S001" => "S001",
                "S002" => "S002",
                _ => return Err(BAD.into()),
            },
            range: TextRange::at(size(start)?, size(length)?),
            message: text(field(d, "message")?)?.to_string(),
        });
    }
    let mut weave = Weave {
        tokens,
        raw,
        next: 0,
        pieces: vec![],
        name: Field::new("node"),
        at: Field::new("at"),
        kids: Field::new("kids"),
    };
    weave.node(field(answer, "root")?, None, entry)?;
    Ok(image::build(entry, weave.pieces, diagnostics)?)
}

/// What `parse` in `parser.ebo` answers for a tree without mistakes. Quoted
/// text is a single token here.
pub(super) fn value(parsed: &Parse) -> Value {
    fn node(name: &'static str, at: usize, kids: Vec<Value>) -> Value {
        Value::Record(Fields::few([
            ("node", Value::String(name.into())),
            ("at", Value::Integer(at as i64)),
            ("kids", Value::List(kids.into())),
        ]))
    }
    let (mut tokens, mut raw) = (vec![], vec![]);
    let mut open = vec![vec![]];
    let mut position = 0;
    for step in parsed.root().preorder_with_tokens() {
        let made = match step {
            WalkEvent::Enter(NodeOrToken::Node(_)) => {
                open.push(vec![]);
                continue;
            }
            WalkEvent::Leave(NodeOrToken::Node(n)) => {
                node(n.kind().name(), 0, open.pop().unwrap_or_default())
            }
            WalkEvent::Enter(NodeOrToken::Token(t)) => {
                let (at, kind) = (tokens.len(), t.kind());
                let start = position;
                position += t.text().chars().count();
                let known = if kind == Kind::PubKw {
                    Kind::Name
                } else {
                    kind
                };
                tokens.push(Value::Record(Fields::few([
                    ("kind", Value::String(known.name().into())),
                    ("text", Value::String(t.text().into())),
                    ("start", Value::Integer(start as i64)),
                    ("end", Value::Integer(position as i64)),
                ])));
                if matches!(kind, Kind::Space | Kind::Comment) {
                    continue;
                }
                raw.push(Value::Integer(at as i64));
                match kind {
                    Kind::QuotedText => node("QuotedText", at, vec![Value::Integer(at as i64 + 1)]),
                    Kind::PubKw => node("PubKw", raw.len() - 1, vec![]),
                    _ => node("", raw.len() - 1, vec![]),
                }
            }
            WalkEvent::Leave(NodeOrToken::Token(_)) => continue,
        };
        open.last_mut().expect("a node around it").push(made);
    }
    raw.push(Value::Integer(tokens.len() as i64));
    Value::Record(Fields::few([
        (
            "root",
            open.pop()
                .and_then(|mut roots| roots.pop())
                .unwrap_or(Value::Null),
        ),
        ("tokens", Value::List(tokens.into())),
        ("raw", Value::List(raw.into())),
        ("diagnostics", Value::List(vec![].into())),
    ]))
}
