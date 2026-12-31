//! Demand-driven evaluation of linked modules. A session owns its instances,
//! lexical environments and graph revisions. Only the entry has observations.
pub mod ad;
/// Constructors and readers shared with Rust hosts.
pub mod host_values {
    use super::Value;
    ebo_host::value_helpers!(Value, String);
}
mod array;
mod block;
mod semantic_trace;
// Zero means that no size was set, and then memory decides.
thread_local! {static CELLS:std::cell::Cell<usize>=const{std::cell::Cell::new(0)};}
/// Cap dense numerical storage on this evaluator thread only.
pub fn set_tensor_cells(n: usize) -> std::result::Result<(), String> {
    if n == 0 {
        return Err("tensor cell budget must be positive".into());
    }
    CELLS.set(n);
    Ok(())
}
static GRADIENT_CELLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
/// Set how many numbers one differentiation may keep, for the whole process.
pub fn set_gradient_cells(n: usize) -> std::result::Result<(), String> {
    if n == 0 {
        return Err("gradient cell budget must be positive".into());
    }
    GRADIENT_CELLS.store(n, std::sync::atomic::Ordering::Relaxed);
    Ok(())
}
fn gradient_cells() -> usize {
    match GRADIENT_CELLS.load(std::sync::atomic::Ordering::Relaxed) {
        0 => memory_cells(),
        n => n,
    }
}
fn tensor_cells() -> usize {
    match CELLS.get() {
        0 => memory_cells(),
        n => n,
    }
}
/// As many Float64 numbers as the memory limit holds. A host without a limit,
/// such as a browser, cannot report a failed allocation, so it gets a fixed size.
fn memory_cells() -> usize {
    match crate::memory::limit() {
        n if n < isize::MAX as usize => n / 8,
        _ if cfg!(target_family = "wasm") => 1 << 24,
        _ => 1 << 28,
    }
}
pub(crate) mod binary;
use ebo_numeric::{self as dense, math32};
pub use ebo_numeric::{use_fast_math, use_vendor_math};
mod calls;
mod capabilities;
mod cards;
mod checks;
mod collections;
pub mod identity;
mod records;
mod columns;
mod packed;
mod segments;
pub mod text;
mod texts;
mod tree;
pub use packed::{Packed, Short, compress_packed, pack as pack_column};
pub use segments::validate_segments;
pub use texts::{
    Store, Stores, compress_text_store, compress_text_store_with, date, moment, pack_texts,
};
mod computation;
mod dependency;
mod discovery;
mod fuse;
mod integers;
mod json;
mod keys;
mod linalg;
pub mod live;
mod remember;
mod scopes;
mod scoring;
mod stack;
mod values;
pub mod vm;
pub(crate) use calls::builtin_signature;

pub use checks::{CHECKS_PER_SITE, Omitted};
pub(crate) use values::Near;
pub use values::{Fields, Items, Map};
pub mod execution;
mod expr;
mod facets;
pub(crate) mod fast;
pub mod fast_rp;
pub mod features;
pub mod graph_embedding;
mod graph_program;
pub use graph_program::scoped::{
    Emission, ExecutionContext as ContextSnapshot, ScopeSession, invoke_scoped, scope_json,
};
pub mod graph_similarity;
pub mod labeled;
mod logic;
pub use logic::code;
mod messages;
mod names;
pub mod native;
pub mod network;
mod neural;
mod numeric;
mod ordered;
pub mod parallel;
pub(crate) mod portable;
pub mod stream;
mod xml;
pub use portable::{decode, encode};
pub mod traversal;
pub use neural::TrainingCheck;
pub use numeric::{Dual, Unary};
mod empty;
mod queries;
#[cfg(test)]
mod registry_tests;
mod relations;
pub mod session;
mod tensor;
pub mod training;
mod transformer;
pub mod weights;
pub use transformer::{KvBudget, KvCache, probe_metal, quantize_rows};
mod typing;
pub mod vector;

use crate::{
    Ground,
    algebra::{Key, Plan, Rows},
    view::{Data, View},
};
use ebo_core::Iri;
use ebo_modules::{BindingId, KindOfBinding, ModuleId, Problem, Program, Result, Source};
use ebo_syntax::{Kind, Node};
use std::{
    collections::{BTreeMap, HashMap},
    rc::Rc,
};

/// A source is read relative to the module which declared the load.
pub type Reader<'a> = dyn FnMut(&str, &str) -> std::result::Result<Source, String> + 'a;
pub type Instance = usize;
/// Elements one list expression may produce.
const LIST_LIMIT: usize = 1 << 24;

#[derive(Clone)]
pub struct Candidate {
    pub value: Value,
    pub origins: Vec<String>,
}

/// One name of a namespace, with the place that gave it.
#[derive(Clone)]
pub struct Named {
    pub name: String,
    pub value: Rc<Value>,
    pub origin: String,
}

