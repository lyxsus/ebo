//! Syntax trees as data. A tree built elsewhere, such as by the parser
//! written in Ebo or saved beforehand, becomes the same lossless tree that
//! the parser here makes.
use crate::{Diagnostic, Entry, Kind, Parse};
use rowan::{GreenNode, GreenNodeBuilder, GreenNodeData, GreenToken, Language, NodeOrToken};
use std::collections::{HashMap, HashSet};

/// A tree in the order of its source.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Piece {
    Open(Kind),
    Token(Kind, String),
    Close,
}

#[derive(Default)]
struct Builder {
    tree: GreenNodeBuilder<'static>,
    depth: usize,
    roots: usize,
}

impl Builder {
    const OUTSIDE: &str = "a token or a closing outside every node";

    fn open(&mut self, kind: Kind) {
        self.roots += usize::from(self.depth == 0);
        self.depth += 1;
        self.tree.start_node(kind.into());
    }
    fn token(&mut self, kind: Kind, text: &str) -> Result<(), &'static str> {
        if self.depth == 0 {
            return Err(Self::OUTSIDE);
        }
        self.tree.token(kind.into(), text);
        Ok(())
    }
    fn close(&mut self) -> Result<(), &'static str> {
        self.depth = self.depth.checked_sub(1).ok_or(Self::OUTSIDE)?;
        self.tree.finish_node();
        Ok(())
    }
    fn finish(self, entry: Entry, diagnostics: Vec<Diagnostic>) -> Result<Parse, &'static str> {
        if self.depth != 0 || self.roots != 1 {
            return Err("a tree needs exactly one root");
        }
        Ok(Parse {
            entry,
            green: self.tree.finish(),
            diagnostics,
        })
    }
}

/// Build a tree. Every `Open` needs its `Close`, and one node holds the rest.
pub fn build(
    entry: Entry,
    pieces: impl IntoIterator<Item = Piece>,
    diagnostics: Vec<Diagnostic>,
) -> Result<Parse, &'static str> {
    let mut tree = Builder::default();
    for piece in pieces {
        match piece {
            Piece::Open(kind) => tree.open(kind),
            Piece::Token(kind, text) => tree.token(kind, &text)?,
            Piece::Close => tree.close()?,
        }
    }
    tree.finish(entry, diagnostics)
}

const TOKEN: u8 = 255;

/// Write a number in as few bytes as it needs.
pub fn put(out: &mut Vec<u8>, mut n: usize) {
    while n > 127 {
        out.push(n as u8 | 128);
        n >>= 7;
    }
    out.push(n as u8);
}

/// Read a number that `put` wrote.
pub fn take(bytes: &mut &[u8]) -> Option<usize> {
    let mut n = 0;
    for shift in (0..usize::BITS).step_by(7) {
        let (&byte, rest) = bytes.split_first()?;
        *bytes = rest;
        n |= usize::from(byte & 127) << shift;
        if byte < 128 {
            return Some(n);
        }
    }
    None
}

/// The parts of a tree, each once and after its own parts.
#[derive(Default)]
struct Parts {
    out: Vec<u8>,
    known: HashMap<Vec<u8>, usize>,
}

impl Parts {
    fn add(&mut self, part: Vec<u8>) -> usize {
        let next = self.known.len();
        *self.known.entry(part).or_insert_with_key(|part| {
            self.out.extend(part);
            next
        })
    }

    fn node(&mut self, node: &GreenNodeData) -> usize {
        let children: Vec<_> = node
            .children()
            .map(|child| match child {
                NodeOrToken::Node(n) => self.node(n),
                NodeOrToken::Token(t) => {
                    let mut part = vec![TOKEN, t.kind().0 as u8];
                    put(&mut part, t.text().len());
                    part.extend(t.text().as_bytes());
                    self.add(part)
                }
            })
            .collect();
        let mut part = vec![node.kind().0 as u8];
        put(&mut part, children.len());
        for child in children {
            put(&mut part, child);
        }
        self.add(part)
    }
}

/// The bytes of a complete tree. Equal parts stand there once. A token is a
/// marker, its kind, its length and its text. A node is its kind, the number
/// of its children and their positions among the parts. The root comes last.
pub fn encode(parsed: &Parse) -> Vec<u8> {
    let mut parts = Parts::default();
    parts.node(&parsed.green);
    parts.out
}

fn read(mut bytes: &[u8]) -> Option<GreenNode> {
    let kind = |raw: u8| Kind::from_byte(raw).map(rowan::SyntaxKind::from);
    let mut parts: Vec<NodeOrToken<GreenNode, GreenToken>> = vec![];
    while let Some((&first, rest)) = bytes.split_first() {
        bytes = rest;
        let part = if first == TOKEN {
            let (&raw, rest) = bytes.split_first()?;
            bytes = rest;
            let length = take(&mut bytes)?;
            let (text, rest) = bytes.split_at_checked(length)?;
            bytes = rest;
            NodeOrToken::Token(GreenToken::new(kind(raw)?, std::str::from_utf8(text).ok()?))
        } else {
            let count = take(&mut bytes)?;
            let mut children = Vec::with_capacity(count.min(bytes.len()));
            for _ in 0..count {
                children.push(parts.get(take(&mut bytes)?)?.clone());
            }
            NodeOrToken::Node(GreenNode::new(kind(first)?, children))
        };
        parts.push(part);
    }
    parts.pop()?.into_node()
}

