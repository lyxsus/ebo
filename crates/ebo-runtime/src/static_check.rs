//! Conservative, graph-free analysis for the editor and CLI. Follow linked
//! function signatures, never call a function or read a graph. An unknown
//! value kind or a graph-dependent check is deferred to the selected view.
mod literals;
mod numerical;
mod paths;
mod products;
mod schemes;
pub(crate) mod semantic;
use crate::types::Type;
use ebo_modules::{BindingId, KindOfBinding, ModuleId, Problem, Program, Site};
use ebo_modules::{Target, standard::Native};
use ebo_syntax::{Kind, Node};
pub use semantic::semantic_graph;
use std::collections::{HashMap, HashSet};

type Sort = &'static str;
const UNKNOWN: Sort = "?";
type Params = HashMap<String, Sort>;

#[derive(Default)]
pub struct Analysis {
    pub bindings: Vec<(BindingId, Sort)>,
    /// Detailed root signatures when requested. A pure scheme can fail
    /// even for a valid dynamic definition, e.g. a heterogeneous list.
    pub schemes: HashMap<BindingId, Result<String, String>>,
    pub diagnostics: Vec<(Site, Problem)>,
    pub deferred: Vec<(Site, String)>,
    /// Potential scorer calls in linked declarations. A branch can remain
    /// unevaluated and a higher-order value can reveal more calls at runtime.
    pub host_calls: Vec<HostCall>,
}

impl Analysis {
    /// The kind of each definition's value, where it is known without running.
    pub fn kinds(&self) -> impl Iterator<Item = (BindingId, &'static str)> + '_ {
        self.bindings.iter().copied().filter(|b| b.1 != UNKNOWN)
    }
}

pub struct HostCall {
    pub site: Site,
    pub operation: String,
    pub backward: bool,
}
impl HostCall {
    pub fn requirement(&self) -> &'static str {
        if matches!(self.operation.as_str(), "observe" | "resolveCells") {
            "needs a session and an explicit grant for each channel"
        } else if self.backward {
            "needs --model, the forward score axis and a matching --allow-backward grant"
        } else {
            "needs --model and a matching feature contract"
        }
    }
}

struct Checker<'a> {
    program: &'a Program,
    active: HashSet<BindingId>,
    depth: usize,
    known: HashMap<BindingId, Sort>,
    report: Analysis,
}

/// The evaluator only needs sorts and obligations. Editors and type reports
/// can also request the complete rank-one signatures of local declarations.
pub fn analyze(program: &Program) -> Analysis {
    analyze_with(program, false)
}

pub fn analyze_types(program: &Program) -> Analysis {
    analyze_with(program, true)
}

/// Check a single definition, without rejecting it because another definition
/// in the file has no principal type.
pub fn infer(program: &Program, id: BindingId) -> Result<String, String> {
    let mut c = Checker::new(program);
    c.check_binding(id, true);
    c.report
        .schemes
        .remove(&id)
        .unwrap_or_else(|| Err("no definition body".into()))
}

fn analyze_with(program: &Program, detailed: bool) -> Analysis {
    let mut c = Checker::new(program);
    for (id, b) in program.bindings() {
        c.check_binding(id, detailed && b.owner == 0);
    }
    for (owner, m) in program.modules().iter().enumerate() {
        for n in &m.statements {
            c.inspect(owner, n, &Params::new())
        }
    }
    c.report
}

pub(crate) fn ungroup(mut n: Node) -> Node {
    while n.kind() == Kind::Group {
        n = n.first_child().unwrap();
    }
    n
}

fn operator(n: &Node) -> ebo_syntax::Token {
    n.children_with_tokens()
        .filter_map(|e| e.into_token())
        .find(|t| !matches!(t.kind(), Kind::Space | Kind::Comment))
        .unwrap()
}

// An exact quotient or a negative power can be fractional. The Int
// contract checks integrality later. A decimal retains its representation
// even when its value is an integer.
fn arithmetic(op: Kind, left: Sort, right: Sort) -> Sort {
    let scalar = |k| matches!(k, "Int" | "Rational" | "Decimal" | "Float");
    if [left, right].contains(&"DenseTensor") {
        return "DenseTensor";
    }
    if op == Kind::Plus && left == "String" && right == "String" {
        return "String";
    }
    if op == Kind::Minus && !scalar(left) {
        return match left {
            "IRI" | "Type" => "Type",
            other => other,
        };
    }
    if !scalar(left) || !scalar(right) || (op == Kind::Caret && right == "Decimal") {
        return UNKNOWN;
    }
    match (left, right) {
        ("Float", _) | (_, "Float") => "Float",
        ("Decimal", _) | (_, "Decimal") => "Decimal",
        ("Int", "Int") if !matches!(op, Kind::Slash | Kind::Caret) => "Int",
        _ => "Rational",
    }
}

fn site(module: usize, n: &Node) -> Site {
    Site {
        module,
        range: n.text_range(),
    }
}

fn unary(value: Sort) -> Sort {
    match value {
        "Int" | "Rational" | "Float" | "Decimal" | "DenseTensor" => value,
        _ => UNKNOWN,
    }
}

/// A declared parameter or return type can accept a different concrete
/// sort. An exact rational passed to Int still needs an integrality check.
fn accepts_other(expected: &str, actual: Sort) -> bool {
    matches!(
        (expected, actual),
        ("Rational", "Int")
            | ("Int", "Rational")
            | ("Type", "IRI" | "Record" | "Tuple")
            | ("Term", "Int" | "String" | "Bool" | "IRI")
    )
}

fn literal(n: &Node) -> Sort {
    if n.first_child().is_some() {
        return "Term";
    }
    let t = n.first_token().unwrap();
    match t.kind() {
        Kind::Number if t.text().contains(['.', 'e', 'E']) => "Decimal",
        Kind::Number => "Int",
        Kind::Bool => "Bool",
        Kind::StringLit => "String",
        Kind::ByteLiteral => "Bytes",
        _ => "Term",
    }
}

fn constant_guard(n: &Node) -> Option<bool> {
    let n = ungroup(n.clone());
    (n.kind() == Kind::Literal && literal(&n) == "Bool")
        .then(|| n.first_token().unwrap().text() == "true")
}

impl<'a> Checker<'a> {
    fn new(program: &'a Program) -> Self {
        Self {
            program,
            active: HashSet::new(),
            depth: 0,
            known: HashMap::new(),
            report: Analysis::default(),
        }
    }

    fn check_binding(&mut self, id: BindingId, detailed: bool) {
        let b = self.program.binding(id);
        let Some(body) = b.body() else { return };
        let start = self.report.diagnostics.len();
        let sort = self.infer(id);
        self.report.bindings.push((id, sort));
        let mut args = Params::new();
        for token in b.parameters() {
            let mut kind = UNKNOWN;
            if let Some(a) = token.parent().unwrap().first_child() {
                kind = self.declared(b.owner, &a, &args);
                self.contract(b.owner, &a, &args);
                if matches!(kind, UNKNOWN | "Resource") {
                    self.report.deferred.push((
                        site(b.owner, &a),
                        format!(
                            "{} parameter {} requires a value or graph check",
                            b.name.text(),
                            token.text()
                        ),
                    ));
                }
            }
            args.insert(token.text().to_owned(), kind);
        }
        self.inspect(b.owner, &body, &args);
        if let Some(a) = b.annotation() {
            self.contract(b.owner, &a, &args);
            self.compare(
                (b.owner, &a, &args),
                (b.owner, &body, &args),
                b.name.text(),
                false,
            );
        }

        if detailed {
            let signature = if let Some((_, problem)) = self.report.diagnostics.get(start) {
                Err(problem.to_string())
            } else {
                self.signature(id, sort)
            };
            self.report.schemes.insert(id, signature);
        }
    }

    fn signature(&self, id: BindingId, sort: Sort) -> Result<String, String> {
        let b = self.program.binding(id);
        if b.kind == KindOfBinding::Value
            && b.annotation().is_none()
            && matches!(
                sort,
                "Bool" | "Bytes" | "Int" | "Rational" | "Decimal" | "Float" | "String" | "IRI"
            )
            && b.body()
                .is_some_and(|n| matches!(n.kind(), Kind::Literal | Kind::Unary | Kind::Binary))
        {
            return Ok(sort.into());
        }
        schemes::solve(self.program, id).and_then(|t| t.render())
    }
}