/// Lists, frames and records hold values in place, so a kind of value that
/// needs more than two words keeps them behind a pointer. The layout is fixed
/// for the machine code in `fast`.
#[derive(Clone)]
#[repr(u8)]
pub enum Value {
    // Machine code tells the first nine apart by their order.
    /// JSON null. A missing field has no value at all.
    Null,
    Bool(bool),
    Integer(i64),
    String(text::Text),
    List(Items),
    Tuple(Items),
    Record(Fields),
    Residual(crate::exact::Expr),
    Pattern(Box<Plan>),
    RuleProof(Rc<crate::logic::RuleProof>),
    RuleDiscovery(Rc<crate::logic::RuleDiscovery>),
    RulePlan(Rc<crate::logic::RulePlan>),
    VerifiedCode(Rc<ebo_code::Verified>),
    Syntax(Rc<crate::syntax_graph::Syntax>),
    ResourceSyntax(Rc<crate::syntax_graph::ResourceSyntax>),
    Clause(Rc<crate::logic::Clause>),
    Theory(Rc<crate::logic::Policy>),
    Derivation(Rc<crate::logic::Derivation>),
    Evidence(Rc<crate::logic::Evidence>),
    /// A symbolic graph, row set or claim, used to check a proof.
    Question(Box<crate::logic::replay::Question>),
    Iri(Iri),
    Term(Ground),
    Vocabulary(Iri),
    Bytes(Rc<ebo_binary::Bytes>),
    Dense(Box<ebo_binary::Tensor>),
    Stream(Box<stream::Stream>),
    Optimizer(Rc<training::State>),
    Quantized(Rc<weights::Weight>),
    Labeled(Rc<labeled::Labeled>),
    Cells(Rc<features::Cells>),
    Mapped(Rc<crate::tensor::Axis>, Rc<Vec<Value>>),
    Axis(Rc<crate::tensor::Axis>),
    Keyed(Rc<crate::tensor::Keyed>),
    Tensor(Rc<crate::tensor::Relation>),
    Placement(Rc<crate::tensor::Placement>),
    DotCheck(Rc<crate::tensor::DotCheck>),
    Float(crate::tensor::Float),
    Frame(Rc<crate::neural::Frame>),
    Backward(Rc<crate::neural::Backward>),
    Dual(Dual),
    Tracked(Box<ad::Var>),
    Unary(Unary),
    Gradient(Rc<Value>),
    Jacobian(Rc<Value>),
    Distribution(Rc<Vec<Value>>),
    Shard(Rc<Vec<(crate::exact::Number, crate::exact::Number)>>),
    Training(Rc<crate::neural::device::Training>),
    TrainingCheck(Rc<TrainingCheck>),
    PoolPlan(Rc<crate::execution::PoolPlan>),
    PoolRun(Rc<crate::execution::PoolRun>),
    Representation(Rc<crate::representation::Representation>),
    Index(Rc<crate::representation::Index>),
    LookupTable(Rc<crate::representation::lookup::LookupTable>),
    Deployment(Rc<crate::distributed::Deployment>),
    Preview(Rc<crate::distributed::Preview>),
    QueryPlan(Rc<crate::execution::QueryPlan>),
    Execution(Rc<crate::execution::Execution>),
    CountPlan(Rc<crate::discovery::CountPlan>),
    Discovery(Rc<serde_json::Value>),
    Linear(crate::tensor::Precision, crate::tensor::LinearOp),
    Exact(Box<crate::exact::Atom>),
    Solution(Rc<crate::exact::Solution>),
    Fixed(Rc<crate::exact::Fixed>),
    Claim(Rc<crate::exact::Claim>),
    Proof(crate::exact::Proof),
    Rule(crate::exact::Rule),
    Partial(Rc<Partial>),
    /// A function of the compact form. It never leaves a run of `fast`.
    Compiled(Rc<fast::Closure>),
    /// A function that keeps its answers.
    Remembered(Rc<remember::Remembered>),
    Calculation {
        subject: Rc<Value>,
        reductions: Box<Vec<Rc<crate::exact::Reduction>>>,
    },
    Map(values::Map),
    Native(ebo_modules::standard::Native),
    ResourceRoot(Instance, Box<String>),
    Projection(Rc<Value>, Box<std::collections::BTreeSet<String>>),
    Module(Instance),
    /// Shared, since the weights of a model are one with hundreds of names.
    Namespace(Rc<Vec<Value>>),
    Single(Box<Named>),
    Candidates(Box<Vec<Candidate>>),
    Function(Instance, BindingId),
    Graph(Rc<Data>),
    Description(Rc<crate::exchange::Description>),
    Snapshot(Rc<View>),
    Watch(Rc<crate::incremental::Watch>),
    Cards(Rc<crate::interactive::Cards>),
    Selection(Rc<crate::interactive::Cards>, Rc<crate::interactive::Key>),
    Interaction(Rc<serde_json::Value>),
    Traversal(Rc<traversal::Traversal>),
    Shape(Rc<traversal::Shape>),
    Relationship(Rc<traversal::Relation>),
    Rows(Rc<Rows>),
    Validation(Rc<crate::validation::Report>),
    Type(Box<crate::types::Type>),
    Check(Rc<crate::types::Check>),
    Explanation {
        negative: bool,
        rows: Rc<Rows>,
        key: Box<Key>,
    },
    /// Every row that agrees with the chosen columns. The rows stay shared.
    Explanations {
        rows: Rc<Rows>,
        selection: Box<Rc<crate::algebra::Selection>>,
    },
    LiveSubscription(Rc<live::Source>),
    LiveProcess(Rc<live::Definition>),
    ExecutionContext(Rc<ContextSnapshot>),
    Emission(Rc<Emission>),
}
const _: () = assert!(size_of::<Value>() == 24);

