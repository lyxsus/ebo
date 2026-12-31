//! Semantic relations over the same occurrences and resolutions as code: true.
use super::{
    BindingId, HashMap, Kind, KindOfBinding, Literal, Meaning, ModuleId, NamedNode, Node, Program,
    Term, Triple,
};
use sha2::{Digest, Sha256};

const NS: &str = "urn:ebo:semantic:v1:";
fn term(local: &str) -> NamedNode {
    NamedNode::new_unchecked(format!("{NS}{local}"))
}
fn text(s: &str) -> Literal {
    Literal::new_simple_literal(s)
}
fn integer(i: impl Into<u32>) -> Literal {
    Literal::from(i.into() as i64)
}
fn edge(out: &mut Vec<Triple>, s: &NamedNode, p: &str, o: impl Into<Term>) {
    let predicate = if p == "type" {
        oxrdf::vocab::rdf::TYPE.into_owned()
    } else {
        term(p)
    };
    out.push(Triple::new(s.clone(), predicate, o));
}

// Include the dependency wiring, not just the entry bytes.
pub(super) fn prefix(program: &Program) -> String {
    let mut hash = Sha256::new();
    for m in program.modules() {
        hash.update(m.digest.as_bytes());
        hash.update(crate::content_id(m.source.location.as_bytes()));
        hash.update(format!("{:?}:{}:{:?};", m.profile, m.facet_only, m.parent));
        let mut imports: Vec<_> = m
            .imports
            .iter()
            .map(|(r, id)| (r.start(), r.end(), *id))
            .collect();
        imports.sort();
        hash.update(format!("{imports:?}"));
    }
    format!("{NS}program:{:x}", hash.finalize())
}