impl Checker<'_> {
    fn annotation(&self, owner: ModuleId, ann: &Node, params: &Params) -> Node {
        let body = ann.first_child().unwrap();
        if body.kind() == Kind::Call
            && self.named_call(owner, &body, params, "at")
            && body.children().count() == 3
            && ann.parent().is_some_and(|p| p.kind() != Kind::Output)
        {
            ungroup(body.last_child().unwrap())
        } else {
            ungroup(body)
        }
    }

    fn primitive(&self, owner: ModuleId, body: &Node, params: &Params) -> Option<Sort> {
        let t = body.first_token().unwrap();
        if !params.contains_key(ebo_syntax::first_part(t.text()))
            && let Some(name) = self.program.native(owner, body)
            && let Some(Type::Primitive(p)) = Type::primitive(&name)
        {
            Some(if p == "Tensor" { "DenseTensor" } else { p })
        } else {
            None
        }
    }

    fn fixed(&self, m: ModuleId, n: &Node, args: &Params) -> Option<ebo_core::Iri> {
        if n.kind() != Kind::Reference {
            return None;
        }
        let t = n.first_token()?;
        let base = ebo_syntax::first_part(t.text());
        if args.contains_key(base)
            || (self.program.module(m).explicit()
                && (self.captured(n, base)
                    || self.program.lexical(m, base, n).ok().flatten().is_some()
                    || matches!(
                        base,
                        "self" | "std" | "src" | "project" | "packages" | "host"
                    )))
            || (t.kind() == Kind::Name && self.program.module(m).locals.contains_key(base))
        {
            return None;
        }
        self.program
            .module(m)
            .vocabularies
            .resolve(n)
            .ok()
            .map(|v| v.value)
    }

    fn dense_type(&self, m: ModuleId, node: &Node, args: &Params) -> Option<ebo_binary::DType> {
        let head = node.first_child()?;
        let token = head.first_token()?;
        if node.kind() != Kind::Index || args.contains_key(ebo_syntax::first_part(token.text())) {
            return None;
        }
        self.program.native(m, &head)?.parse().ok()
    }

    fn declared(&self, owner: ModuleId, ann: &Node, params: &Params) -> Sort {
        let body = self.annotation(owner, ann, params);
        if self.dense_type(owner, &body, params).is_some() {
            return if crate::program::features::optional(&body) {
                "FeatureCells"
            } else {
                "DenseTensor"
            };
        }
        if let Some(t) = self.primitive(owner, &body, params) {
            return t;
        }
        if body.kind() == Kind::Tuple {
            return "Tuple";
        }
        if self.record_fields(owner, &body).is_some() {
            return "Record";
        }
        if body.kind() == Kind::Structure
            || self
                .fixed(owner, &body, params)
                .is_some_and(|i| matches!(Type::named(i), Ok(Type::Class(_))))
        {
            return "Resource";
        }
        UNKNOWN
    }

    fn parameters(&self, id: BindingId) -> Params {
        let b = self.program.binding(id);
        let mut args = Params::new();
        for token in b.parameters() {
            let kind = token
                .parent()
                .unwrap()
                .first_child()
                .map_or(UNKNOWN, |a| self.declared(b.owner, &a, &args));
            args.insert(token.text().to_owned(), kind);
        }
        args
    }

    fn resolve(&self, owner: ModuleId, name: &str) -> Option<BindingId> {
        if self.program.module(owner).explicit() {
            return match self
                .program
                .resolve_name(owner, name, &self.program.module(owner).root)
                .ok()?
            {
                Target::Declaration(id) => Some(id),
                _ => None,
            };
        }
        let mut segments = name.split("::");
        let mut id = *self.program.module(owner).locals.get(segments.next()?)?;
        for part in segments {
            let m = self.program.static_module(id)?;
            let mut decls = self.program.module(m).declarations(part);
            id = decls.next()?;
            if decls.next().is_some() {
                return None;
            }
        }
        if self.program.alias_targets(id).is_some() {
            let choices = self.program.terminals(id);
            if choices.len() != 1 {
                return None;
            }
            id = *choices.first()?;
        }
        Some(id)
    }

    fn infer(&mut self, id: BindingId) -> Sort {
        if let Some(s) = self.known.get(&id) {
            return s;
        }
        if self.active.len() >= 48 || !self.active.insert(id) {
            return UNKNOWN;
        }
        let b = self.program.binding(id);
        let params = self.parameters(id);
        let s = if let Some(a) = b.annotation() {
            self.declared(b.owner, &a, &params)
        } else if let Some(body) = b.body() {
            self.kind(b.owner, &body, &params)
        } else {
            UNKNOWN
        };
        // A closed application may instantiate a polymorphic result that
        // cannot be read from the callee's declared sort alone.
        let s = if s == UNKNOWN
            && b.annotation().is_none()
            && b.body().is_some_and(|n| {
                n.kind() == Kind::Call
                    && n.first_child()
                        .is_some_and(|head| self.callee(b.owner, &head).is_some())
            }) {
            schemes::solve(self.program, id).map_or(UNKNOWN, |t| t.result_sort())
        } else {
            s
        };
        self.active.remove(&id);
        self.known.insert(id, s);
        s
    }

    fn kind(&mut self, m: ModuleId, n: &Node, args: &Params) -> Sort {
        // A chain across bindings may be much deeper than any one syntax tree.
        if self.depth >= 64 {
            return UNKNOWN;
        }
        self.depth += 1;
        let sort = self.expression(m, n, args);
        self.depth -= 1;
        sort
    }

    fn branch(
        &mut self,
        m: ModuleId,
        mut parts: impl Iterator<Item = Node>,
        args: &Params,
    ) -> Sort {
        let (Some(guard), Some(yes), Some(no)) = (parts.next(), parts.next(), parts.next()) else {
            return UNKNOWN;
        };
        if let Some(value) = constant_guard(&guard) {
            return self.kind(m, if value { &yes } else { &no }, args);
        }
        let left = self.kind(m, &yes, args);
        let right = self.kind(m, &no, args);
        if left == right { left } else { UNKNOWN }
    }

    fn expression(&mut self, m: ModuleId, n: &Node, args: &Params) -> Sort {
        let t = n.first_token().unwrap();
        match n.kind() {
            Kind::Quotation => "Syntax",
            Kind::Group => self.kind(m, &n.first_child().unwrap(), args),
            Kind::Literal => literal(n),
            Kind::Triple => "Term",
            Kind::Lambda => "Function",
            Kind::Graph => "Graph",
            Kind::Pattern
                if n.children()
                    .any(|c| !matches!(c.kind(), Kind::Fact | Kind::Output)) =>
            {
                "Constraint"
            }
            Kind::Pattern => "Pattern",
            Kind::Structure => "Type",
            Kind::Shape => "Shape",
            Kind::List => "List",
            Kind::Record => "Record",
            Kind::Tuple if n.children().any(|n| n.kind() == Kind::Spread) => UNKNOWN,
            Kind::Tuple => "Tuple",
            Kind::Block => {
                if let Some(r) = n.children().find(|x| x.kind() == Kind::ResultExpr) {
                    let child = self.program.module(m).blocks.get(&n.text_range());
                    child.map_or(UNKNOWN, |c| self.kind(*c, &r.first_child().unwrap(), args))
                } else {
                    "Module"
                }
            }
            Kind::Choice => self.branch(m, n.children(), args),
            Kind::Projection | Kind::Lookup | Kind::Select => self.target_sort(m, n, args),
            Kind::Index if self.dense_type(m, n, args).is_some() => "DenseTensor",
            Kind::Index
                if n.first_child().is_some_and(|h| {
                    matches!(self.kind(m, &h, args), "Module" | "Graph" | "Snapshot")
                }) =>
            {
                "Path"
            }
            Kind::Reference if t.kind() == Kind::Var => UNKNOWN,
            Kind::Reference => {
                let name = t.text();
                if self.generated(n, ebo_syntax::first_part(name)) {
                    return UNKNOWN;
                }
                if let Some(k) = args.get(name) {
                    return k;
                }
                if args.contains_key(ebo_syntax::first_part(name)) {
                    return UNKNOWN;
                }
                if self.program.module(m).explicit() {
                    let sort = self.target_sort(m, n, args);
                    if sort != UNKNOWN || self.captured(n, name) {
                        return sort;
                    }
                }
                if let Some(id) = self.resolve(m, name) {
                    if self.program.binding(id).kind == KindOfBinding::Function {
                        return "Function";
                    }
                    return self.infer(id);
                }
                if (t.kind() != Kind::Name || self.program.module(m).declared_default)
                    && self.fixed(m, n, args).is_some()
                {
                    "IRI"
                } else {
                    UNKNOWN
                }
            }
            Kind::Unary if matches!(t.kind(), Kind::Plus | Kind::Minus) => {
                unary(self.kind(m, &n.first_child().unwrap(), args))
            }
            Kind::Binary => {
                let op = operator(n);
                match op.kind() {
                    Kind::At => {
                        let a = self.kind(m, &n.first_child().unwrap(), args);
                        let b = self.kind(m, &n.last_child().unwrap(), args);
                        match (a, b) {
                            ("DenseTensor", _) | (_, "DenseTensor") => "DenseTensor",
                            ("Relationship" | "Pattern", _) | (_, "Relationship" | "Pattern") => {
                                "Relationship"
                            }
                            _ => UNKNOWN,
                        }
                    }
                    Kind::Compare | Kind::Implies | Kind::In => "Bool",
                    Kind::Range => "Interval",
                    Kind::Star | Kind::Plus | Kind::Minus | Kind::Slash | Kind::Caret => {
                        let left = self.kind(m, &n.first_child().unwrap(), args);
                        let right = self.kind(m, &n.last_child().unwrap(), args);
                        arithmetic(op.kind(), left, right)
                    }
                    Kind::Arrow => "Type",
                    Kind::Pipe | Kind::Amp
                        if n.children()
                            .any(|p| self.primitive(m, &ungroup(p), args).is_some()) =>
                    {
                        "Type"
                    }
                    Kind::Pipe | Kind::Amp => match self.kind(m, &n.first_child().unwrap(), args) {
                        "IRI" | "Type" => "Type",
                        k => k,
                    },
                    _ => UNKNOWN,
                }
            }
            Kind::Call => {
                let head = n.first_child().unwrap();
                if args.contains_key(ebo_syntax::first_part(t.text())) {
                    return UNKNOWN;
                }
                let resolved = self.program.native(m, &head);
                if resolved.is_none() {
                    if let Some(id) = self.callee(m, &head)
                        && self.program.binding(id).kind == KindOfBinding::Function
                    {
                        return self.infer(id);
                    }
                    return UNKNOWN;
                }
                match resolved.as_deref().unwrap() {
                    "if" => self.branch(m, n.children().skip(1), args),
                    "variant" => "Record",
                    "modelBundle" => "Bytes",
                    "moduleRevision" => "String",
                    "keyedScores" => "Record",
                    "scoreCards" => "Cards",
                    "dataset" | "selectGraph" => "Graph",
                    "graphEntries" => "List",
                    "termComponents" | "fromEntries" | "revise" => "Record",
                    "iri" => "IRI",
                    "literal" | "quoted" => "Term",
                    "exports" => "Namespace",
                    "syntax" => "Syntax",
                    "observe" => n.children().nth(2).map_or(UNKNOWN, |ty| {
                        if self.dense_type(m, &ty, args).is_some() {
                            "DenseTensor"
                        } else {
                            self.primitive(m, &ty, args).unwrap_or(UNKNOWN)
                        }
                    }),
                    "snapshot" | "materialize" | "remove" | "add" | "canonicalize" => "Snapshot",
                    "encode" => "Graph",
                    "sampleToken" | "argmax" => "Int",
                    "format" => "String",
                    "arange" | "chunk" => "List",
                    "matmul" | "layerNorm" | "rmsNorm" | "int8Linear" | "cachedAttention"
                    | "causalAttention" | "rope" | "causalMask" | "softmax" | "toFloat32"
                    | "addmm" | "concatLast" | "repeatAxis" | "meanLast" | "tensor"
                    | "binaryResource" | "reshape" => "DenseTensor",
                    "fromBase64" | "fromHex" | "tensorBytes" | "compress" | "decompress" => "Bytes",
                    "toHex" | "toBase64" | "dtype" => "String",
                    "shapeOf" => UNKNOWN,
                    "byteLength" => "Int",
                    "gather"
                        if n.children()
                            .nth(1)
                            .is_some_and(|x| self.kind(m, &x, args) == "Quantized") =>
                    {
                        "DenseTensor"
                    }
                    "slice" | "gather" => n
                        .children()
                        .nth(1)
                        .map_or(UNKNOWN, |a| self.kind(m, &a, args)),
                    "watch" | "advance" => "Watch",
                    "subscribe" | "live::map" => "LiveSubscription",
                    "start" => "LiveProcess",
                    "cards" | "rankCards" => "Cards",
                    "compilePool" => "PoolPlan",
                    "executeWeights" => "PoolRun",
                    "verifyWeights" => "Bool",
                    "represent" => "Representation",
                    "discoverTable" => "LookupTable",
                    "discoverGather" => "DenseTensor",
                    "lookup" => "List",
                    "verifyTable" => "Bool",
                    "tableBytes" => "Bytes",
                    "buildIndex" | "updateIndex" => "Index",
                    "packIndex" => "Discovery",
                    "indexRevision" => "String",
                    "contains" | "verifyIndex" => "Bool",
                    "enumerate" => "List",
                    "size" => "Int",
                    "place" => "Deployment",
                    "preview" => "Preview",
                    "proveRule" => "RuleProof",
                    "verifyRule" => "Bool",
                    "discoverRules" => "RuleDiscovery",
                    "ruleResults" => "List",
                    "claimOf" => "Clause",
                    "extend" => "RulePlan",
                    "assembleCode" => "String",
                    "verifyCode" => "VerifiedCode",
                    "executeCode" => UNKNOWN,
                    "parseSource" | "parseExpression" | "parseProgram" => "Syntax",
                    "reviseProgram" => "Graph",
                    "invokeGraph" => UNKNOWN,
                    "executionContext" | "branch" => "ExecutionContext",
                    "invokeScoped" | "inspectContext" | "evaluate" => "Record",
                    "emitValue" => UNKNOWN,
                    "syntaxText" => "String",
                    "syntaxRoot" => "IRI",
                    "rule" => "Clause",
                    "theory" => "Theory",
                    "derive" => "Derivation",
                    "evidenceFor" => "Evidence",
                    "reflect" | "conclusions" => "Graph",
                    "verifyEvidence" => "Bool",
                    "compileQuery" => "QueryPlan",
                    "execute" => "Execution",
                    "verifyExecution" => "Bool",
                    "answer" => UNKNOWN,
                    "discover" => "CountPlan",
                    "expectPlan" => "Rational",
                    "discoverTop" | "discoverPool" | "distinguish" | "discoverChoice"
                    | "discoverQuery" | "checkCut" | "checkRetry" => "Discovery",
                    "runPlan" => "Bool",
                    "selectCard" => "Selection",
                    "diff" | "diffByKey" | "recheck" => "Interaction",
                    "current" => "Rows",
                    "verifyWatch" => "Bool",
                    "exists" if n.children().count() == 2 => "Bool",
                    "edge" | "transitive" | "closure" => "Relationship",
                    "subjects" | "view" => "Path",
                    "known" => "List",
                    "complete" => "Bool",
                    "decode" | "exists" => "Description",
                    "validate" => "Validation",
                    "solve"
                        if n.children()
                            .skip(1)
                            .filter(|v| v.kind() != Kind::NamedArgument)
                            .count()
                            == 2 =>
                    {
                        "DenseTensor"
                    }
                    "leastSquares" | "diag" | "pinv" | "cholesky" | "zerosLike" | "onesLike" => {
                        "DenseTensor"
                    }
                    "qr" | "svd" | "eigen" => "List",
                    "square" => n
                        .children()
                        .nth(1)
                        .map_or(UNKNOWN, |x| self.kind(m, &x, args)),
                    "norm" => "Float",
                    "rank" => "Int",
                    "solve" | "witness" => "Solution",
                    "forall" => match n.children().nth(1).map(ungroup) {
                        Some(domain) if domain.kind() == Kind::List => "Bool",
                        Some(domain) if self.primitive(m, &domain, args).is_some() => "Claim",
                        _ => UNKNOWN,
                    },
                    "fixpoint" | "successors" | "union" | "singleton" | "objects" => "Set",
                    "matrix" | "inverse" | "dropRows" => "Matrix",
                    "axis" | "keys" | "columnKeys" => "Axis",
                    "keyed" => "Keyed",
                    "tabulate" | "incidence" | "weighted" | "contract" | "comparePlans"
                    | "anyOver" | "asNat" => "Tensor",
                    "applyMany" => "Placement",
                    "frame" | "scoreFrame" | "featureGradients" | "parameterGradients" => "Frame",
                    "framePullback" | "graphPullback" => "Backward",
                    "trainFrame" | "trainGraph" | "continueTraining" => "Training",
                    "updatedScores" | "scoreGraph" => "Frame",
                    "lossBefore" | "lossAfter" => "Float",
                    "propose" => "Graph",
                    "linearAlgebra" => "Namespace",
                    "Float32" | "Float64" => "Float",
                    "checkDot" => "DotCheck",
                    "values" | "rowSums" => "List",
                    "transpose" | "adjoint" | "align" => n
                        .children()
                        .nth(1)
                        .map_or(UNKNOWN, |x| self.kind(m, &x, args)),
                    "vec" => "Vector",
                    "prove" => "Proof",
                    "orient" => "Rule",
                    "signbit" => "Bool",
                    "count" => "Int",
                    "conforms" | "isomorphic" | "sameInstance" | "equivalent" => "Bool",
                    "load" | "reportGraph" | "asserted" => "Graph",
                    "concat" => match n.children().nth(1).map(|a| self.kind(m, &a, args)) {
                        Some("Shard") => "Shard",
                        Some(s @ ("List" | "Bytes" | "DenseTensor")) => s,
                        Some("String") | None => "String",
                        _ => UNKNOWN,
                    },
                    "atLeast" => "Pattern",
                    "match" | "intersectAll" => "Rows",
                    "checkTypes" if n.children().count() == 3 => "Rows",
                    "checkTypes" => "Check",
                    "scatterAdd" => n
                        .children()
                        .nth(1)
                        .map_or(UNKNOWN, |x| self.kind(m, &x, args)),
                    "featurize" => "FeatureCells",
                    "refreshFeatures" => n
                        .children()
                        .nth(1)
                        .map_or(UNKNOWN, |v| self.kind(m, &v, args)),
                    "present" | "fill" | "completeRows" | "resolveCells" => "DenseTensor",
                    "map" | "valueAndGrad" => "List",
                    "uniform" if n.children().count() == 3 => "DenseTensor",
                    "uniform" => "Distribution",
                    "normal" | "bernoulli" | "withAxes" | "positional" | "reorder"
                    | "appendRows" => "DenseTensor",
                    "quantize" | "quantizedWeight" => "Quantized",
                    "causalSoftmax" | "linear" | "lora" | "mergeLora" | "dequantize"
                    | "fakeQuantize" => "DenseTensor",
                    "loraInit" => "List",
                    "sgd" | "adamw" | "restoreTraining" => "Optimizer",
                    "trainingCheckpoint" => "Bytes",
                    "crossEntropy" => "Float",
                    "random" => "Stream",
                    "substream" => "Stream",
                    "axesOf" | "shuffle" | "ordered" | "take" | "orderCapabilities" => "List",
                    "storageSlot" | "position" => "Int",
                    "reduceSum" => "Float",
                    "gradient" if n.children().count() == 3 => n
                        .children()
                        .nth(2)
                        .map_or(UNKNOWN, |x| self.kind(m, &x, args)),
                    "jacobian" | "hessian" if n.children().count() == 2 => "Function",
                    "gradient" => "Function",
                    "checkTraining" => "TrainingCheck",
                    "exp" | "log" | "relu" | "sigmoid" | "tanh" | "erf" | "sqrt" | "rsqrt"
                    | "sin" | "cos" | "silu" | "gelu" | "geluNew" => {
                        match n.children().nth(1).map(|x| self.kind(m, &x, args)) {
                            Some("DenseTensor") => "DenseTensor",
                            Some(UNKNOWN) => UNKNOWN,
                            _ => "Float",
                        }
                    }
                    "shard" | "topByScore" => "Shard",
                    "project" => n
                        .children()
                        .nth(1)
                        .map_or(UNKNOWN, |a| self.kind(m, &a, args)),
                    _ => UNKNOWN,
                }
            }
            _ => UNKNOWN,
        }
    }

    // Decide only where the grammar or a known signature settles the question.
    // Evaluation reports the remaining unbound names with the same message.
    fn value_position(&self, m: ModuleId, node: &Node, args: &Params) -> bool {
        let mut child = node.clone();
        for parent in node.ancestors().skip(1) {
            match parent.kind() {
                Kind::Annotation | Kind::Structure | Kind::ShapeField | Kind::TargetShape => {
                    return false;
                }
                Kind::Block | Kind::Root | Kind::Definition | Kind::Lambda => return true,
                Kind::Binary => match operator(&parent).text() {
                    "<:" | "->" => return false,
                    "&" | "|"
                        if parent
                            .children()
                            .any(|n| self.primitive(m, &ungroup(n), args).is_some()) =>
                    {
                        return false;
                    }
                    _ => (),
                },
                Kind::Index if parent.first_child().as_ref() == Some(&child) => return false,
                // The axes of a tensor type are values: Float32[people, features].
                Kind::Index => return true,
                Kind::Call => {
                    let head = parent.first_child().unwrap();
                    if head == child {
                        return false; // Reported as an unknown function.
                    }
                    let Some(name) = self.program.native(m, &head) else {
                        // A parameter of type Type gives its argument a type position.
                        let i = parent.children().skip(1).position(|n| n == child);
                        return child.kind() != Kind::Reference
                            || self
                                .callee(m, &head)
                                .and_then(|id| {
                                    self.program
                                        .binding(id)
                                        .statement
                                        .children()
                                        .find(|n| n.kind() == Kind::Parameters)
                                })
                                .and_then(|p| p.children().nth(i?))
                                .is_some_and(|p| p.first_child().is_none());
                    };
                    let label = (child.kind() == Kind::NamedArgument)
                        .then(|| child.first_token().unwrap().text().to_owned());
                    if label.as_deref() == Some("infer")
                        || matches!(
                            name.as_str(),
                            "materialize"
                                | "equivalent"
                                | "orient"
                                | "at"
                                | "checkTypes"
                                | "observe"
                                | "view"
                                | "List"
                                | "Cardinality"
                                | "Matrix"
                                | "variant"
                                | "caseOf"
                                | "snapshot"
                        ) && label.is_none()
                        || matches!(
                            name.as_str(),
                            "tabulate" | "weighted" | "contract" | "comparePlans"
                        ) && matches!(
                            node.first_token().unwrap().text(),
                            "Boolean" | "Natural" | "Provenance"
                        )
                    {
                        return false;
                    }
                }
                _ => (),
            }
            child = parent;
        }
        true
    }

    // Preflight errors prevent execution. Never turn failure of a lazy
    // alternative into failure of the whole program. A non-literal guard
    // leaves the check to evaluation of the selected branch.
    fn selected(&mut self, m: ModuleId, n: &Node, args: &Params) -> bool {
        let mut child = n.clone();
        let mut conditional = false;
        for parent in n.ancestors().skip(1) {
            let skip = match parent.kind() {
                Kind::Choice => 0,
                Kind::Call if self.named_call(m, &parent, args, "if") => 1,
                _ => {
                    child = parent;
                    continue;
                }
            };
            let mut parts = parent.children().skip(skip);
            if let (Some(guard), Some(yes), Some(no)) = (parts.next(), parts.next(), parts.next())
                && (child == yes || child == no)
            {
                if let Some(value) = constant_guard(&guard) {
                    if value != (child == yes) {
                        return false;
                    }
                } else {
                    conditional = true;
                }
            }
            child = parent;
        }
        if conditional {
            self.report
                .deferred
                .push((site(m, n), "check only if this arm is selected".into()));
        }
        !conditional
    }

    fn guard(&mut self, m: ModuleId, guard: &Node, args: &Params) {
        let kind = self.kind(m, guard, args);
        if kind == "Bool" || !self.selected(m, guard, args) {
            return;
        }
        match kind {
            UNKNOWN | "Term" | "Resource" => self.report.deferred.push((
                site(m, guard),
                "condition needs a Boolean at runtime".into(),
            )),
            _ => self.diagnostic(m, guard, "K001", "a condition must be a Boolean".into()),
        }
    }

    fn inspect(&mut self, owner: ModuleId, root: &Node, args: &Params) {
        for n in root.descendants() {
            if n.kind() == Kind::Block
                || n.ancestors()
                    .skip(1)
                    .find(|a| matches!(a.kind(), Kind::Block | Kind::Root))
                    .is_some_and(|scope| scope != self.program.module(owner).root)
            {
                continue;
            }
            if n.kind() == Kind::Shape {
                self.inspect_shape(owner, &n, args)
            }
            let name = n.first_token().unwrap().text().to_owned();
            if self.program.unbound(owner, &n)
                && !ebo_modules::supplied(&name)
                && self.value_position(owner, &n, args)
                && self.selected(owner, &n, args)
            {
                let message = self.program.unknown_name(owner, &n, &name);
                self.diagnostic(owner, &n, "M003", message);
            }
            if n.kind() == Kind::Binary && operator(&n).kind() == Kind::At {
                self.inspect_relation(owner, &n)
            }
            if matches!(n.kind(), Kind::Record | Kind::Tuple) {
                self.inspect_product(owner, &n);
            }
            if n.kind() == Kind::Output
                && let Some(ann) = n.first_child()
            {
                self.contract(owner, &ann, args);
                self.report.deferred.push((
                    site(owner, &ann),
                    format!("{}{}", n.first_token().unwrap().text(), ann.text()),
                ));
            }
            if n.ancestors().any(|p| p.kind() == Kind::Lambda) {
                // Resolve the head in its lexical scope. Do not assume the
                // sort of a lambda parameter from an outer homonym.
                if n.kind() == Kind::Call
                    && let Some(head) = n.first_child()
                    && (self.program.unbound(owner, &head)
                        || (!self.program.module(owner).explicit()
                            && head.kind() == Kind::Reference
                            && head.first_token().unwrap().kind() == Kind::Name
                            && !ebo_modules::standard::is_builtin(&name)
                            && self
                                .program
                                .lexical(owner, &name, &head)
                                .is_ok_and(|id| id.is_none())))
                    && !ebo_modules::supplied(&name)
                    && !self.captured(&head, &name)
                    && self.selected(owner, &n, args)
                {
                    let problem = self.program.unknown_function(owner, &head, &name);
                    self.diagnostic(owner, &head, "M003", problem);
                }
                continue;
            }
            if n.kind() == Kind::Choice {
                self.guard(owner, &n.first_child().unwrap(), args);
            }
            if n.kind() == Kind::Binary && operator(&n).kind() == Kind::Plus {
                for child in n.children() {
                    self.require(
                        owner,
                        &child,
                        args,
                        "+",
                        &[
                            "Int",
                            "Rational",
                            "Float",
                            "Decimal",
                            "DenseTensor",
                            "String",
                        ],
                    );
                }
            }
            if n.kind() == Kind::Index
                && crate::program::features::optional(&n)
                && !n.ancestors().any(|a| a.kind() == Kind::Annotation)
            {
                self.diagnostic(
                    owner,
                    &n,
                    "T001",
                    "optional cells require a tensor annotation".into(),
                )
            }
            if n.kind() != Kind::Call {
                continue;
            }
            let head = n.first_child().unwrap();
            let name = head.first_token().unwrap().text().to_string();
            if args.contains_key(ebo_syntax::first_part(&name)) {
                continue;
            }
            if let Some(op) = self.program.native(owner, &head) {
                if matches!(op.as_str(), "transitive" | "closure") {
                    self.inspect_relation(owner, &n)
                }
                if op != "Matrix" {
                    if n.children().any(|x| x.kind() == Kind::Spread) {
                        self.report.deferred.push((
                            site(owner, &n),
                            format!("check unpacked {op} arguments at runtime"),
                        ));
                    } else {
                        self.inspect_builtin(owner, &n, &op, args);
                    }
                }
                continue;
            }
            let actual = if let Ok(
                target @ (Target::Module(_) | Target::Record(..) | Target::Projection(..)),
            ) = self.program.resolve_expr(owner, &head)
            {
                match self.callable_target(owner, &head, target) {
                    Some(Target::Declaration(id)) => Some(id),
                    Some(Target::Field(..)) => {
                        self.diagnostic(
                            owner,
                            &head,
                            "T001",
                            "apply must be a callable member".into(),
                        );
                        continue;
                    }
                    _ => continue,
                }
            } else {
                self.callee(owner, &head)
            };
            let Some(id) = actual else {
                // Without explicit names a loose name is an RDF term, and a
                // term cannot be called either.
                if head.kind() == Kind::Reference
                    && head.first_token().unwrap().kind() == Kind::Name
                    && self
                        .program
                        .lexical(owner, &name, &head)
                        .ok()
                        .flatten()
                        .is_none()
                    && !self
                        .program
                        .module(owner)
                        .declarations(&name)
                        .any(|id| self.program.binding(id).kind == KindOfBinding::Rdf)
                    && !self.captured(&head, &name)
                    && self.selected(owner, &n, args)
                {
                    self.diagnostic(
                        owner,
                        &head,
                        "M003",
                        self.program.unknown_function(owner, &head, &name),
                    );
                }
                continue;
            };
            let b = self.program.binding(id);
            if b.kind != KindOfBinding::Function
                || b.statement
                    .children()
                    .filter(|n| n.kind() == Kind::Parameters)
                    .count()
                    != 1
            {
                continue;
            }
            self.user_call(owner, &n, args, id, &name);
        }
    }

    // Validate type syntax without forcing lexical aliases or type constructors.
    fn contract(&mut self, m: ModuleId, ann: &Node, args: &Params) {
        let raw = ann.first_child().unwrap();
        if raw.kind() == Kind::Call && self.named_call(m, &raw, args, "at") {
            if ann.parent().is_some_and(|p| p.kind() == Kind::Output)
                || raw.children().count() != 3
                || raw.children().any(|n| n.kind() == Kind::NamedArgument)
            {
                self.diagnostic(
                    m,
                    &raw,
                    "T003",
                    "use at(view, Type) only on value, parameter and return annotations".into(),
                );
                return;
            }
            self.require(
                m,
                &raw.children().nth(1).unwrap(),
                args,
                "at",
                &["Graph", "Snapshot"],
            );
        }
        let ty = self.annotation(m, ann, args);
        if self.dense_type(m, &ty, args).is_some() {
            if crate::program::features::optional(&ty) && ty.children().count() != 3 {
                self.diagnostic(
                    m,
                    &ty,
                    "T001",
                    "optional feature cells require exactly two keyed axes".into(),
                )
            }
            for dim in ty.children().skip(1) {
                if dim.text() == "_" {
                    continue;
                }
                self.require(
                    m,
                    &dim,
                    args,
                    "dimension",
                    &[
                        "Int",
                        "Rational",
                        "Rows",
                        "Set",
                        "Axis",
                        "List",
                        "Path",
                        "Module",
                        "Namespace",
                        "Record",
                    ],
                );
            }
            return;
        }
        if ty.kind() == Kind::Call && self.named_call(m, &ty, args, "Matrix") {
            if ty.children().count() != 4 {
                self.diagnostic(m, &ty, "T003", "use Matrix(Rational, rows, columns)".into())
            }
            return;
        }
        self.inspect_type(m, &ty, args);
    }

    fn inspect_type(&mut self, m: ModuleId, n: &Node, args: &Params) {
        if let Some(fields) = self.record_fields(m, n) {
            self.inspect_fields(fields, 0);
            return;
        }
        let mut work = vec![n.clone()];
        while let Some(node) = work.pop() {
            match node.kind() {
                Kind::Group | Kind::Tuple => work.extend(node.children()),
                Kind::Record => {
                    if let Some(fields) = self.record_fields(m, &node) {
                        self.inspect_fields(fields, 0)
                    }
                }
                Kind::Binary
                    if matches!(operator(&node).kind(), Kind::Amp | Kind::Pipe | Kind::Arrow) =>
                {
                    work.extend(node.children())
                }
                Kind::Structure => {
                    let mut fields = HashSet::new();
                    for field in node.children() {
                        let p = field.first_child().unwrap();
                        if let Some(i) = self.fixed(m, &p, args)
                            && !fields.insert(i.clone())
                        {
                            self.diagnostic(
                                m,
                                &p,
                                "T003",
                                format!("duplicate structural field {i}"),
                            );
                        }
                        work.push(field.last_child().unwrap())
                    }
                }
                Kind::Reference if self.primitive(m, &node, args).is_some() => (),
                Kind::Reference | Kind::Call | Kind::Lookup | Kind::Select => {
                    if self.program.module(m).explicit()
                        && node.kind() == Kind::Reference
                        && node.first_token().unwrap().kind() == Kind::Name
                    {
                        let text = node.first_token().unwrap().text().to_owned();
                        if !args.contains_key(&text)
                            && !self.captured(&node, &text)
                            && self
                                .program
                                .lexical(m, &text, &node)
                                .ok()
                                .flatten()
                                .is_none()
                            && !self.program.module(m).declared_default
                        {
                            self.diagnostic(
                                m,
                                &node,
                                "M003",
                                format!("unbound type {text} in explicit mode"),
                            );
                            continue;
                        }
                    }
                    if let Some(i) = self.fixed(m, &node, args) {
                        if let Err(e) = Type::named(i) {
                            self.diagnostic(m, &node, e.code, e.message);
                        }
                    } else {
                        let ty = self.kind(m, &node, args);
                        if !matches!(
                            ty,
                            UNKNOWN
                                | "Type"
                                | "Shape"
                                | "IRI"
                                | "Term"
                                | "Resource"
                                | "Record"
                                | "Tuple"
                        ) {
                            self.diagnostic(m, &node, "T003", format!("expected a type, got {ty}"));
                        }
                    }
                }
                _ => self.diagnostic(
                    m,
                    &node,
                    "T003",
                    "expected a class, datatype, structural type or type expression".into(),
                ),
            }
        }
    }

    fn require(&mut self, m: ModuleId, n: &Node, args: &Params, name: &str, allowed: &[Sort]) {
        let actual = self.kind(m, n, args);
        if actual == UNKNOWN || matches!(actual, "Term" | "Resource") {
            self.report.deferred.push((
                site(m, n),
                format!("{name} needs {} at runtime", allowed.join(" or ")),
            ));
        } else if !allowed.contains(&actual) {
            self.diagnostic(
                m,
                n,
                "T001",
                format!(
                    "{name} requires {}, got {actual}{}",
                    allowed.join(" or "),
                    if name == "+" && actual.to_string() == "String" {
                        ". Join text with concat(a, b) or format"
                    } else {
                        ""
                    }
                ),
            );
        }
    }

    /// Follow only transparent aliases and immutable edits. In particular
    /// do not read the graph, call user code or assume a dynamic flag is false.
    fn watch_source(&mut self, owner: ModuleId, source: &Node, params: &Params) {
        let mut module = owner;
        let mut node = ungroup(source.clone());
        let empty = Params::new();
        let mut local = params;
        for _ in 0..48 {
            let Some(token) = node.first_token() else {
                break;
            };
            let name = token.text();
            if local.contains_key(ebo_syntax::first_part(name)) {
                break;
            }
            if node.kind() == Kind::Reference {
                let Some(id) = self.resolve(module, name) else {
                    break;
                };
                let binding = self.program.binding(id);
                if binding.kind != KindOfBinding::Value {
                    break;
                }
                let Some(body) = binding.body() else { break };
                module = binding.owner;
                node = ungroup(body);
                local = &empty;
                continue;
            }
            if node.kind() != Kind::Call {
                break;
            }
            let Some(operation) = node
                .first_child()
                .and_then(|head| self.program.native(module, &head))
            else {
                break;
            };
            match operation.as_str() {
                "snapshot" | "materialize" => {
                    let flag = node.children().find(|n| {
                        n.kind() == Kind::NamedArgument
                            && n.first_token().is_some_and(|t| t.text() == "incremental")
                    });
                    if let Some(arg) = flag {
                        let Some(flag) = arg.first_child().map(ungroup) else {
                            break;
                        };
                        if flag.kind() != Kind::Literal
                            || flag.first_token().is_none_or(|t| t.kind() != Kind::Bool)
                        {
                            break;
                        }
                        if flag.first_token().unwrap().text() == "true" {
                            return;
                        }
                    }
                    self.diagnostic(
                        owner,
                        source,
                        "J001",
                        "a watch requires incremental: true on its snapshot".into(),
                    );
                    return;
                }
                "canonicalize" => {
                    self.diagnostic(
                        owner,
                        source,
                        "J001",
                        "a watch requires an uncanonicalized snapshot".into(),
                    );
                    return;
                }
                "add" | "remove" => {
                    let Some(parent) = node.children().nth(1) else {
                        break;
                    };
                    node = ungroup(parent);
                }
                _ => break,
            }
        }
        self.report.deferred.push((
            site(owner, source),
            "watch needs a tracked, uncanonicalized snapshot at runtime".into(),
        ));
    }

    // Check visible declarations and fields only. Runtime validation also
    // covers computed options and handlers passed through a parameter.
    fn live_call(&mut self, m: ModuleId, name: &str, pos: &[Node], args: &Params) {
        if matches!(name, "start" | "live::map") {
            let (arity, message) = if name == "live::map" {
                (1, "live::map expects a unary Ebo function")
            } else {
                (2, "start expects handler(state, event)")
            };
            let handler = ungroup(pos[0].clone());
            let bound = handler.first_token().is_some_and(|t| {
                let base = ebo_syntax::first_part(t.text());
                args.contains_key(base) || self.captured(&handler, base)
            });
            if !bound && let Some(id) = self.callee(m, &handler) {
                let b = self.program.binding(id);
                if b.kind == KindOfBinding::Function
                    && (b.parameters().len() != arity
                        || b.statement
                            .children()
                            .filter(|n| n.kind() == Kind::Parameters)
                            .count()
                            != 1)
                {
                    self.diagnostic(m, &handler, "P001", message.into());
                }
            }
        }
        if name == "live::map" {
            return;
        }
        let Some(fields) = self.record_fields(m, &pos[2]) else {
            return;
        };
        if name == "start" && !fields.contains_key("state") {
            self.diagnostic(m, &pos[2], "T004", "start requires an initial state".into());
        }
        for (field, (owner, value)) in fields {
            let expected = match (name, field.as_str()) {
                ("subscribe", "initial") => "Bool",
                ("subscribe", "by") => "List",
                ("subscribe", "maxBytes") | ("start", "maxEvents" | "maxStateBytes") => "Int",
                ("start", "state") => continue,
                _ => {
                    self.diagnostic(
                        owner,
                        &value,
                        "T004",
                        format!("unexpected {name} field {field}"),
                    );
                    continue;
                }
            };
            self.require(owner, &value, args, &field, &[expected]);
            if expected == "Int"
                && ungroup(value.clone())
                    .text()
                    .to_string()
                    .parse::<i64>()
                    .is_ok_and(|n| n <= 0)
            {
                self.diagnostic(owner, &value, "P001", format!("{field} must be positive"));
            }
        }
    }

    fn inspect_builtin(&mut self, m: ModuleId, n: &Node, name: &str, args: &Params) {
        let pos: Vec<_> = n
            .children()
            .skip(1)
            .filter(|v| v.kind() != Kind::NamedArgument)
            .collect();
        let Some((arity, labels)) = crate::program::builtin_signature(name, pos.len()) else {
            return;
        };
        if arity != pos.len() {
            let code = if matches!(name, "why" | "whyNot") {
                "R003"
            } else {
                "P001"
            };
            self.diagnostic(
                m,
                n,
                code,
                format!(
                    "{name} expects {arity} positional arguments, got {}",
                    pos.len()
                ),
            );
            return;
        }
        if name == "if" {
            self.guard(m, &pos[0], args);
        }
        if matches!(name, "caseOf" | "variant") && pos.len() == 3 {
            if let Some(fields) = self.record_fields(m, &pos[0]) {
                if name == "caseOf" {
                    if let Some(arms) = self.record_fields(m, &pos[2]) {
                        let missing: Vec<_> =
                            fields.keys().filter(|k| !arms.contains_key(*k)).collect();
                        let extra: Vec<_> =
                            arms.keys().filter(|k| !fields.contains_key(*k)).collect();
                        if !missing.is_empty() || !extra.is_empty() {
                            self.diagnostic(
                                m,
                                &pos[2],
                                "T004",
                                format!("caseOf missing {missing:?}, unexpected {extra:?}"),
                            );
                        }
                    } else {
                        self.report
                            .deferred
                            .push((site(m, n), "dynamic caseOf handlers".into()));
                    }
                } else if let Some(tag) = ebo_modules::string(&ungroup(pos[1].clone())) {
                    if let Some((owner, ty)) = fields.get(&tag) {
                        if self.selected(m, n, args) {
                            let expected = self
                                .primitive(*owner, &ungroup(ty.clone()), args)
                                .unwrap_or(UNKNOWN);
                            let actual = self.kind(m, &pos[2], args);
                            self.compare_kinds(m, &pos[2], actual, expected, "variant payload");
                        }
                    } else if self.selected(m, n, args) {
                        self.diagnostic(m, &pos[1], "T004", format!("unknown variant {tag}"));
                    }
                } else {
                    self.report
                        .deferred
                        .push((site(m, n), "dynamic variant tag and payload".into()));
                }
            } else {
                self.report
                    .deferred
                    .push((site(m, n), "dynamic variant contract".into()));
            }
        }
        let mut seen = HashSet::new();
        for arg in n.children().skip(1) {
            if arg.kind() != Kind::NamedArgument {
                if !seen.is_empty() {
                    self.diagnostic(
                        m,
                        &arg,
                        "R003",
                        "positional arguments must precede labels".into(),
                    );
                }
                continue;
            }
            let label = arg.first_token().unwrap();
            let expected = match (name, label.text()) {
                ("quantize" | "fakeQuantize", "rounding") => Some("String"),
                ("quantizedWeight", "offsets" | "biases") => Some("DenseTensor"),
                ("batchMean", "chunkSize")
                | ("quantize" | "quantizedWeight" | "fakeQuantize", "groupSize") => Some("Int"),
                ("snapshot" | "materialize", "incremental") => Some("Bool"),
                ("snapshot" | "materialize", "complete") => {
                    self.require(
                        m,
                        &arg.first_child().unwrap(),
                        args,
                        "complete",
                        &["List", "Bool"],
                    );
                    None
                }
                ("reflect", "code" | "semantic") => Some("Bool"),
                ("derive" | "proveRule" | "discoverRules", "budget")
                | ("compilePool", "depth" | "budget") => Some("Int"),
                ("represent", "edits" | "strategy") | ("updateIndex", "base") => Some("String"),
                ("represent", "copies" | "maxBits") => Some("Int"),
                ("represent", "complete") => Some("Bool"),
                ("represent", "observe" | "contains") => Some("List"),
                ("place", "replicas" | "failures" | "budget") => Some("Int"),
                ("preview", "offline") => Some("List"),
                ("compileQuery", "observe") => Some("String"),
                ("compileQuery", "varying") => Some("Graph"),
                ("compileQuery", "rounds" | "budget" | "readable") | ("execute", "limit") => {
                    Some("Int")
                }
                ("discover", "edits" | "view") => Some("String"),
                ("discover", "sameAs") | ("discoverQuery", "rounds") => Some("List"),
                ("discoverQuery", "questions" | "readable") | ("discoverPool", "depth") => {
                    Some("Int")
                }
                (
                    "solve" | "witness" | "fixpoint" | "discover" | "discoverQuery"
                    | "discoverPool" | "discoverChoice" | "discoverTop",
                    "budget",
                ) => Some("Int"),
                _ => None,
            };
            if let Some(sort) = expected {
                self.require(m, &arg.first_child().unwrap(), args, label.text(), &[sort]);
            }
            if !seen.insert(label.text().to_owned()) {
                self.diagnostic(
                    m,
                    &arg,
                    "R003",
                    format!("duplicate argument {}", label.text()),
                );
            } else if !labels.contains(&label.text())
                && !matches!(name, "why" | "whyNot" | "reduce" | "substitute" | "encode")
            {
                self.diagnostic(
                    m,
                    &arg,
                    "P001",
                    format!("unexpected argument {}", label.text()),
                );
            }
        }
        if matches!(
            name,
            "batchMean" | "quantize" | "fakeQuantize" | "quantizedWeight"
        ) {
            self.numerical_plan(m, n, name, &pos, args, &seen);
        }
        if name == "discover" && !seen.contains("edits") {
            self.diagnostic(
                m,
                n,
                "C001",
                "discover requires an explicit edits policy".into(),
            );
        }
        if matches!(name, "watch" | "advance" | "subscribe") {
            self.watch_source(m, &pos[usize::from(name == "advance")], args);
        }
        if matches!(name, "subscribe" | "live::map" | "start") {
            self.live_call(m, name, &pos, args);
        }
        let backward = matches!(
            name,
            "framePullback" | "graphPullback" | "trainFrame" | "trainGraph" | "continueTraining"
        );
        if backward
            || matches!(
                name,
                "resolveCells" | "observe" | "scoreFrame" | "scoreGraph" | "propose"
            )
        {
            self.report.host_calls.push(HostCall {
                site: site(m, &n.first_child().unwrap()),
                operation: name.into(),
                backward,
            });
        }
        if name == "atLeast" && (!seen.contains("by") || !seen.contains("distinct")) {
            self.diagnostic(m, n, "P001", "atLeast requires by and distinct".into());
        }
        if name == "rule" {
            if pos[0].kind() == Kind::List {
                if pos[0].children().next().is_none() {
                    self.diagnostic(m, &pos[0], "K001", "rule body cannot be empty".into());
                }
                for item in pos[0].children() {
                    if item.kind() == Kind::List && item.children().count() != 3 {
                        self.diagnostic(m, &item, "K001", "expected a three-term premise".into());
                    }
                }
            }
            if pos[1].kind() == Kind::List && pos[1].children().count() != 3 {
                self.diagnostic(m, &pos[1], "K001", "expected a three-term head".into());
            }
        }
        let view: &[Sort] = &["Graph", "Snapshot", "Module"];
        let requirements: &[&[Sort]] = match name {
            "observe" => &[&["String"]],
            "resolveCells" => &[&["DenseTensor", "FeatureCells"], &["String"]],
            "rule" => &[&["List", "Pattern"], &["List"]],
            "theory" => &[&["List"]],
            "derive" => &[&["Snapshot"], &["Theory", "RulePlan"]],
            "extend" => &[&["Theory"], &["RuleProof", "RuleDiscovery"]],
            "proveRule" => &[&["Theory"], &["Clause"]],
            "verifyRule" => &[&["Theory"], &["Clause"], &["RuleProof"]],
            "discoverRules" => &[&["Theory"], &["Snapshot"], &["IRI"], &["List"]],
            "ruleResults" => &[&["RuleDiscovery"]],
            "claimOf" => &[&["RuleProof"]],
            "conclusions" => &[&["Derivation"]],
            "assembleCode" => &[&["Syntax"], &["Derivation"]],
            "verifyCode" => &[&["String"], &["String"]],
            "executeCode" => &[&["VerifiedCode"]],
            "parseSource" | "parseExpression" | "parseProgram" => &[&["String"]],
            "reviseProgram" => &[&["Graph"], &["List"]],
            "invokeScoped" | "executionContext" => &[&["Record"]],
            "branch" => &[&["ExecutionContext"], &["Record"]],
            "inspectContext" => &[&["ExecutionContext"]],
            "evaluate" => &[&["ExecutionContext"], &["String", "Graph"]],
            "invokeGraph" => &[&["Graph"], &["String"], &["List"], &["Record"]],
            "syntaxText" => &[&["Syntax"]],
            "syntaxRoot" => &[&["Syntax"]],
            "reflect" => &[&[
                "Clause",
                "Theory",
                "Derivation",
                "Evidence",
                "Syntax",
                "RuleProof",
                "Module",
                "Namespace",
                "Function",
            ]],
            "evidenceFor" => &[&["Derivation"], &["List"]],
            "verifyEvidence" => &[&["Snapshot"], &["Theory"], &["List"], &["Evidence"]],
            "solve" if pos.len() == 2 => &[&["DenseTensor"], &["DenseTensor"]],
            "leastSquares" | "solveReport" => &[&["DenseTensor"], &["DenseTensor"]],
            "diag" | "pinv" | "rank" | "cholesky" | "svd" | "eigen" | "qr" => &[&["DenseTensor"]],
            "solve" | "witness" => &[&["Bool", "Constraint", "Solution"]],
            "matrix" | "vec" => &[&["List"]],
            "incidence" => &[
                &["Snapshot"],
                &["IRI"],
                &["List", "Axis"],
                &["List", "Axis"],
            ],
            "contract" | "comparePlans" => &[&["Tensor"], &["Tensor"]],
            "asNat" | "rowSums" => &[&["Tensor"]],
            "columnKeys" => &[&["Tensor", "Frame"]],
            "frame" => &[&["Graph"]],
            "scoreFrame" => &[&["Frame"]],
            "framePullback" => &[&["Frame"], &["Keyed"]],
            "featureGradients" | "parameterGradients" => &[&["Backward", "Training"]],
            "scoreGraph" => &[&["Snapshot"], &["Pattern"], &["IRI"]],
            "graphPullback" => &[&["Snapshot"], &["Pattern"], &["IRI"], &["Keyed"]],
            "trainGraph" => &[
                &["Snapshot"],
                &["Pattern"],
                &["IRI"],
                &["Keyed"],
                &["Int", "Rational", "Float", "Decimal"],
            ],
            "trainFrame" => &[
                &["Frame"],
                &["Keyed"],
                &["Int", "Rational", "Float", "Decimal"],
            ],
            "continueTraining" => &[
                &["Training"],
                &["Keyed"],
                &["Int", "Rational", "Float", "Decimal"],
            ],
            "updatedScores" | "lossBefore" | "lossAfter" => &[&["Training"]],
            "propose" => &[&["Frame"], &["IRI"], &["IRI"], &["IRI"]],
            "align" => &[&["Keyed", "Tensor"], &["Axis"]],
            "checkDot" => &[&["Keyed"], &["Keyed"]],
            "uniform" if pos.len() == 2 => &[&["Stream"], &["List"]],
            "normal" => &[&["Stream"], &["List"]],
            "random" => &[&["Int"]],
            "bernoulli" | "shuffle" => &[&["Stream"]],
            "split" => &[&["String"]],
            "substream" => &[&["Stream"]],
            "axesOf" => &[&["DenseTensor", "FeatureCells", "List", "KeyedMap"]],
            "present" | "fill" | "completeRows" | "featureChanges" | "cellEvidence" => {
                &[&["FeatureCells", "DenseTensor"]]
            }
            "featurize" => &[&["Path"], &["Namespace"]],
            "refreshFeatures" => &[&["FeatureCells", "DenseTensor"], &["Path"], &["Namespace"]],
            "storageSlot" | "withAxes" | "positional" | "reduceSum" | "reorder" | "appendRows" => {
                &[&["DenseTensor"]]
            }
            "uniform" => &[&["List"]],
            "sum" | "mean" => &[&["List", "DenseTensor"]],
            "expectation" => &[&["Distribution"]],
            "gather" => &[
                &["List", "DenseTensor", "Bytes", "Quantized"],
                &["List", "DenseTensor"],
            ],
            "sampleToken" | "argmax" | "meanLast" | "softmax" | "causalMask" | "rope" | "chunk"
            | "repeatAxis" | "tensorBytes" | "dtype" | "reshape" => &[&["DenseTensor"]],
            "matmul" | "concatLast" | "rmsNorm" => &[&["DenseTensor"], &["DenseTensor"]],
            "int8Linear" | "layerNorm" | "addmm" | "cachedAttention" | "causalAttention" => {
                &[&["DenseTensor"], &["DenseTensor"], &["DenseTensor"]]
            }
            "byteLength" | "slice" | "toList" => &[&["DenseTensor", "Bytes"]],
            "fromBase64" | "fromHex" | "tensor" => &[&["String"]],
            "toHex" | "toBase64" | "compress" => &[&["Bytes"]],
            "decompress" => &[&["Bytes"], &["Int"]],
            "scatterAdd" => &[&["List", "DenseTensor"], &["List", "DenseTensor"]],
            "shard" => &[&["List"], &["List"]],
            "inverse" => &[&["Matrix"]],
            "inner" => &[&["Vector"], &["Vector"]],
            "pullback" => &[&["Matrix"], &["Vector"]],
            "dropRows" => &[&["Matrix"], &["Int", "Rational"]],
            "load" => &[&["String"]],
            "snapshot" | "materialize" | "dataset" | "selectGraph" => &[&["Graph", "Module"]],
            "graphEntries" => &[&["Graph"]],
            "iri" | "literal" => &[&["String"]],
            "fromEntries" => &[&["List"]],
            "revise" => &[&["Record"], &["Record"]],
            "termComponents" => &[&["Term", "IRI", "String", "Int", "Bool"]],
            "asserted" | "canonicalize" => &[&["Snapshot"]],
            "remove" | "add" => &[&["Snapshot"], &["Graph"]],
            "match" => &[
                &["Graph", "Snapshot", "Module", "IRI"],
                &["Pattern", "Relationship"],
            ],
            "subjects" => &[view, &["Pattern", "List", "IRI"]],
            "view" => &[&["Shape", "IRI"], &["Path"]],
            "edge" => &[&["IRI"]],
            "transitive" | "closure" => &[&["Pattern", "Relationship"]],
            "watch" => &[&["Snapshot"], &["Pattern"]],
            "subscribe" => &[&["Snapshot"], &["Pattern"], &["Record"]],
            "live::map" => &[&["Function"], &["LiveSubscription"]],
            "start" => &[&["Function"], &["LiveSubscription"], &["Record"]],
            "atLeast" => &[&["Pattern"], &["Int"]],
            "advance" => &[&["Watch"], &["Snapshot"]],
            "cards" if pos.len() == 2 => &[&["Watch"], &["IRI"]],
            "cards" => &[&["Snapshot"], &["Pattern"], &["IRI"]],
            "discover" => &[&["Function"], &["List"]],
            "discoverChoice" => &[&["Function"], &["Int"]],
            "discoverPool" | "compilePool" => &[&["Function"]],
            "discoverTop" => &[&["Function"], &["Shard"], &["Shard"], &["Shard"]],
            "place" => &[&["QueryPlan"], &["List"]],
            "preview" => &[&["Deployment"], &["Snapshot"]],
            "execute" => &[&["QueryPlan"], &["Snapshot"]],
            "verifyExecution" => &[&["QueryPlan"], &["Snapshot"], &["Execution"]],
            "answer" => &[&["Execution", "PoolRun", "Index", "Preview"]],
            "discoverTable" => &[&["List", "DenseTensor", "Rows"], &["List"], &["List"]],
            "discoverGather" => &[&["List", "DenseTensor"], &["List", "DenseTensor"]],
            "lookup" => &[&["LookupTable"], &["List"]],
            "verifyTable" => &[&["LookupTable"], &["Rows", "List", "DenseTensor"]],
            "tableBytes" => &[&["LookupTable"]],
            "represent" => &[&["List", "CountPlan", "QueryPlan"]],
            "buildIndex" => &[&["Representation"], &["List", "Snapshot"]],
            "verifyIndex" => &[&["Index"], &["List", "Snapshot"]],
            "updateIndex" => &[&["Index"], &["List"]],
            "packIndex" => &[&["Representation"], &["List"]],
            "indexRevision" => &[&["Index"]],
            "size" => &[&["Index"]],
            "enumerate" | "contains" | "take" | "first" | "ordered" | "position" => {
                &[&["Index", "Rows", "Graph", "List", "Set", "Axis"]]
            }
            "minimum" => &[&["Snapshot"], &["Pattern"]],
            "executeWeights" => &[&["PoolPlan"], &["List"]],
            "verifyWeights" => &[&["PoolPlan"], &["List"], &["PoolRun"]],
            "compileQuery" | "discoverQuery" => &[&["Snapshot"], &["Pattern"], &["List"]],
            "checkCut" => &[&["List"]],
            "checkRetry" => &[&["Bool"], &["Bool"]],
            "expectPlan" => &[&["CountPlan"], &["List"], &["List"]],
            "runPlan" => &[&["CountPlan"], &["List", "Graph"], &["List"]],
            "distinguish" => &[
                &["CountPlan", "Representation"],
                &["List", "Graph", "Snapshot"],
                &["List", "Graph", "Snapshot"],
            ],
            "rankCards" => &[&["Cards"], &["Pattern", "Watch"], &["List"]],
            "selectCard" => &[&["Cards"], &["List"]],
            "recheck" => &[&["Selection"], &["Snapshot"]],
            "diffByKey" => &[&["Cards"], &["Cards"]],
            "diff" => &[&["Rows"], &["Rows"]],
            "current" | "verifyWatch" => &[&["Watch"]],
            "checkTypes" if pos.len() == 3 => {
                self.inspect_type(m, &pos[2], args);
                self.report
                    .deferred
                    .push((site(m, n), "checkTypes needs the selected graph".into()));
                &[view]
            }
            "checkTypes" => &[view, &["Pattern"]],
            "validate" | "conforms" if pos.len() == 1 => &[&["Path"]],
            "validate" | "conforms" => &[view, view],
            "equivalent"
                if pos[2].kind() == Kind::Reference
                    && pos[2].first_token().unwrap().text() == "simpleEntailment" =>
            {
                &[view, view]
            }
            "decode" => &[&["Graph"]],
            "equivalent"
                if pos[2].kind() == Kind::Reference
                    && pos[2].first_token().unwrap().text() == "integerLogic" =>
            {
                &[&["Description"], &["Description"]]
            }
            "equivalent" => {
                self.report.deferred.push((
                    site(m, n),
                    "equivalence requires simpleEntailment or integerLogic".into(),
                ));
                return;
            }
            "reportGraph" => &[&["Validation"]],
            "why" if seen.is_empty() => return,
            "why" | "whyNot" => &[&["Rows", "Cards", "Watch"]],
            "isomorphic" => &[&["Graph"], &["Graph"]],
            "project" => &[&["Rows", "Pattern"]],
            _ => return,
        };
        for (v, allowed) in pos.iter().zip(requirements) {
            self.require(m, v, args, name, allowed);
        }
    }

    fn compare_kinds(&mut self, m: ModuleId, n: &Node, actual: Sort, expected: Sort, name: &str) {
        if accepts_other(expected, actual) {
            if expected == "Int" {
                self.report
                    .deferred
                    .push((site(m, n), format!("{name} requires an integral value")))
            }
            return;
        }
        if actual == UNKNOWN
            || (expected == "Record" && matches!(actual, "Module" | "Namespace" | "Function"))
            || expected == UNKNOWN
            || (actual == "Term" && expected != "Term")
            || actual == "Resource"
            || (expected == "Resource" && actual == "IRI")
        {
            self.report.deferred.push((
                site(m, n),
                format!("{name} requires a value or graph check"),
            ));
        } else if expected != actual {
            self.diagnostic(
                m,
                n,
                "T001",
                format!("{name} requires {expected}, got {actual}"),
            );
        }
    }
    fn diagnostic(&mut self, m: ModuleId, n: &Node, code: &'static str, message: String) {
        self.report
            .diagnostics
            .push((site(m, n), self.program.error(m, n, code, message)));
    }
}