impl Value {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::RuleProof(_) => "ruleProof",
            Self::RuleDiscovery(_) => "ruleDiscovery",
            Self::RulePlan(_) => "rulePlan",
            Self::VerifiedCode(_) => "verifiedCode",
            Self::ExecutionContext(_) => "executionContext",
            Self::Emission(_) => "emission",
            Self::Syntax(_) | Self::ResourceSyntax(_) => "syntax",
            Self::Clause(_) => "clause",
            Self::Theory(_) => "theory",
            Self::Derivation(_) => "derivation",
            Self::Evidence(_) => "evidence",
            Self::Question(q) => q.kind(),
            Self::Iri(_) => "IRI",
            Self::Term(_) => "RDF term",
            Self::Vocabulary(_) => "vocabulary",
            Self::String(_) => "string",
            Self::Bytes(_) => "bytes",
            Self::Dense(_) => "tensor",
            Self::Stream(_) => "random stream",
            Self::Optimizer(_) => "optimizer",
            Self::Quantized(_) => "quantized weight",
            Self::Labeled(_) => "keyed tensor",
            Self::Cells(_) => "feature cells",
            Self::Mapped(..) => "keyed map",
            Self::Integer(_) => "integer",
            Self::Axis(_) => "axis",
            Self::Keyed(_) => "keyed vector",
            Self::Tensor(_) => "weighted relation",
            Self::Placement(_) => "placement",
            Self::DotCheck(_) => "numerical comparison",
            Self::Float(_) => "floating scalar",
            Self::Frame(_) => "neural frame",
            Self::Backward(_) => "frame pullback",
            Self::Dual(_) => "dual number",
            Self::Tracked(x) if x.layout().rank() == 0 => "floating scalar",
            Self::Tracked(_) => "tensor",
            Self::Unary(_) | Self::Gradient(_) | Self::Jacobian(_) => "function",
            Self::Distribution(_) => "distribution",
            Self::Shard(_) => "scored shard",
            Self::Training(_) => "training step",
            Self::TrainingCheck(_) => "training check",
            Self::Discovery(_) => "discovery report",
            Self::PoolPlan(_) => "compiled pool",
            Self::PoolRun(_) => "pool execution",
            Self::Representation(_) => "representation",
            Self::Index(_) => "index",
            Self::LookupTable(_) => "lookupTable",
            Self::Deployment(_) => "deployment",
            Self::Preview(_) => "placement preview",
            Self::QueryPlan(_) => "compiled query",
            Self::Execution(_) => "query execution",
            Self::CountPlan(_) => "count plan",
            Self::Linear(..) => "linear algebra operation",
            Self::Exact(a) => a.kind(),
            Self::Residual(_) => "residual",
            Self::Solution(_) => "solution",
            Self::Fixed(_) => "fixed point",
            Self::Claim(_) => "claim",
            Self::Proof(_) => "proof",
            Self::Rule(_) => "rule",
            Self::Partial(_) | Self::Remembered(_) | Self::Compiled(_) => "function",
            Self::Calculation { .. } => "explanation",
            Self::Null => "null",
            Self::Bool(_) => "boolean",
            Self::List(_) => "list",
            Self::Tuple(_) => "tuple",
            Self::Map(_) => "map",
            Self::Record(_) => "record",
            Self::Native(ebo_modules::standard::Native::Declaration(n))
                if ebo_modules::standard::is_type(n) =>
            {
                "type"
            }
            Self::Native(ebo_modules::standard::Native::Declaration(_)) => "function",
            Self::ResourceRoot(..) | Self::Projection(..) | Self::Native(_) => "namespace",
            Self::Module(_) => "module",
            Self::Namespace(_) | Self::Single(_) => "namespace",
            Self::Candidates(_) => "candidates",
            Self::Function(_, _) => "function",
            Self::Graph(_) => "graph",
            Self::Description(_) => "description",
            Self::Snapshot(_) => "snapshot",
            Self::Watch(_) => "watch",
            Self::LiveSubscription(_) => "liveSubscription",
            Self::LiveProcess(_) => "liveProcess",
            Self::Cards(_) => "cards",
            Self::Selection(..) => "selection",
            Self::Interaction(_) => "interaction report",
            Self::Pattern(_) => "pattern",
            Self::Traversal(_) => "path",
            Self::Shape(_) => "shape",
            Self::Relationship(_) => "relationship",
            Self::Rows(_) => "rows",
            Self::Validation(_) => "validation report",
            Self::Type(_) => "type",
            Self::Check(_) => "type check",
            Self::Explanation { .. } | Self::Explanations { .. } => "explanation",
        }
    }

    fn label(mut self, name: &str) -> Self {
        if let Self::Pattern(ref mut plan) = self {
            plan.label = name.into();
        }
        self
    }

    pub(crate) fn as_ground(&self) -> Option<Ground> {
        match self {
            Self::Iri(i) => Some(Ground::Iri(i.clone())),
            Self::Term(t) => Some(t.clone()),
            Self::String(s) if quotable(s) => Some(Ground::Other(quoted(s).into())),
            Self::String(s) => {
                Some(oxrdf::Term::Literal(oxrdf::Literal::new_simple_literal(s.as_str())).into())
            }
            Self::Bool(b) => Some(oxrdf::Term::Literal((*b).into()).into()),
            Self::Integer(i) => Some(oxrdf::Term::Literal((*i).into()).into()),
            Self::Exact(atom)
                if let crate::exact::Atom::Num(n) = &**atom
                    && n.is_integer() =>
            {
                Some(
                    oxrdf::Term::Literal(oxrdf::Literal::new_typed_literal(
                        n.to_string(),
                        oxrdf::vocab::xsd::INTEGER,
                    ))
                    .into(),
                )
            }
            _ => None,
        }
    }
}