pub(super) struct Graph<'a> {
    pub(super) program: &'a Program,
    pub(super) prefix: &'a str,
    pub(super) index: &'a HashMap<&'a Node, usize>,
}
impl Graph<'_> {
    fn id(&self, n: &Node) -> NamedNode {
        NamedNode::new_unchecked(format!("{}:{}", self.prefix, self.index[n]))
    }
    fn scope(&self, m: ModuleId) -> NamedNode {
        let n = &self.program.module(m).root;
        if self.index.contains_key(n) {
            self.id(n)
        } else {
            NamedNode::new_unchecked(format!("{}:resource:{m}", self.prefix))
        }
    }
    pub(super) fn binding(&self, id: BindingId) -> NamedNode {
        NamedNode::new_unchecked(format!("{}:binding:{id}", self.prefix))
    }

    pub(super) fn link(&self, out: &mut Vec<Triple>, kinds: &HashMap<BindingId, &str>) {
        let root = NamedNode::new_unchecked(self.prefix);
        edge(out, &root, "type", term("Program"));
        edge(out, &root, "entry", self.scope(0));
        for (i, m) in self.program.modules().iter().enumerate() {
            let scope = self.scope(i);
            if let Some(parent) = m.parent {
                edge(out, &scope, "parentScope", self.scope(parent));
            } else {
                edge(out, &root, "resource", scope.clone());
                edge(out, &scope, "digest", text(&m.digest));
                edge(out, &scope, "profile", text(&format!("{:?}", m.profile)));
                edge(out, &scope, "facetOnly", Literal::from(m.facet_only));
                let class = if m.source.archive().is_some() {
                    "Archive"
                } else if m.source.rdf_content().is_some() {
                    "RdfResource"
                } else {
                    edge(out, &scope, "source", text(m.source.text()));
                    "Module"
                };
                edge(out, &scope, "type", term(class));
            }
            // Destructuring can import several resources at distinct token ranges
            // inside one node. Keep each linker site, even without a node of its own.
            let mut imports: Vec<_> = m.imports.iter().collect();
            imports.sort_by_key(|(range, _)| (range.start(), range.end()));
            for (range, &dep) in imports {
                let site = NamedNode::new_unchecked(format!(
                    "{}:import:{}:{}",
                    scope.as_str(),
                    u32::from(range.start()),
                    u32::from(range.end())
                ));
                edge(out, &scope, "imports", self.scope(dep));
                edge(out, &scope, "importSite", site.clone());
                edge(out, &site, "type", term("ImportSite"));
                edge(out, &site, "offset", integer(range.start()));
                edge(out, &site, "length", integer(range.len()));
                edge(out, &site, "destination", self.scope(dep));
            }
            for name in m.exports() {
                for id in m.declarations(name) {
                    edge(out, &scope, "exports", self.binding(id));
                }
            }
        }
        for (id, b) in self.program.bindings() {
            let binding = self.binding(id);
            let class = match b.kind {
                KindOfBinding::Function => "Function",
                KindOfBinding::Value => "Value",
                KindOfBinding::Rdf => "Rdf",
                KindOfBinding::Vocabulary => "Vocabulary",
                KindOfBinding::Module(m) | KindOfBinding::Selective(m) => {
                    edge(out, &binding, "fromModule", self.scope(m));
                    if matches!(b.kind, KindOfBinding::Module(_)) {
                        "ModuleBinding"
                    } else {
                        "Selective"
                    }
                }
                KindOfBinding::Member => "Member",
            };
            edge(out, &self.scope(b.owner), "declares", binding.clone());
            edge(out, &binding, "type", term(class));
            edge(out, &binding, "name", text(b.key()));
            if self.index.contains_key(&b.statement) {
                edge(out, &binding, "declaration", self.id(&b.statement));
            }
            if let Some(kind) = kinds.get(&id) {
                edge(
                    out,
                    &binding,
                    if matches!(b.kind, KindOfBinding::Function) {
                        "returns"
                    } else {
                        "valueType"
                    },
                    text(kind),
                );
            }
            for target in self.program.aliases.get(&id).into_iter().flatten() {
                edge(out, &binding, "aliasOf", self.binding(*target));
            }
        }
    }

    pub(super) fn describe(
        &self,
        out: &mut Vec<Triple>,
        owner: ModuleId,
        node: &Node,
        meaning: Option<&(Meaning, String)>,
    ) {
        use Kind::*;
        let id = self.id(node);
        let mut say = |p: &str, o: Term| edge(out, &id, p, o);
        let span = node.text_range();
        say("start", integer(span.start()).into());
        say("end", integer(span.end()).into());
        say("inFile", self.scope(self.program.root_module(owner)).into());
        say("scope", self.scope(owner).into());
        if let Some(dep) = self.program.module(owner).imports.get(&span) {
            say("loads", self.scope(*dep).into());
        }
        let typed = node.kind() == Fact && crate::tokens(node).any(|t| t.kind() == Colon);
        let ontology = node.kind() == Fact && crate::tokens(node).any(|t| t.kind() == Name);
        if node.kind() == Lookup {
            say("computedKey", oxrdf::Literal::from(true).into());
        }
        if matches!(node.kind(), Binary | Unary) {
            say("operator", text(&super::words(node)).into());
        }
        for (i, c) in node.children().enumerate() {
            let role = match (node.kind(), c.kind(), i) {
                (Fact, _, _) if ontology => "component",
                (Fact | Triple, _, 0) => "subject",
                (Fact, Fields, _) => "fields",
                (Fact, _, _) if typed => "class",
                (Fact | Triple, _, 1) | (Field, _, 0) => "predicate",
                (Fact | Triple | Field, _, _) => "object",
                (Fields | Anonymous, _, _) => "field",
                (GraphBody | Root | Block, Fact, _) => "assertion",
                (Collection, _, _) => "element",
                (Definition | Parameter, Annotation, _) => "annotation",
                (Definition, Parameters, _) => "parameters",
                (Parameters, Parameter, _) => "parameter",
                (Definition | Lambda, _, _) => "body",
                (Call, _, 0) => "callee",
                (Call, _, _) => "argument",
                (Binary, _, 0) => "left",
                (Binary, _, _) => "right",
                (Unary, _, _) => "operand",
                (Choice, _, _) if c.next_sibling().is_none() => "otherwise",
                (Choice, _, i) if i % 2 == 0 => "condition",
                (Choice, _, _) => "consequent",
                (List, Generator, _) => "generator",
                (List, Guard, _) => "guard",
                (List, _, _) => "element",
                (Generator, _, _) => "iterable",
                (Guard, _, _) => "condition",
                (NamedArgument | ResultExpr | Group, _, _) => "expression",
                (Block, ResultExpr, _) => "result",
                (Index | Select, _, 0) => "base",
                (Index | Lookup, _, _) => "key",
                (Record, _, _) => "field",
                (Tuple, _, _) => "element",
                (Annotation, _, _) => "constraint",
                _ => continue,
            };
            say(role, self.id(&c).into());
        }
        if !matches!(node.kind(), Reference | Lookup | Select) {
            return;
        }
        let Some((meaning, path)) = meaning else {
            say("resolution", term("Unresolved").into());
            return;
        };
        let target = match meaning {
            Meaning::Term(_) => {
                say("resolution", term("RdfTerm").into());
                return;
            }
            Meaning::Standard(iri) => {
                say("resolution", term("Standard").into());
                if let Some((_, name)) = iri.rsplit_once('#')
                    && (crate::standard::resolve("host", name).is_some() || name == "resolveCells")
                {
                    say(
                        "hostOperation",
                        NamedNode::new_unchecked(iri.as_str()).into(),
                    );
                }
                NamedNode::new_unchecked(iri.as_str())
            }
            Meaning::Place(place) => {
                if !self.index.contains_key(place) {
                    say("resolution", term("External").into());
                    return;
                }
                say(
                    "resolution",
                    term(if path.is_empty() {
                        "Lexical"
                    } else {
                        "MemberPath"
                    })
                    .into(),
                );
                self.id(place)
            }
        };
        let direct = path.is_empty() && node.kind() != Lookup;
        if direct
            && let Some(call) = node.parent()
            && call.kind() == Call
            && call.first_child().as_ref() == Some(node)
        {
            edge(out, &self.id(&call), "calleeBinding", target.clone());
        }
        if let Some(ancestor) = node
            .ancestors()
            .skip(1)
            .find(|n| matches!(n.kind(), Definition | Lambda))
        {
            let subject = self.id(&ancestor);
            edge(out, &subject, "uses", target.clone());
            if let Meaning::Place(place) = meaning
                && matches!(place.kind(), Parameter | Generator | Lambda | Definition)
                && !ancestor.text_range().contains_range(place.text_range())
                && place
                    .ancestors()
                    .any(|n| matches!(n.kind(), Block | Lambda | Parameters | List))
                && place.ancestors().last() == node.ancestors().last()
            {
                edge(out, &subject, "captures", target.clone());
            }
        }
    }
}
