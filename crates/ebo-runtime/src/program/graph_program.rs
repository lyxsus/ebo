//! In-process execution of a canonical, full program CST graph in an isolated
//! child evaluator. This is data-only transfer, not a sandbox for host effects.
use super::{Engine, Env, Value, calls::Args, execution::Execution as Journal};
use crate::{exact::Atom, syntax_graph::ResourceSyntax, view::Data};
use ebo_modules::{KindOfBinding, Program, Source};
use ebo_syntax::Node;
use std::{collections::BTreeMap, rc::Rc};

#[path = "scoped.rs"]
pub(super) mod scoped;

type Result<T> = std::result::Result<T, String>;
pub(super) const ITEMS: usize = 16_384;
pub(super) const TRANSFER_BYTES: usize = 1_048_576;
const CELLS: usize = 65_536;
pub(super) type PageReader<'a> = dyn Fn(usize, usize) -> Result<String> + 'a;
const MAX_FUEL: usize = 100_000;
pub(super) const DEPTH: usize = 256;
pub(super) const MAX_BYTES: usize = 65_536;

// A scoped cell can test strings without the unmetered portable regex cache.
// Charge input even when a pattern has already been compiled. Ownership ends
// with the cell, including on rejection.
#[derive(Default)]
pub(super) struct TextMatchers {
    compiled: BTreeMap<String, regex::Regex>,
    bytes: usize,
}

impl TextMatchers {
    pub(super) fn test(&mut self, args: &[Value]) -> Result<Value> {
        let [Value::String(text), Value::String(pattern)] = args else {
            return Err("matchesRegex expects text and a pattern".into());
        };
        if text.len() > MAX_BYTES || pattern.len() > 512 {
            return Err("scoped match exceeds 64 KiB text or 512 byte pattern".into());
        }
        self.bytes += text.len() + pattern.len() + 1;
        if self.bytes > 1 << 20 {
            return Err("scoped match byte budget exhausted".into());
        }
        if !self.compiled.contains_key(pattern.as_str()) {
            if self.compiled.len() >= 16 {
                return Err("scoped match pattern budget exhausted".into());
            }
            let matcher = regex::RegexBuilder::new(pattern)
                .size_limit(512 << 10)
                .dfa_size_limit(128 << 10)
                .nest_limit(64)
                .build()
                .map_err(|e| e.to_string())?;
            self.compiled.insert(pattern.to_string(), matcher);
        }
        Ok(Value::Bool(self.compiled[pattern.as_str()].is_match(text)))
    }
}

