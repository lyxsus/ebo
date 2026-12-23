use crate::{
    Diagnostic,
    Kind::{self, *},
    Node, Parse, Token, parse,
};
use rowan::{NodeOrToken, WalkEvent};

/// Format only complete inputs. Check the new tree before returning text to
/// either the CLI or an editor. No name resolution or evaluation is involved.
pub fn format(parsed: &Parse) -> Result<String, Diagnostic> {
    if let Some(error) = parsed.diagnostics.first() {
        return Err(error.clone());
    }
    let root = parsed.root();
    let output = layout(&root);
    let after = parse(&output, parsed.entry());
    if !after.diagnostics.is_empty() || !same_syntax(&root, &after.root()) {
        return Err(Diagnostic {
            code: "F001",
            range: root.text_range(),
            message: "formatting would change the syntax tree".into(),
        });
    }
    Ok(output)
}

fn same_syntax(left: &Node, right: &Node) -> bool {
    fn events(root: &Node) -> impl Iterator<Item = (Kind, bool, Option<rowan::GreenToken>)> {
        root.preorder_with_tokens().filter_map(|event| match event {
            WalkEvent::Enter(NodeOrToken::Node(n)) => Some((n.kind(), true, None)),
            WalkEvent::Leave(NodeOrToken::Node(n)) => Some((n.kind(), false, None)),
            WalkEvent::Enter(NodeOrToken::Token(t)) if t.kind() != Space => {
                Some((t.kind(), true, Some(t.green().to_owned())))
            }
            _ => None,
        })
    }
    events(left).eq(events(right))
}

struct Item {
    token: Token,
    parent: Kind,
    breaks: usize,
    expanded: bool,
    /// The value after this arrow starts on its own line.
    wrapped: bool,
}

impl Item {
    fn kind(&self) -> Kind {
        self.token.kind()
    }

    fn attaches_to(&self, previous: &Item) -> bool {
        if self.parent == Quotation && previous.parent == Quotation {
            return true;
        }
        match self.kind() {
            Dot | Comma | Semi | Colon | RParen | RBracket | QuoteClose | Datatype => return true,
            RBrace => {
                return previous.kind() == LBrace
                    || matches!(self.parent, Projection | ProjectionFields);
            }
            Path if self.parent == Select => return true,
            Scope if matches!(self.parent, Projection | ProjectionItem | Select) => return true,
            LBracket | Question if self.parent == Index => return true,
            LParen if matches!(self.parent, Call | Parameters | Pattern | Lookup | Import) => {
                return true;
            }
            Scope
                if matches!(self.parent, Namespace | Lookup)
                    && matches!(previous.kind(), Name | Path) =>
            {
                return true;
            }
            Star | Plus | Question if self.parent == ShapeField => return true,
            _ => (),
        }
        match previous.kind() {
            LParen | LBracket | QuoteOpen | Datatype | Ellipsis => true,
            Scope
                if matches!(
                    previous.parent,
                    Projection | ProjectionItem | Select | Lookup
                ) =>
            {
                true
            }
            LBrace if matches!(previous.parent, Projection | ProjectionFields) => true,
            Plus | Minus | Bang => matches!(previous.parent, Literal | Unary),
            _ => false,
        }
    }
}

// Decide block breaks before emitting whitespace. Propagate multiline child
// blocks outwards so formatting a nested pattern twice yields the same text.
fn items(root: &Node) -> (Vec<Item>, &'static str) {
    let mut items: Vec<Item> = Vec::new();
    let mut opens: Vec<(usize, usize)> = Vec::new();
    let mut breaks = 0;
    let mut width = 0;
    let mut newline = "\n";
    for token in root
        .descendants_with_tokens()
        .filter_map(|e| e.into_token())
    {
        let kind = token.kind();
        if kind == Space {
            let text = token.text();
            if text.contains("\r\n") {
                newline = "\r\n";
            }
            breaks += text.matches(['\r', '\n']).count() - text.matches("\r\n").count();
            continue;
        }
        if breaks > 0
            && let Some(&(i, _)) = opens.last()
        {
            items[i].expanded = true;
        }
        let parent = token.parent().unwrap().kind();
        let mut expanded = false;
        match kind {
            LBrace | LBracket | LParen => opens.push((items.len(), width)),
            RBrace | RBracket | RParen => {
                let (i, start) = opens.pop().unwrap();
                let nonempty = i + 1 < items.len();
                expanded = nonempty
                    && (items[i].expanded
                        || width - start > 88
                        || (kind == RBrace
                            && matches!(parent, Pattern | GraphBody | Block | Choice)));
                items[i].expanded = expanded;
                if expanded && let Some(&(outer, _)) = opens.last() {
                    items[outer].expanded = true;
                }
            }
            _ => (),
        }
        width += token.text().chars().count() + 1;
        items.push(Item {
            token,
            parent,
            breaks,
            expanded,
            wrapped: false,
        });
        breaks = 0;
    }
    wrap_arms(&mut items);
    (items, newline)
}

