//! Compile the trusted Ebo module once, following reason/rules.rs. No part
//! of the inspected program is evaluated while reading these declarations.
use crate::{
    logic::{Clause, Part, Policy},
    program::{Value, offline_call},
    self_host::library,
};
use oxrdf::{NamedNode, NamedNodeRef, TermRef};
use std::{
    collections::{BTreeMap, HashMap},
    sync::OnceLock,
};

const SOURCE: &str = include_str!("../../../../../docs/semantic-rules.ebo");
const NS: &str = "urn:ebo:semantic:v1:";
const SLOT: &str = "urn:ebo:semantic:v1:slot:";
const NATIVE: &str = "urn:ebo:semantic:v1:native:";

pub(super) fn identity(op: &str) -> NamedNode {
    NamedNode::new_unchecked(format!("{NATIVE}{op}"))
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Contract<'a> {
    Local,
    Host,
    Callback(&'a [usize]),
    Deferred,
    Projection(usize),
    Handlers(usize),
    Match,
    Member,
    Opaque,
}

#[derive(Default)]
pub(in crate::static_check) struct Native {
    fields: HashMap<String, String>,
    pub(in crate::static_check) slots: BTreeMap<String, (String, bool)>,
    callbacks: Vec<usize>,
    projection: Option<usize>,
    pub(in crate::static_check) outputs: Vec<String>,
    pub(in crate::static_check) preserves: Vec<String>,
    pub(in crate::static_check) accepted: Vec<String>,
}

impl Native {
    pub(in crate::static_check) fn get(&self, field: &str) -> Option<&str> {
        self.fields.get(field).map(String::as_str)
    }
    pub(in crate::static_check) fn callback(&self) -> Option<usize> {
        let [position] = self.callbacks.as_slice() else {
            return None;
        };
        Some(*position)
    }
    fn insert(&mut self, key: &str, value: &str) {
        match key {
            "callbackPosition" => self
                .callbacks
                .push(value.parse().expect("callback position")),
            "projectionPosition" => assert!(
                self.projection
                    .replace(value.parse().expect("projection position"))
                    .is_none()
            ),
            "outputKind" => self.outputs.push(value.into()),
            "preservesKind" => self.preserves.push(value.into()),
            "acceptedKind" => self.accepted.push(value.into()),
            "keyedResult" | "groupedResult" | "otherResult" | "elementWrapper" | "argumentMode"
            | "recursiveElements" | "memberKind" | "valueCheck" | "recordPosition"
            | "caseField" | "presentLayout" | "absentLayout" | "valuesKind" | "scalarResult"
            | "axisResult" | "indexPolicy" | "initialKind" | "divideByLength"
            | "positionalKind" | "positionDomain" | "settledKind" | "pendingKind"
            | "sizeOption" | "computeKind" | "packFactor" | "exportPolicy" | "methodOf"
            | "methodName" | "sizeVectorPosition" | "sizeVectorArity" | "denseInputArity"
            | "schemaPosition" | "pathPosition" | "resultPolicy" | "elementPosition"
            | "callableMember" | "resultField" | "dtypePosition" | "drawPosition"
            | "choicesPosition" | "unaryFirstKind" | "binaryFirstKind" | "ternaryFirstKind"
            | "contractPosition" | "acceptsAnnotation" | "overload" | "infix"
            | "handlerPosition" | "applicationInput" | "passesAnswer" | "readsAnswer"
            | "answerOption" | "defaultAnswer" | "optionName" | "optionValue" | "answerKind"
            | "effectPolicy" | "requestTag" | "deferUnary" | "resultKind" | "elementKind"
            | "unaryResult" | "binaryResult" | "ternaryResult" | "listDomainResult"
            | "typeDomainResult" | "firstInputKind" | "secondInputKind" | "wrapResult" => {
                assert!(
                    self.fields.insert(key.into(), value.into()).is_none(),
                    "conflicting {key}"
                );
            }
            _ => panic!("unknown native contract property {key}"),
        }
    }
    fn effect(&self, unary: bool) -> Contract<'_> {
        if unary && self.get("deferUnary") == Some("true") {
            return Contract::Deferred;
        }
        if let Some(pos) = self.get("handlerPosition") {
            return Contract::Handlers(pos.parse().expect("handler position"));
        }
        match (
            self.get("effectPolicy"),
            self.projection,
            self.callbacks.as_slice(),
        ) {
            (Some("local"), None, []) => Contract::Local,
            (Some("host"), None, []) => Contract::Host,
            (Some("match"), None, []) => Contract::Match,
            (Some("member"), None, []) => Contract::Member,
            (None, Some(pos), []) => Contract::Projection(pos),
            (None, None, []) => Contract::Opaque,
            (None, None, args) => Contract::Callback(args),
            _ => panic!("invalid or conflicting Ebo effect policies"),
        }
    }
}

// A unary clause seeds a relation. A binary clause carries an origin over
// one dependency edge. Reject other shapes instead of dropping premises.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Step {
    Seed,
    Propagate,
}
pub(in crate::static_check) struct Infix {
    pub(in crate::static_check) key: String,
    pub(in crate::static_check) left: String,
    pub(in crate::static_check) right: String,
    pub(in crate::static_check) result: String,
}