// Exact native declaration identities at dispatch, not source spellings.
// Default deny; no load/observe/host effects, training/scorer, nested eval,
// portable opaque handles or external module resolution.
pub(super) fn allowed(name: &str) -> bool {
    matches!(
        name,
        "if" | "require"
            | "at"
            | "count"
            | "concat"
            | "first"
            | "take"
            | "drop"
            | "map"
            | "iterate"
            | "sortOrder"
            | "uniqueKeys"
            | "position"
            | "indexByKey"
            | "groupByKey"
            | "entries"
            | "get"
            | "put"
            | "emptyMap"
            | "sum"
            | "mean"
            | "min"
            | "max"
            | "floor"
            | "sqrt"
            | "square"
            | "exp"
            | "log"
            | "sin"
            | "cos"
            | "tanh"
            | "signbit"
            | "format"
            | "join"
            | "split"
            | "trim"
            | "lower"
            | "upper"
            | "parseInt"
            | "lines"
            | "words"
            | "codepoints"
            | "parseJson"
            | "toJson"
            | "jsonKind"
            | "isNull"
            | "null"
            | "toUtf8"
            | "fromUtf8"
            | "sha256"
            | "dataset"
            | "snapshot"
            | "asserted"
            | "add"
            | "remove"
            | "match"
            | "rowRecords"
            | "triples"
            | "termInfo"
            | "graphEntries"
            | "termComponents"
            | "selectGraph"
            | "isomorphic"
            | "schema"
            | "view"
            | "unique"
            | "known"
            | "complete"
            | "exists"
            | "otherwise"
            | "edge"
            | "subjects"
            | "transitive"
            | "closure"
            | "project"
            | "conforms"
            | "validate"
            | "tensor"
            | "toList"
            | "shapeOf"
            | "dtype"
            | "reshape"
            | "transpose"
            | "slice"
            | "gather"
            | "matmul"
            | "dot"
            | "reduceSum"
            | "fill"
            | "arange"
            | "zerosLike"
            | "onesLike"
            | "toFloat32"
            | "relu"
            | "sigmoid"
            | "argmax"
    )
}
impl Engine<'_> {
    pub(super) fn graph_charge(&mut self, env: &Env, node: &Node) -> ebo_modules::Result<()> {
        self.graph_reserve(env, node, 1)
    }
    pub(super) fn graph_reserve(
        &mut self,
        env: &Env,
        node: &Node,
        count: usize,
    ) -> ebo_modules::Result<()> {
        if let Some(left) = self.graph_fuel.as_mut() {
            let Some(rest) = left.checked_sub(count) else {
                return Err(self.error(env, node, "M008", "graph program fuel exhausted"));
            };
            *left = rest;
        }
        Ok(())
    }
}
pub(super) fn shallow_bound(v: &Value) -> Result<()> {
    let n = match v {
        Value::List(xs) | Value::Tuple(xs) => xs.len(),
        Value::Record(xs) => xs.len(),
        Value::Graph(g) if g.dataset.graphs().len() > ITEMS => {
            return Err("graph program graph header budget exceeded".into());
        }
        Value::Graph(g) => g.dataset.triple_count(),
        Value::Snapshot(g) => g.facts().len(),
        Value::Rows(r) => r.keys.len(),
        Value::String(s) if s.len() > MAX_BYTES => {
            return Err("graph program string budget exceeded".into());
        }
        Value::Bytes(b) if b.len() > MAX_BYTES => {
            return Err("graph program byte budget exceeded".into());
        }
        Value::Dense(t) if t.len() > CELLS => {
            return Err("graph program tensor budget exceeded".into());
        }
        _ => 0,
    };
    if n > ITEMS {
        return Err("graph program collection budget exceeded".into());
    }
    Ok(())
}
#[derive(Clone)]
struct TransferBudget {
    items: usize,
    bytes: usize,
    cells: usize,
    headers: usize,
    triples: usize,
}
impl TransferBudget {
    fn new() -> Self {
        Self {
            items: ITEMS,
            headers: ITEMS,
            bytes: TRANSFER_BYTES,
            cells: CELLS,
            triples: ITEMS,
        }
    }
    fn spend(n: &mut usize, count: usize) -> Result<()> {
        *n = n
            .checked_sub(count)
            .ok_or("graph program cumulative transfer budget exceeded")?;
        Ok(())
    }
}
fn transfer(v: &Value, remaining: &mut TransferBudget, depth: usize) -> Result<Value> {
    if depth > 32 {
        return Err("graph program transfer depth exceeded".into());
    }
    TransferBudget::spend(&mut remaining.items, 1)?;
    shallow_bound(v)?;
    Ok(match v {
        Value::Null | Value::Bool(_) | Value::Integer(_) | Value::Float(_) => v.clone(),
        Value::String(x) => {
            TransferBudget::spend(&mut remaining.bytes, x.len())?;
            v.clone()
        }
        Value::Bytes(x) => {
            TransferBudget::spend(&mut remaining.bytes, x.len())?;
            v.clone()
        }
        Value::Iri(x) => {
            TransferBudget::spend(&mut remaining.bytes, x.as_str().len())?;
            v.clone()
        }
        Value::Term(x) => {
            TransferBudget::spend(&mut remaining.bytes, x.text().len())?;
            v.clone()
        }
        Value::Dense(x) => {
            TransferBudget::spend(&mut remaining.cells, x.len())?;
            v.clone()
        }
        Value::Exact(atom) => {
            let bytes = match atom.as_ref() {
                Atom::Term(x) => x.text().len(),
                Atom::Num(n) | Atom::Decimal(n, ..) => n.to_string().len(),
                Atom::Bool(_) => 0,
                _ => return Err(format!("graph program cannot transfer {}", v.kind())),
            };
            TransferBudget::spend(&mut remaining.bytes, bytes)?;
            v.clone()
        }
        Value::List(xs) | Value::Tuple(xs) => {
            let result = xs
                .iter()
                .map(|x| transfer(x, remaining, depth + 1))
                .collect::<Result<Vec<_>>>()?
                .into();
            if matches!(v, Value::List(_)) {
                Value::List(result)
            } else {
                Value::Tuple(result)
            }
        }
        Value::Record(xs) => Value::Record(
            xs.iter()
                .map(|(k, x)| {
                    TransferBudget::spend(&mut remaining.bytes, k.len())?;
                    Ok((k.clone(), transfer(x, remaining, depth + 1)?))
                })
                .collect::<Result<BTreeMap<_, _>>>()?
                .into(),
        ),
        // Transfer all graph headers, including empty ones, and their assertions.
        Value::Graph(g) => {
            TransferBudget::spend(&mut remaining.headers, g.dataset.graphs().len())?;
            TransferBudget::spend(&mut remaining.triples, g.dataset.triple_count())?;
            TransferBudget::spend(&mut remaining.bytes, g.source.len())?;
            for (name, gr) in g.dataset.graphs() {
                TransferBudget::spend(&mut remaining.bytes, name.to_string().len())?;
                for t in gr.triples() {
                    TransferBudget::spend(&mut remaining.bytes, t.to_string().len())?;
                }
            }
            Value::Graph(Rc::new(Data::new(g.source.clone(), g.dataset.clone())))
        }
        _ => return Err(format!("graph program cannot transfer {}", v.kind())),
    })
}

