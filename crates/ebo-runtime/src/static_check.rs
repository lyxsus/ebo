//! Conservative, graph-free analysis for the editor and CLI. Follow linked
//! function signatures, never call a function or read a graph. An unknown
//! value kind or a graph-dependent check is deferred to the selected view.
mod literals;
use crate::types::Type;
use ebo_modules::{BindingId, KindOfBinding, ModuleId, Problem, Program, Site};
use ebo_syntax::{Kind, Node};
use std::collections::{HashMap, HashSet};

type Sort = &'static str;
const UNKNOWN: Sort = "?";
type Params = HashMap<String, Sort>;

#[derive(Default)]
pub struct Analysis {
    pub bindings: Vec<(BindingId, Sort)>,
    pub diagnostics: Vec<(Site, Problem)>,
    pub deferred: Vec<(Site, String)>,
    /// Potential scorer calls in linked declarations. A branch can remain
    /// unevaluated and a higher-order value can reveal more calls at runtime.
    pub host_calls: Vec<HostCall>,
}

pub struct HostCall {
    pub site: Site,
    pub operation: String,
    pub backward: bool,
}
impl HostCall {
    pub fn requirement(&self) -> &'static str {
        if self.operation == "observe" {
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

pub fn analyze(program: &Program) -> Analysis {
    let mut c = Checker {
        program,
        active: HashSet::new(),
        depth: 0,
        known: HashMap::new(),
        report: Analysis::default(),
    };
    for (id, b) in program.bindings() {
        if let Some(body) = b.body() {
            let sort = c.infer(id);
            c.report.bindings.push((id, sort));
            let mut args = Params::new();
            for token in b.parameters() {
                let mut kind = UNKNOWN;
                if let Some(a) = token.parent().unwrap().first_child() {
                    kind = c.declared(b.owner, &a, &args);
                    c.contract(b.owner, &a, &args);
                    if matches!(kind, UNKNOWN | "Resource") {
                        c.report.deferred.push((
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
            c.inspect(b.owner, &body, &args);
            if let Some(a) = b.annotation() {
                c.contract(b.owner, &a, &args);
                c.compare(
                    (b.owner, &a, &args),
                    (b.owner, &body, &args),
                    b.name.text(),
                    false,
                );
            }
        }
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

fn site(module: usize, n: &Node) -> Site {
    Site {
        module,
        range: n.text_range(),
    }
}

impl Checker<'_> {
    fn builtin(&self, owner: ModuleId, name: &str, params: &Params) -> bool {
        !params.contains_key(name) && !self.program.module(owner).locals.contains_key(name)
    }

    fn annotation(&self, owner: ModuleId, ann: &Node, params: &Params) -> Node {
        let body = ann.first_child().unwrap();
        if body.kind() == Kind::Call
            && body.first_token().unwrap().text() == "at"
            && self.builtin(owner, "at", params)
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
        if body.kind() == Kind::Reference
            && t.kind() == Kind::Name
            && self.builtin(owner, t.text(), params)
            && let Some(Type::Primitive(p)) = Type::primitive(t.text())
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
        let base = t.text().split("::").next()?;
        if args.contains_key(base)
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
        if node.kind() != Kind::Index
            || head.kind() != Kind::Reference
            || token.kind() != Kind::Name
            || !self.builtin(m, token.text(), args)
        {
            return None;
        }
        token.text().parse().ok()
    }

    fn declared(&self, owner: ModuleId, ann: &Node, params: &Params) -> Sort {
        let body = self.annotation(owner, ann, params);
        if self.dense_type(owner, &body, params).is_some() {
            return "DenseTensor";
        }
        if let Some(t) = self.primitive(owner, &body, params) {
            return t;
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

    fn expression(&mut self, m: ModuleId, n: &Node, args: &Params) -> Sort {
        let t = n.first_token().unwrap();
        match n.kind() {
            Kind::Group => self.kind(m, &n.first_child().unwrap(), args),
            Kind::Literal if n.first_child().is_none() => match t.kind() {
                Kind::Number if !t.text().contains(['.', 'e', 'E']) => "Int",
                Kind::Bool => "Bool",
                Kind::StringLit => "String",
                Kind::ByteLiteral => "Bytes",
                _ => "Term",
            },
            Kind::Literal | Kind::Triple => "Term",
            Kind::Graph => "Graph",
            Kind::Pattern
                if n.children()
                    .any(|c| !matches!(c.kind(), Kind::Fact | Kind::Output)) =>
            {
                "Constraint"
            }
            Kind::Pattern => "Pattern",
            Kind::Structure => "Type",
            Kind::List => "List",
            Kind::Index if self.dense_type(m, n, args).is_some() => "DenseTensor",
            Kind::Reference if t.kind() == Kind::Var => UNKNOWN,
            Kind::Reference => {
                let name = t.text();
                if let Some(k) = args.get(name) {
                    return k;
                }
                if args.contains_key(name.split("::").next().unwrap()) {
                    return UNKNOWN;
                }
                if let Some(id) = self.resolve(m, name) {
                    if self.program.binding(id).kind == KindOfBinding::Function {
                        return "Function";
                    }
                    return self.infer(id);
                }
                if self.fixed(m, n, args).is_some() {
                    "IRI"
                } else {
                    UNKNOWN
                }
            }
            Kind::Binary => {
                let op = operator(n);
                if matches!(op.kind(), Kind::At | Kind::Minus)
                    && n.children()
                        .any(|v| self.kind(m, &v, args) == "DenseTensor")
                {
                    return "DenseTensor";
                }
                match op.kind() {
                    Kind::Compare | Kind::Implies | Kind::In => "Bool",
                    Kind::Range => "Interval",
                    Kind::Star | Kind::Plus | Kind::Slash | Kind::Caret => {
                        let kinds = n
                            .children()
                            .map(|p| self.kind(m, &p, args))
                            .collect::<Vec<_>>();
                        if kinds.contains(&"DenseTensor") {
                            return "DenseTensor";
                        }
                        if kinds.iter().all(|k| *k == "Int")
                            && matches!(op.kind(), Kind::Star | Kind::Plus)
                        {
                            "Int"
                        } else if kinds.iter().all(|k| matches!(*k, "Int" | "Rational")) {
                            "Rational"
                        } else if kinds.contains(&"Float")
                            && kinds
                                .iter()
                                .all(|k| matches!(*k, "Int" | "Rational" | "Float"))
                        {
                            "Float"
                        } else {
                            UNKNOWN
                        }
                    }
                    Kind::Arrow => "Type",
                    Kind::Pipe | Kind::Amp
                        if n.children()
                            .any(|p| self.primitive(m, &ungroup(p), args).is_some()) =>
                    {
                        "Type"
                    }
                    Kind::Pipe | Kind::Minus | Kind::Amp => {
                        match self.kind(m, &n.first_child().unwrap(), args) {
                            "IRI" | "Type" => "Type",
                            k => k,
                        }
                    }
                    _ => UNKNOWN,
                }
            }
            Kind::Call => {
                if n.first_child().unwrap().kind() != Kind::Reference
                    || args.contains_key(t.text().split("::").next().unwrap())
                {
                    return UNKNOWN;
                }
                if let Some(id) = self.resolve(m, t.text()) {
                    if self.program.binding(id).kind == KindOfBinding::Function {
                        return self.infer(id);
                    }
                    return UNKNOWN;
                }
                match t.text() {
                    "observe" => n.children().nth(2).map_or(UNKNOWN, |ty| {
                        if self.dense_type(m, &ty, args).is_some() {
                            "DenseTensor"
                        } else {
                            self.primitive(m, &ty, args).unwrap_or(UNKNOWN)
                        }
                    }),
                    "snapshot" | "materialize" | "remove" | "add" | "canonicalize" => "Snapshot",
                    "encode" => "Graph",
                    "sampleToken" | "argmax" | "length" => "Int",
                    "cat" => "String",
                    "arange" | "chunk" => "List",
                    "matmul" | "gelu" | "geluNew" | "silu" | "layerNorm" | "rmsNorm"
                    | "int8Linear" | "cachedAttention" | "causalAttention" | "rope"
                    | "causalMask" | "softmax" | "float32" | "addmm" | "concatLast"
                    | "repeatAxis" | "meanLast" | "sin" | "cos" | "rsqrt" | "tensor"
                    | "binaryResource" | "reshape" => "DenseTensor",
                    "base64" | "hex" | "tensorBytes" => "Bytes",
                    "toHex" | "toBase64" | "dtype" => "String",
                    "shapeOf" => "List",
                    "byteLength" => "Int",
                    "slice" | "gather" => n
                        .children()
                        .nth(1)
                        .map_or(UNKNOWN, |a| self.kind(m, &a, args)),
                    "watch" | "advance" => "Watch",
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
                    "parseSource" => "Syntax",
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
                    "least" | "successors" | "union" | "singleton" | "objects" => "Set",
                    "matrix" | "inverse" | "dropRows" => "Matrix",
                    "axis" | "keys" | "columnKeys" => "Axis",
                    "keyed" => "Keyed",
                    "lower" | "incidence" | "weighted" | "contract" | "comparePlans"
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
                    "random" | "split" => "Stream",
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
                    "exp" | "log" | "relu" | "sigmoid" | "tanh" | "erf" => {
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

    fn inspect(&mut self, owner: ModuleId, root: &Node, args: &Params) {
        for n in root.descendants() {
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
                continue;
            }
            if n.kind() == Kind::Binary && operator(&n).kind() == Kind::Plus {
                for child in n.children() {
                    self.require(
                        owner,
                        &child,
                        args,
                        "+",
                        &["Int", "Rational", "Float", "Decimal", "DenseTensor"],
                    );
                }
            }
            if n.kind() != Kind::Call || n.first_child().unwrap().kind() != Kind::Reference {
                continue;
            }
            let name = n.first_token().unwrap().text().to_string();
            if args.contains_key(name.split("::").next().unwrap()) {
                continue;
            }
            let Some(id) = self.resolve(owner, &name) else {
                if self.builtin(owner, &name, args) {
                    self.inspect_builtin(owner, &n, &name, args);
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
            let params = b.parameters();
            if params.len() != n.children().count() - 1 {
                self.diagnostic(
                    owner,
                    &n,
                    "P001",
                    format!(
                        "{name} expects {} arguments, got {}",
                        params.len(),
                        n.children().count() - 1
                    ),
                );
                continue;
            }
            let mut earlier = Params::new();
            for (param, arg) in params.iter().zip(n.children().skip(1)) {
                if let Some(ann) = param.parent().unwrap().first_child() {
                    self.compare(
                        (b.owner, &ann, &earlier),
                        (owner, &arg, args),
                        &format!("{name} argument {}", param.text()),
                        true,
                    );
                }
                earlier.insert(param.text().to_owned(), UNKNOWN);
            }
        }
    }

    // Validate type syntax without forcing lexical aliases or type constructors.
    fn contract(&mut self, m: ModuleId, ann: &Node, args: &Params) {
        let raw = ann.first_child().unwrap();
        if raw.kind() == Kind::Call
            && raw.first_token().unwrap().text() == "at"
            && self.builtin(m, "at", args)
        {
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
            for dim in ty.children().skip(1) {
                self.require(
                    m,
                    &dim,
                    args,
                    "dimension",
                    &["Int", "Rational", "Rows", "Set", "Axis", "List"],
                );
            }
            return;
        }
        if ty.kind() == Kind::Call
            && ty.first_token().unwrap().text() == "Matrix"
            && self.builtin(m, "Matrix", args)
        {
            if ty.children().count() != 4 {
                self.diagnostic(m, &ty, "T003", "use Matrix(Rational, rows, columns)".into())
            }
            return;
        }
        self.inspect_type(m, &ty, args);
    }

    fn inspect_type(&mut self, m: ModuleId, n: &Node, args: &Params) {
        let mut work = vec![n.clone()];
        while let Some(node) = work.pop() {
            match node.kind() {
                Kind::Group => work.extend(node.children()),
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
                Kind::Reference | Kind::Call | Kind::Lookup => {
                    if let Some(i) = self.fixed(m, &node, args) {
                        if let Err(e) = Type::named(i) {
                            self.diagnostic(m, &node, e.code, e.message);
                        }
                    } else {
                        let ty = self.kind(m, &node, args);
                        if !matches!(ty, UNKNOWN | "Type" | "IRI" | "Term" | "Resource") {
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
                format!("{name} requires {}, got {actual}", allowed.join(" or ")),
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
            if local.contains_key(name.split("::").next().unwrap()) {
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
            if node.kind() != Kind::Call
                || node
                    .first_child()
                    .is_none_or(|n| n.kind() != Kind::Reference)
                || !self.builtin(module, name, local)
            {
                break;
            }
            match name {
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
                ("snapshot" | "materialize", "incremental") => Some("Bool"),
                ("snapshot" | "materialize", "complete") => Some("List"),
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
                    "solve" | "witness" | "least" | "discover" | "discoverQuery" | "discoverPool"
                    | "discoverChoice" | "discoverTop",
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
        if name == "discover" && !seen.contains("edits") {
            self.diagnostic(
                m,
                n,
                "C001",
                "discover requires an explicit edits policy".into(),
            );
        }
        if matches!(name, "watch" | "advance") {
            self.watch_source(m, &pos[usize::from(name == "advance")], args);
        }
        let backward = matches!(
            name,
            "framePullback" | "graphPullback" | "trainFrame" | "trainGraph" | "continueTraining"
        );
        if backward || matches!(name, "observe" | "scoreFrame" | "scoreGraph" | "propose") {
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
        let view: &[Sort] = &["Graph", "Snapshot"];
        let requirements: &[&[Sort]] = match name {
            "observe" => &[&["String"]],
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
            "parseSource" => &[&["String"]],
            "syntaxRoot" => &[&["Syntax"]],
            "reflect" => &[&["Clause", "Theory", "Evidence", "Syntax", "RuleProof"]],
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
            "bernoulli" | "shuffle" | "split" => &[&["Stream"]],
            "axesOf" | "storageSlot" | "withAxes" | "positional" | "reduceSum" | "reorder"
            | "appendRows" => &[&["DenseTensor"]],
            "uniform" => &[&["List"]],
            "sum" | "mean" => &[&["List", "DenseTensor"]],
            "expectation" => &[&["Distribution"]],
            "gather" => &[&["List", "DenseTensor", "Bytes"], &["List", "DenseTensor"]],
            "sampleToken" | "gelu" | "geluNew" | "silu" | "argmax" | "meanLast" | "softmax"
            | "causalMask" | "rope" | "rsqrt" | "cos" | "sin" | "chunk" | "repeatAxis"
            | "tensorBytes" | "shapeOf" | "dtype" | "reshape" => &[&["DenseTensor"]],
            "matmul" | "concatLast" | "rmsNorm" => &[&["DenseTensor"], &["DenseTensor"]],
            "int8Linear" | "layerNorm" | "addmm" | "cachedAttention" | "causalAttention" => {
                &[&["DenseTensor"], &["DenseTensor"], &["DenseTensor"]]
            }
            "byteLength" | "slice" | "toList" => &[&["DenseTensor", "Bytes"]],
            "base64" | "hex" | "tensor" => &[&["String"]],
            "toHex" | "toBase64" => &[&["Bytes"]],
            "scatterAdd" => &[&["List", "DenseTensor"], &["List", "DenseTensor"]],
            "shard" => &[&["List"], &["List"]],
            "inverse" => &[&["Matrix"]],
            "inner" => &[&["Vector"], &["Vector"]],
            "pullback" => &[&["Matrix"], &["Vector"]],
            "dropRows" => &[&["Matrix"], &["Int", "Rational"]],
            "load" => &[&["String"]],
            "snapshot" | "materialize" => &[&["Graph"]],
            "asserted" | "canonicalize" => &[&["Snapshot"]],
            "remove" | "add" => &[&["Snapshot"], &["Graph"]],
            "match" | "watch" => &[&["Snapshot"], &["Pattern"]],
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
            "size" | "enumerate" | "contains" | "take" | "first" | "ordered" | "position" => {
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
            "checkTypes" => &[&["Snapshot"], &["Pattern"]],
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
        if (expected == "Rational" && actual == "Int")
            || (expected == "Int" && actual == "Rational")
        {
            if expected == "Int" {
                self.report
                    .deferred
                    .push((site(m, n), format!("{name} requires an integral value")))
            }
            return;
        }
        if expected == "Type" && actual == "IRI" {
            // The annotation supplies a type context for this class or datatype IRI.
            return;
        }
        if actual == UNKNOWN
            || expected == UNKNOWN
            || (actual == "Term" && expected != "Term")
            || actual == "Resource"
            || (expected == "Resource" && actual == "IRI")
        {
            self.report.deferred.push((
                site(m, n),
                format!("{name} requires a value or graph check"),
            ));
        } else if expected != actual
            && !(expected == "Term" && matches!(actual, "Int" | "String" | "Bool" | "IRI"))
        {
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
