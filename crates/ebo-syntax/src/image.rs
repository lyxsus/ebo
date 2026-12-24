//! Syntax trees as data. A tree built elsewhere, such as by the parser
//! written in Ebo or saved beforehand, becomes the same lossless tree that
//! the parser here makes.
use crate::{Diagnostic, Entry, Kind, Node, Parse};
use rowan::{GreenNodeBuilder, Language, NodeOrToken, WalkEvent};

/// A tree in the order of its source.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Piece {
    Open(Kind),
    Token(Kind, String),
    Close,
}

/// Build a tree. Every `Open` needs its `Close`, and one node holds the rest.
pub fn build(
    entry: Entry,
    pieces: impl IntoIterator<Item = Piece>,
    diagnostics: Vec<Diagnostic>,
) -> Result<Parse, &'static str> {
    let mut tree = GreenNodeBuilder::new();
    let (mut depth, mut roots) = (0usize, 0usize);
    for piece in pieces {
        match piece {
            Piece::Open(kind) => {
                roots += usize::from(depth == 0);
                depth += 1;
                tree.start_node(kind.into());
            }
            Piece::Token(kind, text) if depth > 0 => tree.token(kind.into(), &text),
            Piece::Close if depth > 0 => {
                depth -= 1;
                tree.finish_node();
            }
            _ => return Err("a token or a closing outside every node"),
        }
    }
    if depth != 0 || roots != 1 {
        return Err("a tree needs exactly one root");
    }
    Ok(Parse {
        entry,
        green: tree.finish(),
        diagnostics,
    })
}

fn pieces(root: &Node) -> impl Iterator<Item = Piece> {
    root.preorder_with_tokens().filter_map(|event| match event {
        WalkEvent::Enter(NodeOrToken::Node(n)) => Some(Piece::Open(n.kind())),
        WalkEvent::Enter(NodeOrToken::Token(t)) => {
            Some(Piece::Token(t.kind(), t.text().to_string()))
        }
        WalkEvent::Leave(NodeOrToken::Node(_)) => Some(Piece::Close),
        WalkEvent::Leave(NodeOrToken::Token(_)) => None,
    })
}

const CLOSE: u8 = 255;
const TOKEN: u8 = 254;

/// The bytes of a complete tree: each node is its kind, its content and a
/// closing byte. Each token is a marker, its kind, its length and its text.
pub fn encode(parsed: &Parse) -> Vec<u8> {
    let mut out = vec![];
    for piece in pieces(&parsed.root()) {
        match piece {
            Piece::Open(kind) => out.push(kind as u8),
            Piece::Close => out.push(CLOSE),
            Piece::Token(kind, text) => {
                out.extend([TOKEN, kind as u8]);
                out.extend((text.len() as u32).to_le_bytes());
                out.extend(text.as_bytes());
            }
        }
    }
    out
}

/// Read what [`encode`] wrote. Only complete, correct inputs are saved.
pub fn decode(entry: Entry, mut bytes: &[u8]) -> Result<Parse, &'static str> {
    const BAD: &str = "not a saved syntax tree";
    let kind = |raw: u8| Kind::from_byte(raw).ok_or(BAD);
    let mut found = vec![];
    while let Some((&first, rest)) = bytes.split_first() {
        bytes = rest;
        found.push(match first {
            CLOSE => Piece::Close,
            TOKEN => {
                let (&raw, rest) = bytes.split_first().ok_or(BAD)?;
                let (length, rest) = rest.split_first_chunk().ok_or(BAD)?;
                let length = u32::from_le_bytes(*length) as usize;
                let text = rest.get(..length).ok_or(BAD)?;
                bytes = &rest[length..];
                let text = std::str::from_utf8(text).map_err(|_| BAD)?;
                Piece::Token(kind(raw)?, text.to_string())
            }
            raw => Piece::Open(kind(raw)?),
        });
    }
    build(entry, found, vec![])
}

impl Kind {
    pub(crate) fn from_byte(raw: u8) -> Option<Self> {
        (usize::from(raw) < Kind::ALL.len())
            .then(|| crate::Ebo::kind_from_raw(rowan::SyntaxKind(raw.into())))
    }
}