#[derive(Clone)]
pub struct Partial {
    frame: Env,
    binding: BindingId,
    group: usize,
}

pub struct Report {
    pub reductions: Vec<Rc<crate::exact::Reduction>>,
    /// Type checks in evaluation order. A place that repeats a successful
    /// check keeps its first [`CHECKS_PER_SITE`].
    pub checks: Vec<crate::types::Check>,
    /// The places where more checks succeeded than `checks` lists.
    pub omitted: Vec<Omitted>,
    pub values: Vec<(String, Value)>,
    pub observations: Vec<Value>,
    /// Likely mistakes that leave the result valid, such as a property that
    /// occurs in an empty query and nowhere in its graph.
    pub warnings: Vec<Problem>,
}

#[derive(Copy, Clone, Default, PartialEq, Eq)]
enum Demand {
    #[default]
    Value,
    // Retain direct arithmetic so reduction can expose every step.
    Trace,
    // Preserve arithmetic failure as part of an inspectable solver goal.
    Goal,
    // Keep the antecedent so vacuous laws cannot pass as proofs.
    Law,
}

#[derive(Default, Clone)]
struct Env {
    instance: Instance,
    locals: values::Locals,
    slots: Vec<Value>,
}

// Keep the evidence of a forced binding with its value. A later selection
// may reach a cached declaration through several aliases or in checked mode.
#[derive(Default)]
struct Evidence {
    reductions: BTreeMap<usize, Rc<crate::exact::Reduction>>,
    checks: checks::Checks,
    failure: Option<Rc<Problem>>,
}

impl Evidence {
    fn include(&mut self, source: &Self, strict: bool) -> Result<()> {
        if let Some(err) = &source.failure {
            if strict {
                return Err(err.as_ref().clone());
            }
            self.failure.get_or_insert_with(|| err.clone());
        }
        for (&id, reduction) in &source.reductions {
            self.reductions
                .entry(id)
                .or_insert_with(|| reduction.clone());
        }
        self.checks.include(&source.checks);
        Ok(())
    }

    fn describe(&self, report: &mut Report) {
        report.checks = self.checks.report();
        report.omitted = self.checks.omitted();
        report.reductions = self.reductions.values().cloned().collect();
    }
}

struct Cached {
    value: Value,
    evidence: Evidence,
}

type Natives = std::collections::HashMap<(ModuleId, Node), Option<String>>;
type Tails = std::collections::HashMap<(ModuleId, Node), bool>;
type Sites = std::collections::HashMap<(ModuleId, ebo_syntax::TextRange), String>;

/// What the source alone decides. A prepared program keeps it between calls.
#[derive(Default)]
struct Lookups {
    pool: Option<Rc<fast::Pool>>,
    natives: Natives,
    tails: Tails,
    sites: Sites,
}

struct ExecutionContext {
    cancelled: bool,
    journal: execution::Execution,
    parent: usize,
    cached_work: rustc_hash::FxHashMap<(Instance, BindingId), usize>,
}

pub struct Engine<'p> {
    execution: Option<Box<ExecutionContext>>,
    vm: Option<vm::Vm>,
    #[cfg(all(feature = "jit", not(target_family = "wasm")))]
    jit: Option<native::jit::Cache>,
    /// Functions in their compact form, and runs of it that are open.
    pool: Option<Rc<fast::Pool>>,
    /// Frames of functions that outlived the run that made them.
    frames: fast::Frames,
    /// Leave every call to the evaluator.
    program: &'p Program,
    read: &'p mut Reader<'p>,
    instances: Vec<ModuleId>,
    captures: HashMap<Instance, Env>,
    // Bindings forced since the outermost open block, in order.
    forced: Vec<(Instance, BindingId)>,
    open_blocks: usize,
    schemas: Vec<Rc<traversal::Schema>>,
    opened: HashMap<(Instance, ebo_syntax::TextRange), Cached>,
    datasets: HashMap<Instance, Rc<Data>>,
    closed_views: HashMap<*const Data, Rc<crate::view::View>>,
    feature_reads: Vec<Vec<Rc<traversal::Traversal>>>,
    cache: HashMap<(Instance, BindingId), Cached>,
    active: Vec<(Instance, BindingId)>,
    inputs: BTreeMap<String, Value>,
    fusion: bool,
    score_cache: scoring::Cache,
    dense_plans: BTreeMap<String, usize>,
    dense_metal: bool,
    kernels: ad::Kernels,
    kv: Option<KvCache>,
    fold_trace: Option<Vec<ebo_binary::Tensor>>,
    warnings: Vec<Problem>,
    semantic_trace: Option<Box<semantic_trace::Trace>>,
    observations: Option<session::Journal<'p>>,
    graph_inputs: HashMap<String, String>,
    graph_scope: usize,
    evidence: Evidence,
    next_check: usize,
    depth: usize,
    /// The standard function that each place in the source names, if any.
    natives: std::cell::RefCell<Natives>,
    /// Whether each function body can end in a jump.
    tails: std::cell::RefCell<Tails>,
    /// Places in the source as text. Finding a line reads the file up to it.
    sites: std::cell::RefCell<Sites>,
    /// Bytes of stack added so far for deep recursion.
    stack: usize,
    // Steps one loop may take before it stops with an error.
    loop_limit: usize,
    /// Nesting allowed where the stack cannot be measured.
    unmeasured: usize,
    page_reader: Option<&'p graph_program::PageReader<'p>>,
    graph_fuel: Option<usize>,
    scope_calls: Option<Box<BTreeMap<String, usize>>>,
    scope_matchers: Option<Box<graph_program::TextMatchers>>,
    differentiating: bool,
    tape: Option<ad::Tape>,
    ad_depth: usize,
    ad_frames: Vec<Instance>,
    in_batch: bool,
    mapping_remaining: std::cell::Cell<usize>,
    scorer: Option<(crate::neural::Model, Option<crate::neural::Grant>)>,
    live_ranker: Option<crate::interactive::LiveRanker>,
    device: Option<crate::neural::device::Runner>,
    strict: bool,
    /// Describe snapshots, rules and queries instead of evaluating them.
    symbolic: bool,
    // Pure arithmetic inside an unresolved branch must stay suspended.
    suspended: usize,
    demand: Demand,
}

