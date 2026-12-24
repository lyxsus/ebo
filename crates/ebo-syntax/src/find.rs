//! Search a tree without a cursor for every node in it.
use crate::{Ebo, Kind, Node};
use rowan::{GreenNodeData, Language, NodeOrToken, TextRange, TextSize};

/// A node of the tree as stored, which knows neither its place nor its parent.
#[derive(Clone, Copy)]
pub struct Plain<'a>(&'a GreenNodeData);

impl<'a> Plain<'a> {
    pub fn kind(self) -> Kind {
        Ebo::kind_from_raw(self.0.kind())
    }

    /// The text of the first token.
    pub fn start(self) -> Option<&'a str> {
        let mut node = self.0;
        loop {
            match node.children().next()? {
                NodeOrToken::Node(n) => node = n,
                NodeOrToken::Token(t) => return Some(t.text()),
            }
        }
    }
}

struct Search<W, D> {
    wanted: W,
    descend: D,
    /// The nodes around the current one, with a cursor where one was needed.
    around: Vec<(TextRange, Option<Node>)>,
    found: Vec<Node>,
}

impl<W: Fn(Plain) -> bool, D: Fn(Kind) -> bool> Search<W, D> {
    fn inside(&mut self, node: &GreenNodeData, mut at: TextSize) {
        for child in node.children() {
            let range = TextRange::at(at, child.text_len());
            at = range.end();
            let NodeOrToken::Node(child) = child else {
                continue;
            };
            self.around.push((range, None));
            if (self.wanted)(Plain(child)) {
                let node = self.cursor(self.around.len() - 1);
                self.found.push(node);
            }
            if (self.descend)(Plain(child).kind()) {
                self.inside(child, range.start());
            }
            self.around.pop();
        }
    }

    fn cursor(&mut self, at: usize) -> Node {
        if let Some(node) = &self.around[at].1 {
            return node.clone();
        }
        let parent = self.cursor(at - 1);
        let range = self.around[at].0;
        let node = parent
            .child_or_token_at_range(range)
            .and_then(NodeOrToken::into_node)
            .filter(|n| n.text_range() == range && !range.is_empty())
            // Empty nodes share their place, but none of them has children.
            .or_else(|| parent.children().find(|n| n.text_range() == range))
            .expect("the tree has this node");
        self.around[at].1 = Some(node.clone());
        node
    }
}

/// The wanted nodes below `root` in the order of the source. The search looks
/// inside the nodes whose kind passes `descend`.
pub fn find(
    root: &Node,
    wanted: impl Fn(Plain) -> bool,
    descend: impl Fn(Kind) -> bool,
) -> Vec<Node> {
    let mut search = Search {
        wanted,
        descend,
        around: vec![(root.text_range(), Some(root.clone()))],
        found: vec![],
    };
    search.inside(&root.green(), root.text_range().start());
    search.found
}