/// Read what [`encode`] wrote. Only complete, correct inputs are saved.
pub fn decode(entry: Entry, bytes: &[u8]) -> Result<Parse, &'static str> {
    Ok(Parse {
        entry,
        green: read(bytes).ok_or("not a saved syntax tree")?,
        diagnostics: vec![],
    })
}

/// Some children of the root of a tree.
#[derive(Clone)]
pub struct Slice<'t>(pub &'t Parse, pub std::ops::Range<usize>);

/// Where each child of the root starts, and where the last one ends.
pub fn starts(parsed: &Parse) -> Vec<usize> {
    let mut at = 0;
    let mut starts = vec![0];
    for child in parsed.green.children() {
        at += match child {
            NodeOrToken::Node(n) => usize::from(n.text_len()),
            NodeOrToken::Token(t) => usize::from(t.text_len()),
        };
        starts.push(at);
    }
    starts
}

/// The tree of a program whose statements stand in several trees. Nothing if
/// two of them define one name, which only a parse of the whole reports.
pub fn join(slices: &[Slice<'_>]) -> Option<Parse> {
    let kind = |kind: Kind| rowan::SyntaxKind::from(kind);
    let binding = [
        Kind::Namespace,
        Kind::Definition,
        Kind::Import,
        Kind::Destructure,
        Kind::VocabularyImport,
    ]
    .map(kind);
    let name = kind(Kind::Name);
    let mut names = HashSet::new();
    let mut children = vec![];
    for Slice(parsed, range) in slices {
        for child in parsed.green.children().skip(range.start).take(range.len()) {
            if let NodeOrToken::Node(n) = child
                && binding.contains(&n.kind())
            {
                let tokens = n.children().filter_map(NodeOrToken::into_token);
                // A vocabulary import ends in the prefix, after `from`.
                let mut bound = tokens
                    .take_while(|t| t.kind() != kind(Kind::From))
                    .filter(|t| t.kind() == name)
                    .map(|t| t.text());
                // `::` stands for a namespace without a name. An import and a
                // destructuring bind all their names, and the others one.
                let first = bound.next().unwrap_or("::");
                let many = [Kind::Import, Kind::Destructure, Kind::VocabularyImport]
                    .map(kind)
                    .contains(&n.kind());
                if !names.insert(first) || many && !bound.all(|name| names.insert(name)) {
                    return None;
                }
            }
            children.push(child.to_owned());
        }
    }
    Some(Parse {
        entry: Entry::Program,
        green: GreenNode::new(kind(Kind::Root), children),
        diagnostics: vec![],
    })
}

/// Put the facts of some graphs into a graph of another tree, behind the brace
/// that ends at `at`. Each of `parts` is a statement with one graph, which
/// starts with `head` bytes up to its brace and ends in a line break, a brace
/// and a period. Nothing if one of them has another form.
pub fn fill(whole: &Parse, at: usize, parts: &[(usize, Parse)]) -> Option<Parse> {
    let body = |parsed: &Parse, at: usize| {
        let root = parsed.root();
        let brace = root.token_at_offset(rowan::TextSize::try_from(at).ok()?);
        let brace = brace.left_biased().filter(|t| t.kind() == Kind::LBrace)?;
        let body = brace.parent().filter(|n| n.kind() == Kind::GraphBody)?;
        (usize::from(brace.text_range().end()) == at).then_some((brace, body))
    };
    let mut facts = vec![];
    for (head, parsed) in parts {
        let (brace, inner) = body(parsed, *head)?;
        let last = inner.last_token()?;
        let end = parsed.root().text_range().end();
        if !parsed.diagnostics.is_empty()
            || last.kind() != Kind::RBrace
            || usize::from(last.text_range().end()) + 1 != usize::from(end)
        {
            return None;
        }
        let green = inner.green();
        let mut children = green.children().skip(brace.index() + 1);
        children.next_back()?;
        children
            .next_back()?
            .into_token()
            .filter(|t| t.text() == "\n")?;
        facts.extend(children.map(|child| child.to_owned()));
    }
    let (brace, outer) = body(whole, at)?;
    let next = brace.index() + 1;
    let green = outer.green().splice_children(next..next, facts);
    Some(Parse {
        entry: whole.entry,
        green: outer.replace_with(green),
        diagnostics: whole.diagnostics.clone(),
    })
}

impl Kind {
    pub(crate) fn from_byte(raw: u8) -> Option<Self> {
        (usize::from(raw) < Kind::ALL.len())
            .then(|| crate::Ebo::kind_from_raw(rowan::SyntaxKind(raw.into())))
    }
}