fn integer(v: &Value) -> Result<usize> {
    match v {
        Value::Integer(n) => usize::try_from(*n).map_err(|_| "expected nonnegative integer".into()),
        Value::Exact(atom) => match atom.as_ref() {
            Atom::Num(n) if n.is_integer() => n
                .to_string()
                .parse()
                .map_err(|_| "expected bounded nonnegative integer".into()),
            _ => Err("expected nonnegative integer".into()),
        },
        _ => Err("expected nonnegative integer".into()),
    }
}
fn text(v: &Value) -> Result<&str> {
    if let Value::String(s) = v {
        Ok(s)
    } else {
        Err("expected string".into())
    }
}
fn field<'a>(r: &'a super::Fields, k: &str) -> Result<&'a Value> {
    r.get(k).ok_or_else(|| format!("missing field {k}"))
}
fn check(v: &Value, kind: &str) -> Result<()> {
    let good = match kind {
        "Record" => matches!(v, Value::Record(_)),
        "Tuple" => matches!(v, Value::Tuple(_)),
        "Float" => matches!(v, Value::Float(_)),
        "Int" => {
            matches!(v, Value::Integer(_))
                || matches!(v,Value::Exact(a) if matches!(a.as_ref(), Atom::Num(n) if n.is_integer()))
        }
        "Rational" => match v {
            Value::Integer(_) => true,
            Value::Exact(a) => matches!(a.as_ref(), Atom::Num(_) | Atom::Decimal(..)),
            _ => false,
        },
        "Bool" => match v {
            Value::Bool(_) => true,
            Value::Exact(a) => matches!(a.as_ref(), Atom::Bool(_)),
            _ => false,
        },
        "String" => matches!(v, Value::String(_)),
        "Bytes" => matches!(v, Value::Bytes(_)),
        "List" => matches!(v, Value::List(_)),
        "Graph" => matches!(v, Value::Graph(_)),
        "IRI" => matches!(v, Value::Iri(_)),
        "Tensor" => matches!(v, Value::Dense(_)),
        "Term" => matches!(v, Value::Term(_) | Value::Iri(_)),
        _ => return Err(format!("unsupported graph program contract type {kind}")),
    };
    if good {
        Ok(())
    } else {
        Err(format!(
            "graph program contract expected {kind}, got {}",
            v.kind()
        ))
    }
}

pub(super) fn revise(graph: &Data, edits: &super::Items) -> Result<Data> {
    let current = ResourceSyntax::from_program_graph(graph)?.text();
    if edits.is_empty() || edits.len() > 64 {
        return Err("expected 1..64 ordered program edits".into());
    }
    let mut result = String::new();
    let mut previous = 0;
    for edit in edits.iter() {
        let Value::Record(r) = edit else {
            return Err("expected program edit record".into());
        };
        if r.len() != 3 {
            return Err("expected start,end,text edit".into());
        }
        let start = integer(field(r, "start")?)?;
        let end = integer(field(r, "end")?)?;
        let replacement = text(field(r, "text")?)?;
        if start < previous
            || end < start
            || end > current.len()
            || !current.is_char_boundary(start)
            || !current.is_char_boundary(end)
        {
            return Err("overlapping or invalid UTF-8 program edit".into());
        }
        if result
            .len()
            .saturating_add(start - previous)
            .saturating_add(replacement.len())
            > MAX_BYTES
        {
            return Err("program edit exceeds source budget".into());
        }
        result.push_str(&current[previous..start]);
        result.push_str(replacement);
        previous = end;
    }
    result.push_str(&current[previous..]);
    Ok(ResourceSyntax::program(&result)?.reflect())
}

struct TensorLimit(usize);
impl TensorLimit {
    fn enter() -> Self {
        let n = super::tensor_cells();
        super::set_tensor_cells(n.min(CELLS)).expect("valid local tensor limit");
        Self(n)
    }
}
impl Drop for TensorLimit {
    fn drop(&mut self) {
        super::set_tensor_cells(self.0).expect("restore tensor limit");
    }
}