impl<'p> Engine<'p> {
    pub fn new(program: &'p Program, read: &'p mut Reader<'p>) -> Self {
        Self {
            execution: None,
            program,
            read,
            vm: None,
            #[cfg(all(feature = "jit", not(target_family = "wasm")))]
            jit: None,
            pool: None,
            frames: fast::Frames::default(),
            instances: (0..program.modules().len()).collect(),
            captures: HashMap::new(),
            forced: vec![],
            open_blocks: 0,
            schemas: Vec::new(),
            opened: HashMap::new(),
            datasets: HashMap::new(),
            closed_views: HashMap::new(),
            feature_reads: vec![],
            cache: HashMap::new(),
            active: Vec::new(),
            inputs: BTreeMap::new(),
            fusion: true,
            score_cache: Default::default(),
            dense_plans: BTreeMap::new(),
            dense_metal: false,
            kernels: ad::Kernels::default(),
            kv: None,
            fold_trace: None,
            warnings: vec![],
            semantic_trace: None,
            observations: None,
            graph_inputs: HashMap::new(),
            graph_scope: 0,
            evidence: Evidence::default(),
            next_check: 0,
            depth: 0,
            natives: Default::default(),
            tails: Default::default(),
            sites: Default::default(),
            stack: 0,
            loop_limit: usize::MAX,
            unmeasured: stack::FIXED,
            page_reader: None,
            graph_fuel: None,
            scope_calls: None,
            scope_matchers: None,
            differentiating: false,
            tape: None,
            ad_depth: 0,
            ad_frames: vec![],
            in_batch: false,
            mapping_remaining: std::cell::Cell::new(neural::LIMIT),
            scorer: None,
            live_ranker: None,
            device: None,
            strict: false,
            symbolic: false,
            suspended: 0,
            demand: Demand::Value,
        }
    }

    /// Stop any single loop after a number of steps. An editor evaluates
    /// unfinished programs, where nobody is there to interrupt one.
    pub fn limit_loops(mut self, steps: usize) -> Self {
        self.loop_limit = steps;
        self
    }

    /// One evaluation of a graph expression allocates one scope. References
    /// to a cached binding keep its scope across uses and module aliases.
    fn own_graph(&mut self, env: &Env, mut data: Data) -> Value {
        self.graph_scope += 1;
        data.source.push_str(&format!(
            " instance {} scope {}",
            env.instance, self.graph_scope
        ));
        Value::Graph(Rc::new(data))
    }

    pub fn module_of(&self, instance: Instance) -> ModuleId {
        self.instances[instance]
    }

    fn error(
        &self,
        env: &Env,
        node: &Node,
        code: &'static str,
        message: impl Into<String>,
    ) -> Problem {
        self.program
            .error(self.module_of(env.instance), node, code, message)
    }

    fn fault(&self, env: &Env, node: &Node, f: crate::reason::Fault) -> Problem {
        let mut p = self.error(env, node, f.code, f.message);
        p.notes = f.notes;
        p
    }

    fn site(&self, env: &Env, node: &Node) -> String {
        let module = self.module_of(env.instance);
        let range = node.text_range();
        self.sites
            .borrow_mut()
            .entry((module, range))
            .or_insert_with(|| self.program.module(module).source.site(range))
            .clone()
    }

    /// Force just one root export. Other exports and all top-level queries
    /// stay dormant. This also permits inspecting a grounded part of a cycle.
    /// A fresh evaluation with explicit numeric model inputs. No implicit
    /// filesystem or graph access. Inputs never replace lexical bindings.
    pub fn inference(
        program: &'p Program,
        read: &'p mut Reader<'p>,
        inputs: BTreeMap<String, Value>,
    ) -> Self {
        let mut engine = Self::new(program, read);
        engine.inputs = inputs;
        engine
    }

    /// Retain shared handles to dense fold inputs for a diagnostic forward pass.
    pub fn trace_folds(&mut self) {
        self.fold_trace = Some(Vec::new());
    }

    pub fn take_fold_trace(&mut self) -> Vec<ebo_binary::Tensor> {
        self.fold_trace.take().unwrap_or_default()
    }

    pub fn select(&mut self, path: &str) -> Result<Value> {
        let root = self.program.module(0).parse.root();
        let env = Env::default();
        let mut parts = path.split("::");
        let first = parts.next().unwrap();
        let mut value = if self.program.module(0).explicit()
            && let Some(id) = self.program.lexical(0, first, &root)?
        {
            self.force(0, id)?
        } else {
            self.member(&env, &root, Value::Module(0), first)?
        };
        for part in parts {
            value = self.member(&env, &root, value, part)?;
        }
        Ok(value)
    }

