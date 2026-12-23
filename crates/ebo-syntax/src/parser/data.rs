use super::{Parser, Result};
use crate::Kind::*;

impl Parser<'_> {
    pub(super) fn reference(&mut self, pattern: bool, blank: bool) -> Result {
        self.node(Reference, |p| {
            if matches!(p.kind(), Name | Iri | Path)
                || (blank && p.at(Blank))
                || (pattern && matches!(p.kind(), Var | Capture))
            {
                p.bump();
                Ok(())
            } else {
                p.fail("expected an RDF reference")
            }
        })
    }
    pub(super) fn graph_body(&mut self, allow_spread: bool) -> Result {
        self.node(GraphBody, |p| {
            p.expect(LBrace)?;
            while !matches!(p.kind(), RBrace | Eof) {
                if allow_spread && p.at(Ellipsis) {
                    p.spread()?
                } else {
                    p.fact(false)?
                }
                p.expect(Dot)?
            }
            p.expect(RBrace)
        })
    }
    pub(super) fn starts_fact(&self, pattern: bool) -> bool {
        let is_subject = matches!(self.kind(), Name | Path | Iri | Blank)
            || (pattern && matches!(self.kind(), Var | Capture));
        let tail = matches!(self.nth(1), Colon | LBrace | Name | Path | Iri)
            || (pattern && matches!(self.nth(1), Var | Capture));
        is_subject && tail && !self.starts_choice()
    }
    pub(super) fn fact_or_expr(&mut self, pattern: bool) -> Result {
        if self.starts_fact(pattern) {
            self.fact(pattern)
        } else {
            self.expr(0)
        }
    }
    pub(super) fn fact(&mut self, pattern: bool) -> Result {
        self.node(Fact,|p|{
            p.reference(pattern,true)?;
            if p.eat(Colon) {
                p.reference(pattern,false)?;
                while p.eat(Comma) {p.reference(pattern,false)?}
                if p.at(LBrace) {p.fields(pattern,false)?}
                Ok(())
            } else if p.at(LBrace) {
                p.fields(pattern,false)
            } else {
                p.reference(pattern,false)?;
                if p.at(LBrace) {return p.fail("expected an object. Insert ':' before a class or put a blank object inside a field")}
                p.object(pattern,false,false)
            }
        })
    }
    fn fields(&mut self, pattern: bool, anonymous: bool) -> Result {
        self.node(if anonymous { Anonymous } else { Fields }, |p| {
            p.bump();
            if anonymous && p.eat(RBrace) {
                return Ok(());
            }
            loop {
                p.node(Field, |p| {
                    p.reference(pattern, false)?;
                    p.object(pattern, true, false)?;
                    while p.eat(Comma) {
                        p.object(pattern, true, false)?
                    }
                    Ok(())
                })?;
                if !p.eat(Semi) {
                    break;
                }
            }
            if !p.at(RBrace) {
                return p.fail("expected ',' between values, ';' between properties or '}'");
            }
            p.expect(RBrace)
        })
    }
    fn object(&mut self, pattern: bool, anonymous: bool, quoted: bool) -> Result {
        match self.kind() {
            LBrace if anonymous => self.fields(pattern, true),
            LBracket if !quoted => self.node(Collection, |p| {
                p.bump();
                p.comma_list(RBracket, |p| p.object(pattern, true, false))
            }),
            QuoteOpen => self.triple(pattern),
            StringLit | Localized | Number | Bool | Plus | Minus => self.literal(),
            _ => self.reference(pattern, true),
        }
    }
    pub(super) fn triple(&mut self, pattern: bool) -> Result {
        self.node(Triple, |p| {
            p.bump();
            p.reference(pattern, true)?;
            p.reference(pattern, false)?;
            p.object(pattern, false, true)?;
            p.expect(QuoteClose)
        })
    }
    pub(super) fn literal(&mut self) -> Result {
        self.node(Literal, |p| {
            let kind = p.kind();
            p.bump();
            if kind == StringLit && p.eat(Datatype) {
                p.reference(false, false)?
            }
            if matches!(kind, Plus | Minus) {
                p.expect(Number)?
            }
            Ok(())
        })
    }
}
