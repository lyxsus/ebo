use super::{Names, Parser, Result};
use crate::{Entry, Kind::*};

impl Parser<'_> {
    fn public_modifier(&self) -> bool {
        self.at(Name)
            && self.significant().next().unwrap().text == "pub"
            && match self.nth(1) {
                Ellipsis => true,
                LBrace => self.nth(2) == Name && matches!(self.nth(3), Comma | RBrace),
                Name => matches!(self.nth(2), LParen | Colon | Equal | Scope),
                _ => false,
            }
    }
    pub(super) fn starts_declaration(&self) -> bool {
        self.at(Ellipsis)
            || self.public_modifier()
            || (self.at(LBrace)
                && self.nth(1) == Name
                && (self.nth(2) == Comma || (self.nth(2) == RBrace && self.nth(3) == Equal)))
    }
    pub(super) fn declaration(&mut self) -> Result {
        let public = self.public_modifier();
        if public {
            self.trivia();
            self.tree.token(PubKw.into(), self.tokens[self.pos].text);
            self.pos += 1;
        }
        if self.at(Ellipsis) {
            return self.node(Open, |p| {
                p.bump();
                p.expr(0)
            });
        }
        if self.at(LBrace) {
            let expose = public
                && self
                    .significant()
                    .skip_while(|t| t.kind != RBrace)
                    .nth(1)
                    .is_some_and(|t| t.kind != Equal);
            return self.node(if expose { Expose } else { Destructure }, |p| {
                p.label_list()?;
                if expose {
                    return Ok(());
                }
                p.expect(Equal)?;
                p.expr(0)
            });
        }
        if self.at(Name) && self.nth(1) == Scope && self.nth(2) == Equal {
            return self.namespace();
        }
        self.definition()
    }
    pub(super) fn projection_fields(&mut self) -> Result {
        self.expect(LBrace)?;
        let mut labels = Names::new();
        loop {
            self.node(ProjectionItem, |p| {
                p.bind(&mut labels, Name, "selector")?;
                if p.eat(Colon) {
                    if !matches!(p.kind(), Name | Path) {
                        return p.fail("expected a relative projection path");
                    }
                    p.bump();
                }
                if p.eat(Scope) {
                    p.node(ProjectionFields, Self::projection_fields)?
                }
                Ok(())
            })?;
            if !self.eat(Comma) {
                break;
            }
        }
        self.expect(RBrace)
    }
    pub(super) fn label_list(&mut self) -> Result {
        self.expect(LBrace)?;
        let mut labels = Names::new();
        loop {
            self.bind(&mut labels, Name, "selector")?;
            if !self.eat(Comma) {
                break;
            }
        }
        self.expect(RBrace)
    }
    pub(super) fn selector(&mut self) -> Result {
        match self.kind() {
            StringLit => self.node(Literal, |p| p.expect(StringLit)),
            Iri => self.reference(false, false),
            _ => {
                self.expect(LParen)?;
                self.expr(0)?;
                self.expect(RParen)
            }
        }
    }
    pub(super) fn spread(&mut self) -> Result {
        self.node(Spread, |p| {
            p.bump();
            p.expr(0)
        })
    }
    pub(super) fn product(&mut self) -> Result {
        self.trivia();
        let start = self.tree.checkpoint();
        self.bump();
        let (mut named, mut positional, mut spread, mut comma) = (false, false, false, false);
        let mut labels = Names::new();
        while !self.at(RParen) {
            if self.at(Ellipsis) {
                self.spread()?;
                spread = true;
            } else if self.at(Name) && self.nth(1) == Colon {
                named = true;
                self.node(NamedArgument, |p| {
                    p.bind(&mut labels, Name, "field")?;
                    p.expect(Colon)?;
                    p.expr(0)
                })?;
            } else {
                positional = true;
                self.expr(0)?;
            }
            if named && positional {
                return self.fail("cannot mix named and positional fields in one product");
            }
            if !self.eat(Comma) {
                break;
            }
            comma = true;
        }
        self.expect(RParen)?;
        let kind = if named {
            Record
        } else if positional && !comma && !spread {
            Group
        } else {
            Tuple
        };
        self.tree.start_node_at(start, kind.into());
        self.tree.finish_node();
        Ok(())
    }
    // The first field can be a shape constraint, an annotated local binding,
    // or an RDF assertion. Only the latter two end in a statement separator.
    pub(super) fn is_shape(&self) -> bool {
        if !matches!(self.nth(1), Name | Path | Iri) || self.nth(2) != Colon {
            return false;
        }
        let mut depth = 0usize;
        for t in self.significant().skip(1) {
            match t.kind {
                LBrace | LParen | LBracket => depth += 1,
                RBrace | RParen | RBracket if depth == 0 => break,
                RBrace | RParen | RBracket => depth -= 1,
                Dot | Equal if depth == 0 => return false,
                Semi if depth == 0 => break,
                _ => (),
            }
        }
        true
    }
    pub(super) fn block(&mut self) -> Result {
        self.node(Block, |p| {
            p.expect(LBrace)?;
            let mut public = false;
            while !matches!(p.kind(), RBrace | Eof) {
                public |= p.public_modifier();
                if p.starts_declaration()
                    || p.has_definition_head()
                    || p.starts_fact(false)
                    || matches!(
                        (p.kind(), p.nth(1)),
                        (NamespaceKw, _)
                            | (Scope, Equal)
                            | (ImportKw, LBrace | StringLit)
                            | (GraphKw, Name | Path | Iri | Blank)
                    )
                    || (p.at(Name) && p.nth(1) == Scope && p.nth(2) == Equal)
                {
                    p.statement(Entry::Program)?;
                    p.expect(Dot)?;
                } else {
                    if public {
                        return p.fail("a public namespace cannot also return an expression");
                    }
                    p.node(ResultExpr, |p| p.expr(0))?;
                    if p.at(Dot) {
                        return p.fail("remove the period after the block result");
                    }
                    break;
                }
            }
            p.expect(RBrace)
        })
    }
}