    /// Observe a regular run without enabling debugger mode or changing demand.
    pub fn run_observed(
        &mut self,
        select: Option<&str>,
        checked: bool,
        journal: &execution::Execution,
    ) -> Result<Report> {
        self.observe_execution(journal, |engine| {
            if checked {
                engine.run_checked(select)
            } else {
                engine.run(select)
            }
        })
    }

    fn observe_execution<T>(
        &mut self,
        journal: &execution::Execution,
        run: impl FnOnce(&mut Self) -> Result<T>,
    ) -> Result<T> {
        let Some(root) = journal.begin(execution::Kind::Evaluation, None, None) else {
            return run(self);
        };
        let (result, _) = self.with_execution(&root, run);
        root.finish_evaluation(&result);
        result
    }

    // Live callbacks also enter the ordinary evaluator. Retain the typed
    // cancellation outcome before the live API adds its string diagnostics.
    fn with_execution<T>(
        &mut self,
        parent: &execution::Task,
        run: impl FnOnce(&mut Self) -> T,
    ) -> (T, bool) {
        let previous = self.execution.replace(Box::new(ExecutionContext {
            cancelled: false,
            journal: parent.journal(),
            parent: parent.id(),
            cached_work: Default::default(),
        }));
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(self)));
        let current = std::mem::replace(&mut self.execution, previous).unwrap();
        let result = result.unwrap_or_else(|panic| std::panic::resume_unwind(panic));
        (result, current.cancelled)
    }

    fn execution_task(
        &self,
        kind: execution::Kind,
        module: ModuleId,
        node: &Node,
    ) -> Option<execution::Task> {
        let context = self.execution.as_ref()?;
        context.journal.task(
            kind,
            Some(context.parent),
            Some(Self::occurrence(module, node)),
            vec![],
            execution::Work::Unknown,
        )
    }

    fn begin_execution_task(
        &self,
        kind: execution::Kind,
        module: ModuleId,
        node: &Node,
    ) -> Option<execution::Task> {
        let context = self.execution.as_ref()?;
        context.journal.begin(kind, Some(context.parent), Some(Self::occurrence(module, node)))
    }

    fn occurrence(module: ModuleId, node: &Node) -> execution::Occurrence {
        let range = node.text_range();
        execution::Occurrence {
            module,
            start: range.start().into(),
            end: range.end().into(),
        }
    }

    fn map_task(
        &self,
        module: ModuleId,
        node: &Node,
        total: usize,
    ) -> Option<execution::Task> {
        let mut task = self.execution_task(execution::Kind::NativeMap, module, node)?;
        task.mapped(0, total);
        task.start(None);
        Some(task)
    }

    fn execute_started<T>(
        &mut self,
        task: execution::Task,
        work: impl FnOnce(&mut Self) -> Result<T>,
    ) -> Result<T> {
        let current = &mut self.execution.as_mut().unwrap().parent;
        let previous = std::mem::replace(current, task.id());
        let result = work(self);
        self.execution.as_mut().unwrap().parent = previous;
        task.finish_evaluation(&result);
        result
    }

    /// Require every evaluated promise and explicit validation to succeed
    /// before a result escapes, including results consumed by another call.
    pub fn run_checked(&mut self, select: Option<&str>) -> Result<Report> {
        self.strict = true;
        let result = self.run(select).and_then(|report| {
            // A watch is a handle. Only exposing the whole result requires
            // every exclusion. A selected whyNot can be decisive on its own.
            fn open(v: &Value) -> bool {
                match v {
                    Value::Watch(w) => w.incomplete(),
                    Value::List(items) | Value::Tuple(items) => items.iter().any(open),
                    Value::Record(fields) => fields.values().any(open),
                    _ => false,
                }
            }
            if report.values.iter().any(|(_, v)| open(v)) || report.observations.iter().any(open) {
                return Err(self.error(
                    &Env::default(),
                    &self.program.module(0).parse.root(),
                    "P004",
                    "incomplete anti-join input in watch",
                ));
            }
            Ok(report)
        });
        self.strict = false;
        result
    }

    fn checked(&mut self, check: crate::types::Check) {
        self.evidence.checks.insert(self.next_check, check);
        self.next_check += 1;
    }

    fn unmet(&mut self, failure: Problem) -> Result<()> {
        if self.strict {
            return Err(failure);
        }
        self.evidence
            .failure
            .get_or_insert_with(|| Rc::new(failure));
        Ok(())
    }

    pub fn run(&mut self, select: Option<&str>) -> Result<Report> {
        self.evidence = Evidence::default();
        let mut report = Report {
            reductions: Vec::new(),
            checks: Vec::new(),
            omitted: Vec::new(),
            values: Vec::new(),
            observations: Vec::new(),
            warnings: Vec::new(),
        };
        if let Some(name) = select {
            report.values.push((name.into(), self.select(name)?));
            self.evidence.describe(&mut report);
            report.warnings = std::mem::take(&mut self.warnings);
            return Ok(report);
        }
        let env = Env::default();
        self.preflight(&env)?;
        let entry = self.program.module(0);
        for (id, b) in self.program.bindings().filter(|(_, b)| b.owner == 0) {
            if matches!(b.kind, KindOfBinding::Value | KindOfBinding::Selective(_)) {
                let value = self.force(0, id)?;
                report.values.push((b.name.text().into(), value));
            }
        }
        let mut facts = false;
        for node in &entry.statements {
            if node.kind() == Kind::TargetShape {
                continue;
            }
            if matches!(node.kind(), Kind::Fact | Kind::NamedGraph) {
                facts = true;
                continue;
            }
            report.observations.push(self.eval(&env, node)?);
        }
        if facts {
            report.observations.push(if entry.explicit() {
                Value::Graph(self.resource_data(0)?)
            } else {
                self.graph(&env, &entry.parse.root())?
            });
        }
        self.evidence.describe(&mut report);
        report.warnings = std::mem::take(&mut self.warnings);
        Ok(report)
    }

    /// The question that a named claim asks, or else the program's only `why`
    /// statement. Rules, inference and queries stay unevaluated.
    pub fn question(&mut self, name: Option<&str>) -> Result<crate::logic::replay::Question> {
        use crate::logic::replay::UNDECIDED;
        UNDECIDED.set(false);
        self.symbolic = true;
        let value = self.claim(name);
        self.symbolic = false;
        let text = match value? {
            _ if UNDECIDED.take() => {
                "this program compares graphs or rows, which has no proof replay".to_owned()
            }
            Value::Question(q) if matches!(q.kind(), "explanation" | "evidence") => return Ok(*q),
            Value::Calculation { .. } => "why over a calculation has no proof replay".to_owned(),
            v => format!("expected a why or evidenceFor result, got {}", v.kind()),
        };
        let site = self.program.module(0).parse.root();
        Err(self.error(&Env::default(), &site, "K001", text))
    }

    /// Evaluate the claim that `question` describes, with its witnesses.
    pub fn answer(&mut self, name: Option<&str>) -> Result<Value> {
        self.claim(name)
    }

    fn claim(&mut self, name: Option<&str>) -> Result<Value> {
        self.strict = true;
        let result = self.preflight(&Env::default()).and_then(|()| match name {
            Some(name) => self.select(name),
            None => {
                let env = Env::default();
                let module = self.program.module(0);
                let mut found = module.statements.iter().filter(|n| {
                    n.kind() == Kind::Call
                        && n.first_child().is_some_and(|head| {
                            self.native_name(&env, &head).as_deref() == Some("why")
                        })
                });
                let (first, second) = (found.next(), found.next());
                match (first, second) {
                    (Some(node), None) => self.eval(&env, node),
                    (_, extra) => {
                        let text = if extra.is_some() {
                            "this program asks why more than once"
                        } else {
                            "this program has no why statement of its own"
                        };
                        Err(self.error(
                            &env,
                            extra.unwrap_or(&module.parse.root()),
                            "K001",
                            format!("{text}. Give one why or evidenceFor result a name and pass that name"),
                        ))
                    }
                }
            }
        });
        self.strict = false;
        result
    }

    fn eval(&mut self, env: &Env, node: &Node) -> Result<Value> {
        self.work(env, node, true)
    }

    /// Evaluate a node that has no compact form of its own.
    fn direct(&mut self, env: &Env, node: &Node) -> Result<Value> {
        self.work(env, node, false)
    }

    fn work(&mut self, env: &Env, node: &Node, compact: bool) -> Result<Value> {
        self.graph_charge(env, node)?;
        if self.graph_fuel.is_some() && self.depth >= graph_program::DEPTH {
            return Err(self.error(env, node, "M008", "graph program recursion limit"));
        }
        if self.depth == 0 {
            self.mapping_remaining.set(neural::LIMIT);
        }
        if let Some(message) = crate::memory::exceeded() {
            return Err(self.error(env, node, "M009", message));
        }
        if self.depth >= self.loop_limit {
            return Err(self.error(env, node, "M008", stack::TOO_DEEP));
        }
        let Some(more) = stack::Room::check(self.depth, &mut self.stack, self.unmeasured) else {
            return Err(self.error(env, node, "M008", stack::TOO_DEEP));
        };
        self.depth += 1;
        let result = more.run(|| {
            if self.watched() && self.tape.is_none() && !self.differentiating {
                self.bytecode(env, node)
            } else if compact && let Some(answer) = self.compact(env, node) {
                answer
            } else {
                self.expression(env, node)
            }
        });
        self.depth -= 1;
        self.stack -= more.bytes();
        if let Some(trace) = &mut self.semantic_trace {
            trace.value(node, env.instance, &result);
        }
        if self.graph_fuel.is_some() {
            if let Ok(value) = &result {
                graph_program::shallow_bound(value)
                    .map_err(|e| self.error(env, node, "M009", e))?;
            }
        }
        result
    }
}