#[derive(Default)]
pub(super) struct Rules {
    native: HashMap<String, Native>,
    pub(super) constraints: Vec<Clause>,
    pub(super) effect_bindings: Vec<Clause>,
    infix: HashMap<String, Vec<Infix>>,
    overloads: HashMap<String, String>,
    options: Vec<String>,
    methods: Vec<String>,
    pub(super) effects: HashMap<NamedNode, Step>,
    pub(super) unknowns: HashMap<NamedNode, Step>,
}

impl Rules {
    fn compile(&mut self, clause: &Clause) {
        let [from, Part::Name(out), origin] = clause.head() else {
            panic!("expected fixed conclusion predicate")
        };
        assert!(matches!((from, origin), (Part::Var(_), Part::Var(_))) && from != origin);
        let table = match out.as_str().strip_prefix(NS) {
            Some("mayEffect") => &mut self.effects,
            Some("unknownEffectAt") => &mut self.unknowns,
            _ => panic!("unsupported propagation conclusion {out}"),
        };
        let (predicate, step) = match clause.body() {
            [[a, Part::Name(p), b]] if a == from && b == origin => (p, Step::Seed),
            [[a, Part::Name(p), via], [v, Part::Name(q), b]]
                if a == from
                    && b == origin
                    && q == out
                    && via == v
                    && via != from
                    && via != origin
                    && matches!(via, Part::Var(_)) =>
            {
                (p, Step::Propagate)
            }
            _ => panic!("unsupported Ebo propagation clause {clause:?}"),
        };
        assert!(
            table.insert((**predicate).clone(), step).is_none(),
            "duplicate rule for {predicate}"
        );
    }

    fn read(source: &str) -> Self {
        let p = library("semantic-rules.ebo", source).expect("embedded semantic rules link");
        let Value::Graph(data) = offline_call(&p, "contracts", vec![]).expect("native contracts")
        else {
            panic!("expected contracts graph")
        };
        let mut rules = Self::default();
        let graph = data.dataset.default_graph();
        // Resolve named field contracts independently of triple order.
        let mut slots = HashMap::<_, HashMap<_, _>>::new();
        for t in graph.triples() {
            let oxrdf::NamedOrBlankNodeRef::NamedNode(id) = t.subject else {
                panic!("expected named contract")
            };
            if !id.as_str().starts_with(SLOT) {
                continue;
            }
            let slot = slots.entry(id).or_default();
            if t.predicate == oxrdf::vocab::rdf::TYPE {
                assert_eq!(
                    t.object,
                    TermRef::NamedNode(NamedNodeRef::new_unchecked("urn:ebo:semantic:v1:FieldKey"))
                );
                continue;
            }
            let key = t
                .predicate
                .as_str()
                .strip_prefix(NS)
                .expect("field predicate");
            let TermRef::Literal(value) = t.object else {
                panic!("expected literal field attribute")
            };
            assert!(matches!(key, "fieldName" | "declaredKind"));
            assert!(
                slot.insert(key, value.value()).is_none(),
                "conflicting field attribute"
            );
        }
        for t in graph.triples() {
            let oxrdf::NamedOrBlankNodeRef::NamedNode(id) = t.subject else {
                panic!("expected native IRI")
            };
            if slots.contains_key(&id) {
                continue;
            }
            let op = id.as_str().strip_prefix(NATIVE).expect("native identity");
            if t.predicate == oxrdf::vocab::rdf::TYPE {
                assert_eq!(
                    t.object,
                    TermRef::NamedNode(NamedNodeRef::new_unchecked(
                        "urn:ebo:semantic:v1:NativeContract"
                    ))
                );
                continue;
            }
            let key = t
                .predicate
                .as_str()
                .strip_prefix(NS)
                .expect("semantic predicate");
            let contract = rules.native.entry(op.into()).or_default();
            match (key, t.object) {
                ("requiredSlot" | "extraSlot", TermRef::NamedNode(field)) => {
                    let slot = &slots[&field];
                    let value = (slot["declaredKind"].into(), key == "requiredSlot");
                    assert!(
                        contract
                            .slots
                            .insert(slot["fieldName"].into(), value)
                            .is_none(),
                        "conflicting field contract"
                    );
                }
                ("presentLayout" | "absentLayout", TermRef::NamedNode(layout)) => {
                    contract.insert(
                        key,
                        layout.as_str().strip_prefix(NATIVE).expect("record layout"),
                    );
                }
                (_, TermRef::Literal(value)) => contract.insert(key, value.value()),
                _ => panic!("unexpected contract value for {key}"),
            }
        }
        for entry in rules
            .native
            .values()
            .filter(|c| c.get("resultPolicy") == Some("recordCase"))
        {
            let key = entry.get("caseField").expect("record discriminator");
            for (branch, present) in [("presentLayout", true), ("absentLayout", false)] {
                let layout = &rules.native[entry.get(branch).expect("record case")];
                assert!(!layout.slots.is_empty() && layout.slots.contains_key(key) == present);
            }
        }
        for (name, entry) in &mut rules.native {
            if let Some(symbol) = entry.get("infix") {
                let cases = rules.infix.entry(symbol.into()).or_default();
                let left = entry.get("firstInputKind").expect("left operand");
                let right = entry.get("secondInputKind").expect("right operand");
                assert!(
                    !cases.iter().any(|c| c.left == left && c.right == right),
                    "ambiguous infix rule for {left} {symbol} {right}"
                );
                cases.push(Infix {
                    key: name.clone(),
                    left: left.into(),
                    right: right.into(),
                    result: entry.get("resultKind").expect("operator result").into(),
                });
            }
            if let Some(symbol) = entry.get("overload") {
                assert!(
                    rules
                        .overloads
                        .insert(symbol.into(), name.clone())
                        .is_none()
                );
            }
            if entry.get("optionName").is_some() {
                rules.options.push(name.clone());
            }
            if entry.get("methodOf").is_some() {
                assert!(entry.get("methodName").is_some());
                rules.methods.push(name.clone());
            }
            entry.callbacks.sort_unstable();
            entry.effect(false);
            if entry.get("resultPolicy") == Some("domain") {
                assert!(!entry.accepted.is_empty() && entry.get("resultKind").is_some());
                assert!(matches!(
                    entry.get("argumentMode"),
                    Some("each" | "elements" | "one")
                ));
            }
            if entry.get("resultPolicy") == Some("count") {
                assert!(!entry.accepted.is_empty() && entry.get("settledKind").is_some());
            }
            assert!(entry.get("elementKind").is_none() || entry.get("resultKind").is_some());
        }
        for rows in rules.infix.values_mut() {
            rows.sort_by(|a, b| a.key.cmp(&b.key));
        }
        for (entry, target) in [
            ("constraints", &mut rules.constraints),
            ("effectBindings", &mut rules.effect_bindings),
        ] {
            let Value::List(clauses) =
                offline_call(&p, entry, vec![]).expect("inference constraints")
            else {
                panic!("expected constraint clauses")
            };
            for clause in clauses.iter() {
                let Value::Clause(c) = clause else {
                    panic!("expected an Ebo rule")
                };
                target.push((**c).clone());
            }
            Policy::new(target.clone()).expect("valid Ebo constraints");
        }
        let Value::List(clauses) =
            offline_call(&p, "propagation", vec![]).expect("semantic propagation")
        else {
            panic!("expected clauses")
        };
        for c in clauses.iter() {
            let Value::Clause(c) = c else {
                panic!("expected Ebo rule")
            };
            rules.compile(c);
        }
        rules
    }
}

