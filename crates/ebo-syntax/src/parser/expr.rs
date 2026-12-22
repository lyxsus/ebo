use super::{Names, Parser, Result};
use crate::Kind::{self, *};

// Equal left and right binding powers associate to the right.
fn binding(op: Kind) -> Option<(u8, u8)> {
    Some(match op {
        Arrow => (2, 2),
        Implies => (3, 3),
        Pipe => (4, 5),
        Amp => (5, 6),
        Compare | In => (6, 7),
        Range => (7, 8),
        Plus | Minus => (8, 9),
        Star | Slash | At => (9, 10),
        Caret => (11, 10),
        _ => return None,
    })
}

impl Parser<'_> {
    pub(super) fn expr(&mut self, min: u8) -> Result {
        self.nested(|p| p.pratt(min))
    }
    fn pratt(&mut self, min: u8) -> Result {
        if min == 0 && self.at(Name) && self.nth(1) == FatArrow {
            return self.node(Lambda, |p| {
                p.bump();
                p.bump();
                p.expr(0)
            });
        }
        self.trivia();
        let start = self.tree.checkpoint();
        if matches!(self.kind(), Bang | Minus | Plus) {
            self.node(Unary, |p| {
                p.bump();
                p.expr(10)
            })?;
        } else {
            self.postfix()?
        }
        let mut previous = None;
        while let Some((left, right)) = binding(self.kind()) {
            if left < min {
                break;
            }
            if matches!(left, 6 | 7) && previous == Some(left) {
                return self.fail(
                    "comparisons and intervals cannot be chained. Group the operands explicitly",
                );
            }
            self.tree.start_node_at(start, Binary.into());
            self.bump();
            let result = self.expr(right);
            self.tree.finish_node();
            result?;
            previous = Some(left);
        }
        Ok(())
    }
    fn postfix(&mut self) -> Result {
        self.trivia();
        let start = self.tree.checkpoint();
        self.atom()?;
        loop {
            let attached_path =
                self.tokens[self.pos].kind == Path && self.tokens[self.pos].text.starts_with("::");
            if self.at(Scope) || attached_path {
                let projection = self.at(Scope) && self.nth(1) == LBrace;
                self.tree
                    .start_node_at(start, if projection { Projection } else { Select }.into());
                let result = if attached_path {
                    self.bump();
                    Ok(())
                } else {
                    self.bump();
                    if projection {
                        self.projection_fields()
                    } else {
                        self.selector()
                    }
                };
                self.tree.finish_node();
                result?;
                continue;
            }
            let optional = self.at(Question) && self.nth(1) == LBracket;
            if !optional && !matches!(self.kind(), LParen | LBracket) {
                break;
            }
            if optional || self.at(LBracket) {
                self.tree.start_node_at(start, Index.into());
                if optional {
                    self.bump();
                }
                self.bump();
                let result = if self.at(RBracket) {
                    self.fail("expected an index")
                } else {
                    self.comma_list(RBracket, |p| p.expr(0))
                };
                self.tree.finish_node();
                result?;
                continue;
            }
            self.tree.start_node_at(start, Call.into());
            self.bump();
            let result = self.comma_list(RParen, |p| {
                if p.at(Ellipsis) {
                    p.spread()
                } else if p.at(Name) && p.nth(1) == Colon {
                    p.node(NamedArgument, |p| {
                        p.bump();
                        p.bump();
                        p.expr(0)
                    })
                } else {
                    p.expr(0)
                }
            });
            self.tree.finish_node();
            result?;
        }
        Ok(())
    }
    fn atom(&mut self) -> Result {
        match self.kind() {
            Name if self.nth(1) == LBrace && self.significant().next().unwrap().text == "shape" => {
                self.structure(true)
            }
            Name | Path if self.nth(1) == Scope && self.nth(2) != LBrace => {
                self.node(Lookup, |p| {
                    p.bump();
                    p.bump();
                    p.selector()
                })
            }
            Capture if self.patterns == 0 => self.fail("a $capture belongs inside a pattern"),
            Name | Path | Iri | Blank | Capture | Var | Scope => self.node(Reference, |p| {
                p.bump();
                Ok(())
            }),
            ByteLiteral => self.node(Literal, |p| {
                p.bump();
                Ok(())
            }),
            StringLit | Localized | Bool | Number => self.literal(),
            QuoteOpen => self.triple(false),
            // Validate with the ordinary expression parser, keeping the body
            // opaque to name resolution, import discovery and effect analysis.
            ExpressionOpen => self.node(Quotation, |p| {
                p.bump();
                let start = p.pos;
                let outer = std::mem::take(&mut p.tree);
                let patterns = std::mem::take(&mut p.patterns);
                p.tree.start_node(Root.into());
                let parsed = p.expr(0);
                p.trivia();
                p.patterns = patterns;
                p.tree = outer;
                let text: String = p.tokens[start..p.pos].iter().map(|t| t.text).collect();
                p.tree.token(QuotedText.into(), &text);
                parsed?;
                p.expect(ExpressionClose)
            }),
            LParen => self.product(),
            LBracket => self.node(List, |p| {
                p.bump();
                if p.eat(RBracket) {
                    return Ok(());
                }
                p.expr(0)?;
                if p.significant().next().is_some_and(|t| t.text == "for") {
                    let mut names = Names::default();
                    while p.significant().next().is_some_and(|t| t.text == "for") {
                        p.node(Generator, |p| {
                            p.bump();
                            p.bind(&mut names, Name, "generator")?;
                            p.expect(In)?;
                            p.expr(0)
                        })?;
                    }
                    if p.significant().next().is_some_and(|t| t.text == "if") {
                        p.node(Guard, |p| {
                            p.bump();
                            p.expr(0)
                        })?
                    }
                } else {
                    while p.eat(Comma) {
                        p.expr(0)?
                    }
                }
                p.expect(RBracket)
            }),
            LBrace if self.is_shape() => self.structure(false),
            LBrace => self.block(),
            GraphKw => self.node(Graph, |p| {
                p.bump();
                p.graph_body(true)
            }),
            ImportKw => self.node(Import, |p| {
                p.bump();
                p.expect(LParen)?;
                p.expr(0)?;
                p.expect(RParen)
            }),
            PatternKw => {
                self.patterns += 1;
                let result = self.node(Pattern, Self::pattern);
                self.patterns -= 1;
                result
            }
            Invalid => self.fail("invalid character or malformed string"),
            _ => self.fail("expected an expression"),
        }
    }
    pub(super) fn structure(&mut self, named: bool) -> Result {
        self.node(if named { Shape } else { Structure }, |p| {
            if named && !p.at(LBrace) {
                p.bump()
            }
            p.bump();
            loop {
                p.node(ShapeField, |p| {
                    p.reference(false, false)?;
                    p.expect(Colon)?;
                    p.postfix()?;
                    if matches!(p.kind(), Question | Star | Plus) {
                        p.bump()
                    }
                    if named && p.eat(Equal) {
                        p.expr(0)?;
                    }
                    Ok(())
                })?;
                if !p.eat(Semi) {
                    break;
                }
            }
            p.expect(RBrace)
        })
    }
    fn pattern(&mut self) -> Result {
        self.bump();
        self.expect(LParen)?;
        let mut outputs = Names::new();
        self.comma_list(RParen, |p| {
            p.node(Output, |p| {
                p.bind(&mut outputs, Var, "output")?;
                p.annotation()
            })
        })?;
        self.expect(LBrace)?;
        while !matches!(self.kind(), RBrace | Eof) {
            self.fact_or_expr(true)?;
            self.expect(Dot)?;
        }
        self.expect(RBrace)
    }
}