/// Whether text needs no escapes but those of `quoted`. The bytes left out
/// begin control characters and the code points U+FFFE and U+FFFF.
fn quotable(text: &str) -> bool {
    text.bytes().all(|b| b >= b' ' && b != 0x7F && b != 0xEF)
}

/// Text as an RDF literal. Map keys need this often, and the general form
/// writes one character at a time.
fn quoted(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    let mut rest = text;
    while let Some(at) = rest.find(['"', '\\']) {
        out.push_str(&rest[..at]);
        out.push('\\');
        out.push_str(&rest[at..=at]);
        rest = &rest[at + 1..];
    }
    out.push_str(rest);
    out.push('"');
    out
}

/// Run one source-defined transformation with host-owned arguments. This
/// entry point has no graph loader, network resolver or neural grants.
pub fn offline_call(program: &Program, name: &str, values: Vec<Value>) -> Result<Value> {
    call_within(stack::FIXED, program, None, name, values, None)
}

/// Invoke an ordinary source-defined function while a host reads its journal.
pub fn offline_call_observed(
    program: &Program,
    name: &str,
    values: Vec<Value>,
    journal: &execution::Execution,
) -> Result<Value> {
    call_within(stack::FIXED, program, None, name, values, Some(journal))
}

/// `offline_call` with room for programs that ship with Ebo and bound their
/// own recursion, and with functions that were lowered before.
fn call_within(
    unmeasured: usize,
    program: &Program,
    pool: Option<Rc<fast::Pool>>,
    name: &str,
    values: Vec<Value>,
    journal: Option<&execution::Execution>,
) -> Result<Value> {
    let mut deny = |_: &str, _: &str| Err("offline transformation cannot read graphs".into());
    let mut engine = Engine::new(program, &mut deny);
    let run = |engine: &mut Engine<'_>| {
        let env = Env::default();
        engine.strict = true;
        engine.unmeasured = unmeasured;
        if !pool.as_ref().is_some_and(|p| p.checked.get()) {
            engine.preflight(&env)?;
        }
        if let Some(pool) = pool {
            pool.checked.set(true);
            engine.pool = Some(pool);
        }
        let target = engine.select(name)?;
        let site = program.module(0).parse.root();
        let args = calls::Args {
            positional: vec![site.clone(); values.len()],
            named: BTreeMap::new(),
        };
        engine.invoke(&env, &site, target, &args, Some(values))
    };
    if let Some(journal) = journal {
        engine.observe_execution(journal, run)
    } else {
        run(&mut engine)
    }
}

