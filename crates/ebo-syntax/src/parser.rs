mod data;
mod expr;
mod scopes;

use crate::{
    Diagnostic, Entry,
    Kind::{self, *},
    Node, Parse, TextRange, TextSize,
    lexer::{Lexeme, lex},
};
use rowan::GreenNodeBuilder;
use std::collections::HashSet;

type Result = std::result::Result<(), ()>;
type Names<'s> = HashSet<&'s str>;

pub fn parse(source: &str, entry: Entry) -> Parse {
    let mut p = Parser {
        tokens: lex(source),
        pos: 0,
        tree: GreenNodeBuilder::new(),
        diagnostics: Vec::new(),
        depth: 0,
        patterns: 0,
    };
    p.tree.start_node(Root.into());
    if entry == Entry::Expression {
        let ok = p.expr(0).is_ok();
        if ok && !p.at(Eof) {
            p.report("expected end of expression")
        }
        p.discard();
    } else {
        while !p.at(Eof) {
            p.trivia();
            let start = p.tree.checkpoint();
            let result = p.statement(entry).and_then(|_| p.expect(Dot));
            if result.is_err() {
                // Keep the partial tree and resume on the next statement.
                p.tree.start_node_at(start, Error.into());
                while !matches!(p.kind(), Dot | Eof) {
                    p.bump()
                }
                p.eat(Dot);
                p.tree.finish_node();
            }
        }
    }
    p.trivia();
    p.tree.finish_node();
    let mut parsed = Parse {
        entry,
        green: p.tree.finish(),
        diagnostics: p.diagnostics,
    };
    for scope in parsed
        .root()
        .descendants()
        .filter(|n| matches!(n.kind(), Root | Block))
    {
        check_names(scope, &mut parsed.diagnostics);
    }
    if !parsed.diagnostics.is_empty() {
        parsed.diagnostics.sort_by_key(|d| d.range.start());
    }
    parsed
}

// Check completed declarations only. A half-typed definition inside an
// error node must not reserve its name or hide a later correct definition.
fn check_names(root: Node, diagnostics: &mut Vec<Diagnostic>) {
    let mut names = HashSet::new();
    for item in root
        .children()
        .filter(|n| matches!(n.kind(), Namespace | Definition | Import | Destructure))
    {
        let mut bind = |name: &str, range: TextRange| {
            if !names.insert(name.to_owned()) {
                diagnostics.push(Diagnostic {
                    code: "S002",
                    range,
                    message: format!("duplicate definition of {name}"),
                });
            }
        };
        let mut tokens = item
            .children_with_tokens()
            .filter_map(|t| t.into_token())
            .filter(|t| t.kind() == Name);
        if let Some(first) = tokens.next() {
            bind(first.text(), first.text_range());
            if matches!(item.kind(), Import | Destructure) {
                for t in tokens {
                    bind(t.text(), t.text_range())
                }
            }
        } else if item.kind() == Namespace {
            bind("::", item.text_range())
        }
    }
}

struct Parser<'s> {
    tokens: Vec<Lexeme<'s>>,
    pos: usize,
    tree: GreenNodeBuilder<'static>,
    diagnostics: Vec<Diagnostic>,
    depth: usize,
    patterns: usize,
}