pub(super) fn invoke(
    graph: &Data,
    name: &str,
    args: &super::Items,
    contract: &super::Fields,
) -> Result<Value> {
    if contract.len() != 3 {
        return Err("expected inputs, output and fuel contract".into());
    }
    let Value::List(input) = field(contract, "inputs")? else {
        return Err("expected input type list".into());
    };
    let output = text(field(contract, "output")?)?;
    let fuel = integer(field(contract, "fuel")?)?;
    if fuel == 0
        || fuel > MAX_FUEL
        || input.len() != args.len()
        || args.len() > 32
        || !ebo_syntax::is_name(name)
    {
        return Err("invalid graph program invocation contract".into());
    }
    let mut available = TransferBudget::new();
    let values = args
        .iter()
        .zip(input.iter())
        .map(|(a, t)| {
            check(a, text(t)?)?;
            transfer(a, &mut available, 0)
        })
        .collect::<Result<Vec<_>>>()?;
    let tree = ResourceSyntax::from_program_graph(graph)?;
    let run = execute(
        tree.id().as_str(),
        &tree,
        name,
        values,
        fuel,
        false,
        None,
        None,
        |_, _| Err("graph program external imports denied".into()),
    )?;
    check(&run.value, output)?;
    Ok(run.value)
}

struct Outcome {
    value: Value,
    state: Option<Value>,
    info: super::Fields,
    calls: Option<Box<BTreeMap<String, usize>>>,
    fuel: usize,
}

fn problem(p: ebo_modules::Problem) -> String {
    format!("{} [{}] {}", p.site, p.code, p.message)
}

// Every dynamic invocation crosses the same linker, capability and value boundary.
fn execute(
    file: &str,
    tree: &ResourceSyntax,
    name: &str,
    values: Vec<Value>,
    fuel: usize,
    scoped: bool,
    pages: Option<&PageReader<'_>>,
    journal: Option<&Journal>,
    resolve: impl FnMut(&str, &str) -> Result<Source>,
) -> Result<Outcome> {
    let program = Program::link(Source::new(file, tree.text()), resolve).map_err(problem)?;
    let entry = program.module(0);
    let id = entry.locals.get(name).ok_or(if scoped {
        "Expected an expression or pub run(ctx) = expression."
    } else {
        "unknown entry export"
    })?;
    if !entry.declarations(name).any(|x| x == *id)
        || program.binding(*id).kind != KindOfBinding::Function
        || (scoped && program.binding(*id).parameters().len() != 1)
    {
        return Err(if scoped {
            "Expected pub run(ctx) with one parameter"
        } else {
            "graph program requires an exported entry function"
        }
        .into());
    }
    let _cells = TensorLimit::enter();
    let mut deny = |_: &str, _: &str| Err("graph program runtime reads denied".into());
    let mut child = Engine::new(&program, &mut deny);
    child.strict = true;
    child.fusion = false;
    child.graph_fuel = Some(fuel);
    child.loop_limit = fuel;
    child.page_reader = pages;
    child.scope_calls = scoped.then(Box::default);
    child.scope_matchers = scoped.then(Box::default);
    let env = Env::default();
    let run = |engine: &mut Engine<'_>| {
        engine.preflight(&env)?;
        let target = engine.select(name)?;
        let site = entry.parse.root();
        let args = Args {
            positional: vec![site.clone(); values.len()],
            named: BTreeMap::new(),
        };
        engine.invoke(&env, &site, target, &args, Some(values))
    };
    let answer = match journal {
        Some(events) => child.observe_execution(events, run),
        None => run(&mut child),
    }
    .map_err(problem)?;
    let mut budget = TransferBudget::new();
    let (value, state, info) = match &answer {
        Value::Emission(e) if scoped => {
            let state = e
                .state
                .as_ref()
                .map(|v| transfer(v, &mut budget, 0))
                .transpose()?;
            let Value::Record(info) = transfer(&e.info, &mut budget, 0)? else {
                return Err("expected an information record".into());
            };
            (&e.value, state, info)
        }
        v => (v, None, super::Fields::default()),
    };
    Ok(Outcome {
        value: transfer(value, &mut budget, 0)?,
        state,
        info,
        fuel: fuel - child.graph_fuel.unwrap_or(0),
        calls: child.scope_calls,
    })
}

#[test]
fn empty_headers_are_charged_across_graph_arguments() {
    use ebo_data::Dataset;
    use oxrdf::{GraphName, NamedNode};

    let graph = |named| {
        let names = (0..named)
            .map(|i| GraphName::NamedNode(NamedNode::new(format!("urn:empty:{i}")).unwrap()));
        Value::Graph(Rc::new(Data::new(
            "g".into(),
            Dataset::from_quads(names, []),
        )))
    };
    let mut budget = TransferBudget::new();
    let half = graph(ITEMS / 2 - 1);
    transfer(&half, &mut budget, 0).unwrap();
    transfer(&half, &mut budget, 0).unwrap();
    assert!(transfer(&graph(0), &mut budget, 0).is_err());
    assert!(shallow_bound(&graph(ITEMS)).is_err());
}