/// One exported function of a prepared program.
pub type Caller<'a> = dyn FnMut(&str, Vec<Value>) -> Result<Value> + 'a;

/// Check a program once and call its functions many times, with the same
/// limits as `offline_call`. For servers, whose requests are short.
pub fn offline_calls<T>(program: &Program, work: impl FnOnce(&mut Caller<'_>) -> T) -> Result<T> {
    let mut deny = |_: &str, _: &str| Err("offline transformation cannot read graphs".into());
    let mut engine = Engine::new(program, &mut deny);
    engine.prepare_skill()?;
    Ok(work(&mut |name, values| engine.skill_call(name, values)))
}

// One prepared session can replay a finite domain without reparsing the
// program or rechecking every unused definition on each transition.
impl Engine<'_> {
    /// Run hot numeric functions as machine code. Outside the virtual machine
    /// a report lists every check that passed, so only a function that would
    /// record none while it runs is compiled there.
    #[cfg(all(feature = "jit", not(target_family = "wasm")))]
    pub fn enable_jit(&mut self) {
        self.jit.get_or_insert_default();
    }

    /// Ask for the optional JIT without silently selecting the interpreter.
    pub fn try_enable_jit(&mut self) -> std::result::Result<(), String> {
        #[cfg(all(feature = "jit", not(target_family = "wasm")))]
        {
            self.enable_jit();
            Ok(())
        }
        #[cfg(not(all(feature = "jit", not(target_family = "wasm"))))]
        Err("JIT backend is not available in this build".into())
    }

    /// Answer a call from machine code. The arguments already satisfy the
    /// parameter types. `None` leaves the call to the ordinary path, which
    /// also explains any failure.
    fn compiled(&mut self, env: &Env, id: ebo_modules::BindingId, params: &Node) -> Option<Value> {
        #[cfg(all(feature = "jit", not(target_family = "wasm")))]
        {
            let program = self.program;
            if self.vm.as_ref().is_some_and(|vm| vm.watched())
                || self.demand != Demand::Value
                || self.differentiating
                || self.symbolic
                || self.tape.is_some()
                || self.suspended != 0
                || self.graph_fuel.is_some()
                || !self.inputs.is_empty()
            {
                return None;
            }
            let arguments = params
                .children()
                .filter_map(|p| env.locals.get(p.first_token()?.text()));
            let alone = self.vm.is_none();
            self.jit.as_mut()?.call(program, id, arguments, alone, self.execution.as_deref())
        }
        #[cfg(not(all(feature = "jit", not(target_family = "wasm"))))]
        {
            let _ = (env, id, params);
            None
        }
    }

    fn swap_lookups(&mut self, kept: &mut Lookups) {
        std::mem::swap(self.natives.get_mut(), &mut kept.natives);
        std::mem::swap(self.tails.get_mut(), &mut kept.tails);
        std::mem::swap(self.sites.get_mut(), &mut kept.sites);
        std::mem::swap(&mut self.pool, &mut kept.pool);
    }
    pub(crate) fn prepare_skill(&mut self) -> Result<()> {
        self.strict = true;
        self.preflight(&Env::default())
    }
    pub(crate) fn skill_call(&mut self, name: &str, values: Vec<Value>) -> Result<Value> {
        self.prune_closed_view_cache();
        self.evidence = Evidence::default();
        self.mapping_remaining.set(neural::LIMIT);
        let target = self.select(name)?;
        let site = self.program.module(0).parse.root();
        let args = calls::Args {
            positional: vec![site.clone(); values.len()],
            named: BTreeMap::new(),
        };
        self.invoke(&Env::default(), &site, target, &args, Some(values))
    }
}