impl<'s> Parser<'s> {
    fn significant(&self) -> impl Iterator<Item = Lexeme<'s>> + '_ {
        self.tokens[self.pos..]
            .iter()
            .copied()
            .filter(|t| !matches!(t.kind, Space | Comment))
    }
    fn kind(&self) -> Kind {
        self.nth(0)
    }
    fn nth(&self, n: usize) -> Kind {
        self.significant().nth(n).map_or(Eof, |t| t.kind)
    }
    fn at(&self, k: Kind) -> bool {
        self.kind() == k
    }
    fn raw(&mut self) {
        let t = self.tokens[self.pos];
        debug_assert_ne!(t.kind, Eof);
        self.tree.token(t.kind.into(), t.text);
        self.pos += 1;
    }
    fn trivia(&mut self) {
        while matches!(self.tokens[self.pos].kind, Space | Comment) {
            self.raw()
        }
    }
    fn bump(&mut self) {
        self.trivia();
        self.raw()
    }
    fn eat(&mut self, k: Kind) -> bool {
        if !self.at(k) {
            return false;
        }
        self.bump();
        true
    }
    fn expect(&mut self, k: Kind) -> Result {
        if self.eat(k) {
            return Ok(());
        }
        let expected = match k {
            Dot => "'.'",
            RBrace => "'}'",
            LBrace => "'{'",
            RParen => "')'",
            LParen => "'('",
            RBracket => "']'",
            Colon => "':'",
            Equal => "'='",
            QuoteClose => "')>>'",
            Iri => "an absolute IRI",
            Name => "a local name",
            StringLit => "a quoted string",
            Number => "a number",
            As => "'as'",
            From => "'from'",
            _ => "another token",
        };
        self.fail(format!("expected {expected}"))
    }
    fn report(&mut self, message: impl Into<String>) {
        let t = self.significant().next().unwrap();
        let start = TextSize::try_from(t.start).unwrap();
        self.diagnostics.push(Diagnostic {
            code: "S001",
            range: TextRange::at(start, TextSize::of(t.text)),
            message: message.into(),
        });
    }
    fn fail(&mut self, message: impl Into<String>) -> Result {
        self.report(message);
        Err(())
    }
    fn discard(&mut self) {
        if !self.at(Eof) {
            self.tree.start_node(Error.into());
            while !self.at(Eof) {
                self.bump()
            }
            self.tree.finish_node();
        }
    }
    fn nested(&mut self, f: impl FnOnce(&mut Self) -> Result) -> Result {
        if self.depth >= 96 {
            return self.fail("syntax nesting limit exceeded");
        }
        self.depth += 1;
        let result = f(self);
        self.depth -= 1;
        result
    }
    fn node(&mut self, k: Kind, f: impl FnOnce(&mut Self) -> Result) -> Result {
        self.trivia();
        self.tree.start_node(k.into());
        let result = self.nested(f);
        self.tree.finish_node();
        result
    }
    fn comma_list(&mut self, end: Kind, mut item: impl FnMut(&mut Self) -> Result) -> Result {
        if !self.at(end) {
            item(self)?;
            while self.eat(Comma) {
                item(self)?
            }
        }
        self.expect(end)
    }
    fn bind(&mut self, names: &mut Names<'s>, kind: Kind, label: &str) -> Result {
        let t = self.significant().next().unwrap();
        if t.kind != kind {
            return self.fail(if kind == Var {
                "expected an output variable"
            } else {
                "expected a local name in a definition. Use == for a constraint."
            });
        }
        if !names.insert(t.text) {
            self.report(format!("duplicate {label} {}", t.text))
        }
        self.bump();
        Ok(())
    }
    fn namespace(&mut self) -> Result {
        self.node(Namespace, |p| {
            let legacy = p.eat(NamespaceKw);
            p.eat(Name);
            if legacy {
                return p.expect(StringLit);
            }
            p.expect(Scope)?;
            p.expect(Equal)?;
            p.expect(Iri)
        })
    }
    fn import(&mut self) -> Result {
        self.node(Import, |p| {
            p.bump();
            if p.eat(LBrace) {
                p.expect(Name)?;
                while p.eat(Comma) {
                    p.expect(Name)?
                }
                p.expect(RBrace)?;
                p.expect(From)?;
                p.expect(StringLit)
            } else {
                p.expect(StringLit)?;
                p.expect(As)?;
                p.expect(Name)
            }
        })
    }
    // Only an outer '=' decides whether 'a: T' introduces a definition or a fact.
    fn has_definition_head(&self) -> bool {
        if !self.at(Name) || !matches!(self.nth(1), LParen | Colon | Equal) {
            return false;
        }
        let mut depth = 0usize;
        for t in self.significant() {
            match t.kind {
                LParen | LBrace | LBracket => depth += 1,
                RParen | RBrace | RBracket if depth == 0 => return false,
                RParen | RBrace | RBracket => depth -= 1,
                Equal if depth == 0 => return true,
                Dot if depth == 0 => return false,
                _ => (),
            }
        }
        false
    }
    fn annotation(&mut self) -> Result {
        if self.at(Colon) {
            self.node(Annotation, |p| {
                p.bump();
                p.expr(0)
            })
        } else {
            Ok(())
        }
    }
    fn definition(&mut self) -> Result {
        self.node(Definition, |p| {
            p.expect(Name)?;
            let mut params = Names::new();
            while p.at(LParen) {
                p.node(Parameters, |p| {
                    p.bump();
                    p.comma_list(RParen, |p| {
                        p.node(Parameter, |p| {
                            p.bind(&mut params, Name, "parameter")?;
                            p.annotation()
                        })
                    })
                })?;
            }
            p.annotation()?;
            p.expect(Equal)?;
            p.expr(0)
        })
    }
    fn statement(&mut self, entry: Entry) -> Result {
        if entry == Entry::Program
            && self.kind() == Name
            && self.significant().next().unwrap().text == "shape"
            && matches!(self.nth(1), Name | Path | Iri)
            && matches!(self.nth(2), LBrace | Equal)
        {
            return self.node(TargetShape, |p| {
                p.bump();
                p.reference(false, false)?;
                if p.eat(Equal) {
                    p.expr(0)
                } else {
                    p.structure(true)
                }
            });
        }
        if entry == Entry::Program && self.starts_declaration() {
            return self.declaration();
        }
        match (self.kind(), self.nth(1)) {
            (NamespaceKw, _) | (Scope, Equal) => self.namespace(),
            (Name, Scope) if self.nth(2) == Equal => self.namespace(),
            (GraphKw, Name | Iri | Path | Blank) => self.node(NamedGraph, |p| {
                p.bump();
                p.reference(false, true)?;
                p.graph_body(false)
            }),
            _ if entry == Entry::Dataset => self.fact(false),
            (ImportKw, LBrace | StringLit) => self.import(),
            _ if self.has_definition_head() => self.definition(),
            _ => self.fact_or_expr(false),
        }
    }
}