pub(super) fn rules() -> &'static Rules {
    static RULES: OnceLock<Rules> = OnceLock::new();
    RULES.get_or_init(|| Rules::read(SOURCE))
}
pub(in crate::static_check) fn native(op: &str) -> Option<&'static Native> {
    rules().native.get(op)
}
pub(super) fn contract(op: &str, unary: bool) -> Contract<'static> {
    native(op).map_or(Contract::Opaque, |v| v.effect(unary))
}

// Refuse ambiguous matches even if graph iteration order changes.
fn select(
    names: &[String],
    matches: impl Fn(&Native) -> bool,
) -> Option<(&'static str, &'static Native)> {
    let mut found = None;
    for name in names {
        let (key, c) = rules().native.get_key_value(name)?;
        if matches(c) {
            if found.is_some() {
                return None;
            }
            found = Some((key.as_str(), c));
        }
    }
    found
}
pub(in crate::static_check) fn infix(
    symbol: &str,
    left: &str,
    right: &str,
) -> Option<(&'static str, &'static str)> {
    let row = rules()
        .infix
        .get(symbol)?
        .iter()
        .find(|c| c.left == left && c.right == right)?;
    Some((&row.key, &row.result))
}

pub(in crate::static_check) fn overload(symbol: &str) -> Option<(&'static str, &'static [Infix])> {
    let table = rules();
    Some((table.overloads.get(symbol)?, table.infix.get(symbol)?))
}
pub(in crate::static_check) fn option(
    name: &str,
    value: &str,
) -> Option<(&'static str, &'static str)> {
    let (key, c) = select(&rules().options, |c| {
        c.get("optionName") == Some(name) && c.get("optionValue") == Some(value)
    })?;
    Some((key, c.get("answerKind")?))
}

pub(in crate::static_check) fn method(receiver: &str, name: &str) -> Option<&'static str> {
    select(&rules().methods, |v| {
        v.get("methodOf") == Some(receiver) && v.get("methodName") == Some(name)
    })
    .map(|(id, _)| id)
}
pub(in crate::static_check) fn method_result(method: &str, arity: usize) -> Option<&'static str> {
    let c = native(method)?;
    c.get("methodOf")?;
    match arity {
        1 => c.get("unaryResult"),
        2 => c.get("binaryResult"),
        3 => c.get("ternaryResult"),
        _ => None,
    }
}