// A long arm of a choice puts its value below the condition. A value that
// already spans several lines stays next to the arrow.
fn wrap_arms(items: &mut [Item]) {
    let mut arms: Vec<(usize, Option<usize>)> = Vec::new();
    for i in 0..items.len() {
        let kind = items[i].kind();
        let ends = matches!(kind, RBrace | Semi) && items[i].parent == Choice;
        if ends && let Some((start, Some(arrow))) = arms.pop() {
            let arm = start..i;
            let width: usize = arm
                .clone()
                .map(|j| {
                    let gap = usize::from(j > start && !items[j].attaches_to(&items[j - 1]));
                    items[j].token.text().chars().count() + gap
                })
                .sum();
            let single = arm
                .clone()
                .all(|j| !items[j].expanded && items[j].kind() != Comment);
            items[arrow].wrapped = single && width > 88;
        }
        if items[i].parent == Choice {
            match kind {
                LBrace | Semi => arms.push((i + 1, None)),
                FatArrow => arms.last_mut().unwrap().1 = Some(i),
                _ => (),
            }
        }
    }
}

// A source file is a sequence of declarations, not a single dense list.
// Leave one empty line around top-level structural declarations. Imports,
// vocabulary declarations, consecutive scalar bindings and ordinary RDF
// facts stay compact. A leading comment belongs to the following group;
// a same-line comment belongs to the preceding declaration.
fn paragraphs(root: &Node, items: &[Item]) -> Vec<bool> {
    fn structural(node: &Node) -> bool {
        match node.kind() {
            TargetShape | NamedGraph | Graph | Pattern => true,
            Definition => node.descendants().any(|n| {
                matches!(
                    n.kind(),
                    Parameters | Block | Choice | GraphBody | Pattern | Shape
                )
            }),
            _ => false,
        }
    }

    let mut blank = vec![false; items.len()];
    let children: Vec<_> = root.children().collect();
    for pair in children.windows(2) {
        let (previous, next) = (&pair[0], &pair[1]);
        if !structural(previous) && !structural(next) {
            continue;
        }
        let end = previous.text_range().end();
        let start = next.text_range().start();
        let lo = items.partition_point(|item| item.token.text_range().start() < end);
        let hi = items.partition_point(|item| item.token.text_range().start() < start);
        // If this declaration begins with a preceding own-line comment, put
        // the gap before that comment rather than between it and the code.
        let at = (lo..hi)
            .find(|&i| items[i].kind() == Comment && items[i].breaks > 0)
            .unwrap_or(hi);
        if at < items.len() {
            blank[at] = true;
        }
    }
    blank
}

fn layout(root: &Node) -> String {
    let (items, newline) = items(root);
    let blank = paragraphs(root, &items);
    let mut out = String::new();
    let mut groups = Vec::new();
    let mut depth = 0;
    for (i, item) in items.iter().enumerate() {
        let kind = item.kind();
        let closing = matches!(kind, RBrace | RBracket | RParen);
        if closing {
            groups.pop();
            depth -= usize::from(item.expanded);
        }
        if i != 0 {
            let prev = &items[i - 1];
            // After a close, `groups.last()` refers to the parent. A trailing
            // comma belongs to the inner product, even in a multiline parent.
            let separator = !closing
                && matches!(
                    (prev.kind(), groups.last()),
                    (Semi, Some((LBrace, true))) | (Comma, Some((LParen | LBracket, true)))
                );
            let line = if kind == Comment {
                item.breaks > 0 || prev.kind() == Comment
            } else {
                matches!(prev.kind(), Comment | Dot)
                    || (closing && item.expanded)
                    || (matches!(prev.kind(), LBrace | LBracket | LParen) && prev.expanded)
                    || separator
                    || prev.wrapped
            };
            if line {
                out.push_str(newline);
                if blank[i] || (item.breaks > 1 && matches!(prev.kind(), Dot | Comment) && !closing)
                {
                    out.push_str(newline);
                }
                for _ in 0..depth + usize::from(prev.wrapped) {
                    out.push_str("    ");
                }
            } else if kind == Comment || !item.attaches_to(prev) {
                out.push(' ');
            }
        }
        out.push_str(item.token.text());
        if matches!(kind, LBrace | LBracket | LParen) {
            groups.push((kind, item.expanded));
            depth += usize::from(item.expanded);
        }
    }
    if !out.is_empty() {
        out.push_str(newline);
    }
    out
}
