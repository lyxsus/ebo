//! Positive and negative controls for reflected inference. Inspected programs
//! may contain host operations. Only closed numerical fixtures are executed.
use ebo_modules::{Program, Source};
use ebo_runtime::static_check::semantic_graph;
use oxrdf::{NamedNode, NamedOrBlankNode, Term, Triple};

fn e(name: &str) -> NamedNode {
    NamedNode::new(format!("urn:ebo:semantic:v1:{name}")).unwrap()
}
struct Graph(Vec<Triple>);

impl Graph {
    fn new(body: &str) -> Self {
        let source = format!("...std::prelude.\n{body}");
        let p = Program::link(Source::new("test", source), |_, _| {
            panic!("unexpected import")
        })
        .unwrap();
        Self(semantic_graph(&p))
    }
    fn binding(&self, name: &str) -> &NamedNode {
        self.0
            .iter()
            .find_map(|t| {
                let (NamedOrBlankNode::NamedNode(s), Term::Literal(v)) = (&t.subject, &t.object)
                else {
                    return None;
                };
                (t.predicate == e("name") && v.value() == name).then_some(s)
            })
            .unwrap_or_else(|| panic!("no binding {name}"))
    }
    fn objects(&self, subject: &NamedNode, pred: &str) -> Vec<&Term> {
        let key = e(pred);
        self.0
            .iter()
            .filter(|t| {
                matches!(&t.subject,NamedOrBlankNode::NamedNode(s) if s==subject)
                    && t.predicate == key
            })
            .map(|t| &t.object)
            .collect()
    }
    fn one(&self, subject: &NamedNode, pred: &str) -> &NamedNode {
        let values = self.objects(subject, pred);
        match values.as_slice() {
            [Term::NamedNode(v)] => v,
            _ => panic!("expected one {pred} for {subject}, got {values:?}"),
        }
    }
    fn text(&self, name: &str, pred: &str) -> Option<&str> {
        let values = self.objects(self.binding(name), pred);
        match values.as_slice() {
            [Term::Literal(v)] => Some(v.value()),
            [] => None,
            _ => panic!("invalid {pred} on {name}: {values:?}"),
        }
    }
    fn check(&self, name: &str, signature: &str) {
        assert_eq!(
            self.text(name, "signatureText"),
            Some(signature),
            "{name} {:?}",
            self.text(name, "typeReason")
        );
        assert_eq!(self.one(self.binding(name), "typeStatus"), &e("Inferred"));
    }
    fn unknown(&self, name: &str) {
        assert_eq!(self.text(name, "signatureText"), None, "{name}");
        assert_eq!(self.one(self.binding(name), "typeStatus"), &e("Unknown"));
        assert!(self.text(name, "typeReason").is_some());
    }
}

#[test]
fn open_fields_share_types_without_forgetting_extra_fields() {
    let g = Graph::new(
        r#"
pub getX(r) = r::x.
pub keyed(r) = r::("x").
pub repeated(r) = (a: r::x, b: r::("x")).
pub both(r) = (n: r::left::name, v: r::right).
pub point = (x: 3, y: true).
pub first = getX(point).
pub second = getX((x: "two", label: "yes")).
pub nested = both((left: (name: "a", age: 2), right: 5, unused: 1)).
pub missing = getX((y: 1, z: 2)).
pub wrong = getX(1).
pub changing(r,k) = r::(k).
"#,
    );
    g.check("getX", "((x: T0, ...R1)) -> T0");
    g.check("keyed", "((x: T0, ...R1)) -> T0");
    g.check("repeated", "((x: T0, ...R1)) -> (a: T0, b: T0)");
    g.check("first", "Int");
    g.check("second", "String");
    g.check("nested", "(n: String, v: Int)");
    g.check("changing", "(T0, T1) -> Member(T0, k)");
    for n in ["missing", "wrong"] {
        g.unknown(n);
    }
    let fun = g.one(g.binding("getX"), "scheme");
    let row = g.one(g.one(fun, "typeSlot"), "slotType");
    let field = g.one(g.one(row, "typeSlot"), "slotType");
    assert_eq!(field, g.one(fun, "resultType"));
    let tail = g.one(row, "rowTail");
    assert!(matches!(g.objects(tail,"lacksField").as_slice(),[Term::Literal(k)] if k.value()=="x"));
}

#[test]
fn projection_spread_and_annotations_preserve_width_and_check_disjointness() {
    let g = Graph::new(
        r#"
pub Point = (x: Int, y: Int).
pub wider(p: Point) = p.
pub width = wider((x: 1, y: 2, tag: "origin")).
pub invalid = wider((x: 1, y: false)).
pub extend(p) = (...p, extra: true).
pub result = extend((x: 1, y: 2)).
pub duplicate = extend((x: 1, extra: 2)).
pub selectPair(r) = r::{x,y}.
pub pair = selectPair(result).
pub outside = selectPair(result)::extra.
pub local(p: Point) = { a = p::x * p::x. b = p::y * p::y. a + b }.
pub captured(p) = { extract() = p::x. extract() }.
pub check = captured((x: 4, more: true)).
"#,
    );
    g.check("width", "(tag: String, x: Int, y: Int)");
    g.check("result", "(extra: Bool, x: Int, y: Int)");
    g.check("pair", "(x: Int, y: Int)");
    g.check("local", "((x: Int, y: Int, ...R0)) -> Int");
    g.check("check", "Int");
    for n in ["invalid", "duplicate", "outside"] {
        g.unknown(n);
    }
}

#[test]
fn lexical_evidence_and_named_calls_do_not_leak_between_instances() {
    let g = Graph::new(
        r#"
pub cfg = (limit: true, name: "outer").
pub local(cfg) = { capturedLimit = cfg::limit. capturedLimit }.
pub named(x: Int,y: String) = (a:x,b:y).
pub args = (y:"label",x:5).
pub spread = named(...args).
pub explicit = named(y:"text",x:4).
pub call = local((limit: 42, name: "inner")).
pub wrong = named(...args,x:2).
"#,
    );
    g.check("call", "Int");
    g.unknown("capturedLimit");
    g.check("spread", "(a: Int, b: String)");
    g.check("explicit", "(a: Int, b: String)");
    g.unknown("wrong");
}

impl Graph {
    fn decl(&self, name: &str) -> &NamedNode {
        self.one(self.binding(name), "declaration")
    }
    fn effects(&self, name: &str, status: &str) {
        let decl = self.decl(name);
        assert_eq!(
            self.one(decl, "effectStatus"),
            &e(status),
            "effects of {name}"
        );
        assert_eq!(
            !self.objects(decl, "mayEffect").is_empty(),
            matches!(status, "Possible" | "OpenSet")
        );
        assert_eq!(
            !self.objects(decl, "unknownEffectAt").is_empty(),
            matches!(status, "Unknown" | "OpenSet")
        );
    }
}

#[test]
fn caller_specific_effects_are_separate_from_the_generic_body() {
    let g = Graph::new(
        r#"
...std::rdf::prelude.
pub keep(x)=x.
pub reader(path)=load(path).
pub invoke(f,x)=f(x).
pub pure=invoke(keep,4).
pub file=invoke(reader,"source").
pub forward(f,x)=invoke(f,x).
pub safe=forward(keep,4).
pub effect=forward(reader,"path").
pub strict=invoke(keep,load("input")).
pub delayed(f)(x)=f(x).
pub local=delayed(keep)(4).
pub remote=delayed(reader)("file").
pub make(f)=x=>f(x).
pub viaClosure=make(keep)(4).
pub readClosure=make(reader)("data").
"#,
    );
    for name in ["pure", "safe", "local", "viaClosure"] {
        g.effects(name, "NoKnownEffect");
    }
    for name in ["file", "effect", "strict", "remote", "readClosure"] {
        g.effects(name, "Possible");
    }
    g.effects("invoke", "OpenSet");
    g.effects("forward", "OpenSet");
    let pure = g.one(g.decl("pure"), "body");
    let frame = g.one(pure, "callContext");
    assert_eq!(g.one(frame, "contextTarget"), g.decl("invoke"));
    assert_eq!(g.objects(frame, "boundArgument").len(), 2);
    let inner = g.one(frame, "callContext");
    assert_eq!(g.one(inner, "contextTarget"), g.decl("keep"));
    let inner_file = g.one(
        g.one(g.one(g.decl("file"), "body"), "callContext"),
        "callContext",
    );
    assert_eq!(g.one(inner_file, "contextTarget"), g.decl("reader"));
    let parameter = g.one(g.decl("invoke"), "effectParameter");
    assert_eq!(g.one(inner, "contextParameter"), parameter);
    let left = g.one(inner, "callbackBinding");
    let right = g.one(inner_file, "callbackBinding");
    assert_eq!(g.one(left, "formalParameter"), parameter);
    assert_eq!(g.one(right, "formalParameter"), parameter);
    assert_ne!(g.one(left, "actualSource"), g.one(right, "actualSource"));
    assert!(g.objects(pure, "effectParameter").is_empty());
    assert!(g.objects(g.decl("file"), "effectParameter").is_empty());
    assert_ne!(inner, inner_file);
    assert_eq!(
        g.one(inner, "contextSite"),
        g.one(inner_file, "contextSite")
    );
}

#[test]
fn contexts_follow_finite_callbacks_module_exports_and_computed_fields() {
    let g = Graph::new(
        r#"
...std::rdf::prelude.
{ map } = std::collections.
{ uniform } = std::random.
{ expectation } = std::nn.
pub clean(v)=1.
pub read(v)=load("data").
pub functions=(safe:clean,other:read).
pub selectFn(record,key)=record::(key)(0).
pub yes=selectFn(functions,"safe").
pub no=selectFn(functions,"other").
pub indirect(key)=selectFn(functions,key).
pub transform(xs)=map(f=>f(0),xs).
pub plain=transform([clean]).
pub both=transform([clean,read]).
pub draw(d)=expectation(d,f=>f(0)).
pub localDraw=draw(uniform([clean])).
pub fileDraw=draw(uniform([clean,read])).
pub obj = {pub apply(x) = clean(x).}.
pub run(f) = f(1).
pub moduleResult=run(obj).
"#,
    );
    for name in ["yes", "plain", "localDraw", "moduleResult"] {
        g.effects(name, "NoKnownEffect");
    }
    for name in ["no", "both", "fileDraw"] {
        g.effects(name, "Possible");
    }
    for name in ["selectFn", "indirect", "transform", "draw"] {
        assert!(
            !g.objects(g.decl(name), "unknownEffectAt").is_empty(),
            "{name}"
        );
    }
}

#[test]
fn type_witnesses_are_scoped_and_fresh_at_each_application() {
    let g = Graph::new(
        r#"
pub keep(T: Type, x: T): T = x.
pub staged(T: Type)(x: T) = x.
pub forward(A: Type, v: A) = keep(A, v).
pub intValue = keep(Int, 9).
pub textValue = keep(String, "word").
pub autoValue = keep(true).
pub later = staged(Int)(7).
pub alias = forward(String, "ok").
pub key = keep((x: Int), (x: 1, y: true)).
pub pair = (a: keep(Int, 42), b: keep("different")).
pub conflict = keep(String, 0).
pub wrong = staged(Bool)("oops").
pub implicitList = keep([1, 2]).
pub badField = keep((x: Int), (x: "x")).
"#,
    );
    g.check("keep", "(Type(T0), T0) -> T0");
    g.check("staged", "(Type(T0)) -> (T0) -> T0");
    g.check("forward", "(Type(T0), T0) -> T0");
    for name in ["intValue", "later"] {
        g.check(name, "Int");
    }
    for name in ["textValue", "alias"] {
        g.check(name, "String");
    }
    g.check("autoValue", "Bool");
    g.check("key", "(x: Int, y: Bool)");
    g.check("pair", "(a: Int, b: String)");
    for name in ["conflict", "wrong", "implicitList", "badField"] {
        g.unknown(name);
    }
    for edge in ["usesTypeParameter", "denotesType", "typeArgument"] {
        assert!(g.0.iter().any(|t| t.predicate == e(edge)), "{edge}");
    }
}

#[test]
fn type_functions_admit_nested_products_and_callable_contracts() {
    let g = Graph::new(
        r#"
Transform(A: Type, B: Type) = (apply: A -> B).
Tagged = (tag: String).
Converter = Transform(Int, Bool) & Tagged.
pub runIt(f: Transform(Int, Bool), n: Int) = f(n).
pub runTagged(f: Converter, n: Int) = f::apply(n).
pub yes(x: Int) = x == 1.
pub bad(x: Int) = 2.
pub checked = runIt(yes, 1).
pub tagged = runTagged((tag: "one", apply: yes), 1).
pub mismatch = runIt(bad, 1).
pub missing = runTagged((apply: yes), 1).
"#,
    );
    g.check("runIt", "((apply: (Int) -> Bool, ...R0), Int) -> Bool");
    g.check("checked", "Bool");
    g.check("tagged", "Bool");
    g.unknown("mismatch");
    g.unknown("missing");
}

impl Graph {
    fn number(&self, subject: &NamedNode, pred: &str) -> Option<usize> {
        match self.objects(subject, pred).as_slice() {
            [Term::Literal(v)] => Some(v.value().parse().unwrap()),
            [] => None,
            _ => panic!("invalid {pred}"),
        }
    }
    fn dimensions(&self, name: &str, status: &str) -> Vec<&NamedNode> {
        let mut ty = self.one(self.binding(name), "scheme");
        while !self.objects(ty, "resultType").is_empty() {
            ty = self.one(ty, "resultType");
        }
        let shape = self.one(ty, "typeShape");
        assert_eq!(self.one(shape, "shapeStatus"), &e(status), "{name}");
        let mut dims = self
            .objects(shape, "dimension")
            .into_iter()
            .map(|v| match v {
                Term::NamedNode(id) => id,
                _ => panic!("invalid dimension"),
            })
            .collect::<Vec<_>>();
        dims.sort_by_key(|k| self.number(k, "position").unwrap());
        assert_eq!(self.number(shape, "rank"), Some(dims.len()));
        dims
    }
    fn shape(&self, name: &str, expected: &[usize]) {
        let dims = self
            .dimensions(name, "Resolved")
            .into_iter()
            .map(|v| self.number(v, "size").unwrap())
            .collect::<Vec<_>>();
        assert_eq!(dims, expected, "{name}");
    }
}

#[test]
fn sizes_are_values_and_forward_across_application_stages() {
    let g = Graph::new(
        r#"
...std::tensor::prelude.
pub copy(n: Int, a: Float32[n]): Float32[n] = a.
pub forward(k: Int, v: Float32[k]) = copy(k, v).
pub staged(n: Int)(a: Float32[n]) = a.
pub grid(m: Int, n: Int, v: Float32[m, n]) = v.
pub next(n: Int, x: Float32[n + 1]) = x.
pub direct = copy(2, Float32[4, 5]).
pub another = copy(3, Float32[1, 2, 3]).
pub via = forward(2, Float32[1, 2]).
pub later = staged(2)(Float32[0, 1]).
pub step = next(2, Float32[1, 2, 3]).
pub rect = grid(1, 2, Float32[[1, 2]]).
pub wrong = copy(3, Float32[4, 5]).
pub badStep = next(1, Float32[1, 2, 3]).
pub swapped = grid(2, 1, Float32[[1, 2]]).
pub badReturn(n: Int, v: Float32[n]): Float32[n + 1] = v.
pub incorrect = badReturn(2, Float32[1, 2]).
pub ragged = Float32[[1], [2, 3]].
pub short: Float32[2, 3] = [[1, 2, 3]].
"#,
    );
    g.check(
        "copy",
        "(Int, DenseTensor(Float32)) -> DenseTensor(Float32)",
    );
    for name in ["copy", "forward", "staged", "next"] {
        let dims = g.dimensions(name, "Symbolic");
        assert_eq!(dims.len(), 1);
        let param = g.one(dims[0], "sizeParameter");
        assert!(
            g.0.iter()
                .any(|t| t.predicate == e("dependsOnSize")
                    && t.object == Term::NamedNode(param.clone())),
            "{name}"
        );
    }
    for name in ["direct", "via", "later"] {
        g.shape(name, &[2]);
    }
    for name in ["another", "step"] {
        g.shape(name, &[3]);
    }
    g.shape("rect", &[1, 2]);
    for name in [
        "wrong",
        "badStep",
        "swapped",
        "incorrect",
        "badReturn",
        "ragged",
        "short",
    ] {
        g.unknown(name);
    }
}

#[test]
fn shapes_drive_indexing_products_and_reshape_checks() {
    let g = Graph::new(
        r#"
...std::tensor::prelude.
pub v = Float32[2, 3].
pub w: Float32[2, 3] = [[1, 2, 3], [4, 5, 6]].
pub t = transpose(w).
pub mm = w @ t.
pub mv = t @ v.
pub dotValue = v @ v.
pub scaled = w * 2.
pub flat = reshape(w, [6]).
pub size = shapeOf(w).
pub recover = reshape(flat, shapeOf(w)).
pub picked = w[1].
pub number = w[1, 0].
pub total = sum(w).
pub many = w[[0, 0, 1]].
pub data = toList(w).
pub bits = tensor("Int64", [4, 8]).
pub first = bits[0].
pub mismatch = w @ v.
pub tooMany = reshape(w, [7]).
pub nonIntegral = reshape(w, [12,1 / 2]).
pub exact = reshape(w, [4 / 2, (1 / 2) * 6]).
pub fractional(n:Int) = reshape(w,[n / 2, 4]).
pub odd = fractional(3).
pub zero = reshape(w,[6 / 0]).
pub symbolicZero(n:Int) = reshape(w, [n / 0]).
pub tooLarge = reshape(w,[18446744073709551615 + 1]).
pub outOfBounds = w[2].
pub invalid = tensor("Int64", [2, 3], [4, 8]).
"#,
    );
    for (name, expected) in [
        ("v", &[2][..]),
        ("w", &[2, 3]),
        ("t", &[3, 2]),
        ("mm", &[2, 2]),
        ("mv", &[3]),
        ("scaled", &[2, 3]),
        ("flat", &[6]),
        ("exact", &[2, 3]),
        ("recover", &[2, 3]),
        ("picked", &[3]),
        ("many", &[3, 3]),
        ("bits", &[2]),
    ] {
        g.shape(name, expected);
    }
    for name in ["dotValue", "number", "total"] {
        g.check(name, "Float");
    }
    g.check("size", "List(Int)");
    g.check("first", "Int");
    g.check("data", "List(List(Float))");
    assert!(
        g.objects(g.binding("fractional"), "sizeConstraint")
            .iter()
            .any(|v| {
                matches!(v, Term::NamedNode(node) if g.one(node,"relation") == &e("NaturalExtent")
          && g.one(node,"constraintStatus") == &e("Unknown"))
            })
    );
    for name in [
        "mismatch",
        "tooMany",
        "outOfBounds",
        "invalid",
        "nonIntegral",
        "zero",
        "symbolicZero",
        "odd",
        "tooLarge",
    ] {
        g.unknown(name);
    }
}

#[test]
fn dependent_type_functions_and_keyed_access_specialize_by_value() {
    let g = Graph::new(
        r#"
kind(flag: Bool) = if(flag, Int, String).
pub pick(flag: Bool, x: kind(flag)): kind(flag) = x.
pub either(flag: Bool) = if(flag, 3, "s").
pub forward(flag: Bool) = either(flag).
pub data = (x: 1, y: "text").
pub get(r, key) = r::(key).
pub named = get(data, "y").
pub literal = get(data, "x").
pub missing = get(data, "absent").
pub some = pick(true, 9).
pub stringCase = pick(false, "word").
pub nope = pick(false, 9).
pub selected = forward(true).
pub other = forward(false).
"#,
    );
    g.check("kind", "(Bool) -> Type(if(flag, Int, String))");
    g.check(
        "pick",
        "(Bool, if(flag, Int, String)) -> if(flag, Int, String)",
    );
    g.check("either", "(Bool) -> if(flag, Int, String)");
    g.check("forward", "(Bool) -> if(flag, Int, String)");
    for name in ["some", "selected", "literal"] {
        g.check(name, "Int");
    }
    for name in ["stringCase", "other", "named"] {
        g.check(name, "String");
    }
    g.check("get", "(T0, T1) -> Member(T0, key)");
    for name in ["missing", "nope"] {
        g.unknown(name);
    }
    let result = g.one(g.one(g.binding("pick"), "scheme"), "resultType");
    let condition = g.one(result, "conditionParameter");
    assert!(g.0.iter().any(
        |t| t.predicate == e("usesCondition") && t.object == Term::NamedNode(condition.clone())
    ));
    for (edge, kind) in [("trueType", "Int"), ("falseType", "String")] {
        assert!(
            matches!(g.objects(g.one(result,edge),"constructor").as_slice(),[Term::Literal(v)] if v.value()==kind)
        );
    }
}

#[test]
fn inferred_shapes_match_checked_execution() {
    use ebo_runtime::program::{Engine, Value};
    let body = r#"
...std::tensor::prelude.
keep(T: Type, x: T): T = x.
copy(n: Int, a: Float32[n]): Float32[n] = a.
next(n: Int, x: Float32[n + 1]) = x.
w: Float32[2, 3] = [[1, 2, 3], [4, 5, 6]].
v = Float32[2, 3].
t = transpose(w).
pub copied = copy(2, v).
pub shifted = next(1, v).
pub mm = w @ t.
pub mv = t @ v.
pub product = v @ v.
pub textValue = keep(String, "ok").
pub implicit = keep(true).
"#;
    let g = Graph::new(body);
    let p = Program::link(
        Source::new("checked", format!("...std::prelude.\n{body}")),
        |_, _| panic!("unexpected import"),
    )
    .unwrap();
    let mut deny = |_: &str, _: &str| panic!("unexpected read");
    let mut engine = Engine::new(&p, &mut deny);
    for name in [
        "copied",
        "shifted",
        "t",
        "mm",
        "mv",
        "product",
        "textValue",
        "implicit",
    ] {
        let value = engine
            .run_checked(Some(name))
            .unwrap()
            .values
            .pop()
            .unwrap()
            .1;
        match value {
            Value::Dense(t) => {
                g.shape(name, t.shape());
                g.check(name, &format!("DenseTensor({})", t.dtype()));
            }
            Value::Float(_) => g.check(name, "Float"),
            Value::String(_) => g.check(name, "String"),
            Value::Bool(_) => g.check(name, "Bool"),
            _ => panic!("unexpected value for {name}"),
        }
    }
}

#[test]
fn ebo_rules_rederive_obligations_and_contexts_from_premises() {
    use ebo_runtime::{
        program::{Value, offline_call},
        view::Data,
    };
    use std::collections::HashSet;
    const RULES: &str = include_str!("../../../docs/semantic-rules.ebo");
    let g = Graph::new(
        r#"
...std::rdf::prelude.
...std::tensor::prelude.
{ softmax, causalMask } = std::nn.
pub masked = softmax(causalMask(Float64[[1,2],[3,4]])).
pub id(T: Type, x: T) = x.
pub copy(n: Int, a: Float32[n]) = reshape(a,[n,1]).
pub choose(flag: Bool) = if(flag,1,"no").
pub keep(v) = v.
pub reader(p) = load(p).
pub call(f, v) = f(v).
pub visit(f, xs) = std::collections::map(f, xs).
pub quiet = call(keep, "unused").
pub read = call(reader, "file").
pub copyRow(r) = (z: true, ...r).
pub combine(a, b) = (...a, ...b, marked:true).
pub element(xs,i)=(xs[0],xs[i]).
pub guarded(r,xs,flag:Bool)=(r::(if(flag,"x","y")),xs[if(flag,0,1)]).
pub item = <urn:Person>(id:<urn:a>).
pub modelKey = config::("limit").
pub enclosing(x) = { fromX = x::field. proxy = fromX. proxy }.
pub visible = [x::key for x in xs if x::key == <urn:visible>].
:: = <urn:example:>.
pub Details = shape { name: String }.
pub Entry = shape { details: Details? }.
pub who = view(Entry,graph {}[::ada]).
pub field(r, k) = (r::x, r::("y"), r::(k), r::{x,y}).
pub rows = match(snapshot(graph { <urn:a> <urn:p> <urn:b>. }), pattern(?x) { ?x <urn:p> <urn:b>. }).
pub records = std::collections::rowRecords(rows).
"#,
    );
    let predicates = [
        "usesTypeParameter",
        "usesSizeParameter",
        "dependsOnSize",
        "valueRule",
        "usesCondition",
        "requiresField",
        "copiesField",
        "mergeRow",
        "keyParameter",
        "indexParameter",
        "subjectKey",
        "sourceConstraint",
        "guardedKey",
        "guardedIndex",
        "requiredIri",
        "lexicalInput",
        "requiresCapture",
        "fixedIndex",
        "maskedScores",
        "bindsType",
        "bindsCondition",
        "outputColumn",
        "rowSource",
        "fieldAccess",
        "dependsOnInput",
        "requiredKey",
        "disjointFromPrefix",
        "proposalClass",
        "proposalOperation",
        "callsParameter",
        "usesShape",
        "nestedShape",
        "endpointKind",
    ];
    let test = |pred: &NamedNode| predicates.iter().any(|name| *pred == e(name));
    let reports: HashSet<_> =
        g.0.iter()
            .filter(|t| t.predicate == e("effectStatus"))
            .map(|t| t.subject.clone())
            .collect();
    let summary = |t: &Triple| {
        reports.contains(&t.subject)
            && (t.predicate == e("mayEffect") || t.predicate == e("unknownEffectAt"))
    };
    let data = Value::Graph(
        Data::new(
            "premises".into(),
            ebo_data::Dataset::from_triples(
                g.0.iter()
                    .filter(|t| {
                        !test(&t.predicate)
                            && t.predicate != e("mayEffect")
                            && t.predicate != e("unknownEffectAt")
                    })
                    .cloned(),
            ),
        )
        .into(),
    );
    let replay = |source: &str, entry: &str| {
        let p = Program::link(Source::new("policy", source), |_, _| {
            panic!("unexpected import")
        })
        .unwrap();
        let Value::Derivation(proof) = offline_call(&p, entry, vec![data.clone()]).unwrap() else {
            panic!("missing proof")
        };
        proof
            .rows()
            .map(|[a, b, c]| {
                Triple::new(
                    NamedOrBlankNode::NamedNode((*a).clone()),
                    (*b).clone(),
                    (*c).clone(),
                )
            })
            .filter(|t| test(&t.predicate) || summary(t))
            .collect::<HashSet<_>>()
    };
    let expected =
        g.0.iter()
            .filter(|t| test(&t.predicate))
            .cloned()
            .collect::<HashSet<_>>();
    assert_eq!(replay(RULES, "explainConstraints"), expected);
    for pred in predicates {
        assert!(
            expected.iter().any(|t| t.predicate == e(pred)),
            "missing {pred}"
        );
    }
    for (removed, dependent) in [
        ("bindsType", "usesTypeParameter"),
        ("usesSizeParameter", "dependsOnSize"),
        ("requiresField", "copiesField"),
        ("usesShape", "nestedShape"),
        ("mergeRow", "disjointFromPrefix"),
        ("proposalClass", "proposalOperation"),
    ] {
        let weakened = match removed {
            "usesShape" => RULES.replace("e::shapeMember, ?", "e::noMember, ?"),
            "mergeRow" => RULES.replace("e::spreadInput, ?row", "e::noSpread, ?row"),
            "proposalClass" => RULES.replace("e::valueIri, ?class", "e::noIri, ?class"),
            "bindsType" => RULES.replace(
                "e::domainConstructor, op::Type",
                "e::domainConstructor, op::Missing",
            ),
            "usesSizeParameter" => RULES
                .replace(
                    "e::domainConstructor, op::Int",
                    "e::domainConstructor, op::Missing",
                )
                .replace("e::sizeArgument, ?use", "e::removedSize, ?use")
                .replace("transfer::reshape", "transfer::missing")
                .replace("transfer::construct", "transfer::missingConstruct"),
            _ => RULES
                .replace("e::pathField,", "e::removedPath,")
                .replace("e::projectionField,", "e::removedProjection,")
                .replace("e::constantField,", "e::removedConstant,"),
        };
        let got = replay(&weakened, "explainConstraints");
        assert!(got.is_subset(&expected));
        assert!(!got.iter().any(|t| t.predicate == e(removed)));
        assert!(!got.iter().any(|t| t.predicate == e(dependent)));
    }
    let expected =
        g.0.iter()
            .filter(|t| summary(t))
            .cloned()
            .collect::<HashSet<_>>();
    assert_eq!(replay(RULES, "explain"), expected);
    let weakened = replay(
        &RULES.replace("propagate(e::callContext, e::mayEffect),", ""),
        "explain",
    );
    assert!(weakened.is_subset(&expected) && weakened.len() < expected.len());
}

#[test]
fn projected_query_columns_follow_aliases_and_callbacks_without_guessing() {
    let g = Graph::new(
        r#"
...std::rdf::prelude.
{ map, groupByKey, indexByKey, rowRecords } = std::collections.
{ Rows } = std::types.
{ triples } = std::rdf.
:: = <urn:test:>.
source = graph { ada department ops. bo department design. }.
staff = pattern(?person, ?team) { ?person department ?team. }.
alias = staff.
observed = match(snapshot(source), alias).
pub rows = rowRecords(observed).
pub members = map(r => r::fields, rows).
pub teams = map(m => m::team, members).
pub labels = [r::fields::person for r in rows if r::witnesses > 0].
pub byTeam = groupByKey(members, "team").
pub grouped = map(group => count(group::items), byTeam).
pub indexed = indexByKey(members, "person").
pub missing = map(r => r::fields::absent, rows).
pub missingKey = groupByKey(members, "other").
pub opaque(r: Rows) = rowRecords(r).
pub forwarded(r) = opaque(r).
pub knownRows = forwarded(observed).
pub people(r) = map(item => item::fields::person, rowRecords(r)).
pub pass = people(observed).
pub other = match(snapshot(source), pattern(?dept) { ada department ?dept. }).
pub fail = people(other).
pub newKeys = forwarded(other).
pub wrongRows = people("wrong").
pub facts = triples(source).
"#,
    );
    g.check(
        "rows",
        "List((fields: (person: Term, team: Term), witnesses: Int))",
    );
    g.check("members", "List((person: Term, team: Term))");
    g.check("teams", "List(Term)");
    g.check("labels", "List(Term)");
    g.check(
        "byTeam",
        "List((items: List((person: Term, team: Term)), key: Term))",
    );
    g.check(
        "indexed",
        "List((key: Term, value: (person: Term, team: Term)))",
    );
    g.check("grouped", "List(Int)");
    g.check(
        "facts",
        "List((object: Term, predicate: IRI, subject: Term))",
    );
    for name in ["opaque", "forwarded"] {
        g.check(name, "(Rows) -> List((fields: Columns(r), witnesses: Int))");
    }
    g.check(
        "knownRows",
        "List((fields: (person: Term, team: Term), witnesses: Int))",
    );
    g.check("newKeys", "List((fields: (dept: Term), witnesses: Int))");
    g.check("people", "(Rows) -> List(Term)");
    g.check("pass", "List(Term)");
    assert!(!g.objects(g.binding("people"), "deferredCheck").is_empty());
    for name in ["missing", "missingKey", "fail", "wrongRows"] {
        g.unknown(name);
    }
    let row_call = g.one(g.decl("rows"), "body");
    assert_eq!(g.objects(row_call, "outputColumn").len(), 2);
}

#[test]
fn derivative_results_retain_the_parameter_tree_and_validate_seeds() {
    let g = Graph::new(
        r#"
...std::tensor::prelude.
{ gradient, jvp, vjp, hvp, valueAndGrad } = std::diff.
{ square } = std::math.
p = (layer: (w: Float64[1, 2]), bias: Float64[3, 4]).
d = (bias: Float64[5, 6], layer: (w: Float64[7, 8])).
loss(a) = sum(square(a::layer::w)) + sum(square(a::bias)).
mul(a) = a::layer::w * a::bias.
pub pair = valueAndGrad(loss, p).
pub amount = pair[0].
pub weights = pair[1]::layer::w.
pub grad = gradient(loss, p).
pub forward = jvp(mul, p, d).
pub back = vjp(mul, p, Float64[1, 2]).
pub action = hvp(loss, p, d).
pub wrongSeed = vjp(mul, p, Float64[1]).
pub wrongOutput = gradient(mul, p).
pub unknownIndex(i) = pair[i].
pub valueAt = unknownIndex(0).
pub treeAt = unknownIndex(1).
pub badAt = unknownIndex(2).
pub badKey(i:String) = pair[i].
pub wrongIndex = pair[2].
"#,
    );
    let tree = "(bias: DenseTensor(Float64), layer: (w: DenseTensor(Float64)))";
    g.check("pair", &format!("List[Float, {tree}]"));
    g.check("amount", "Float");
    for name in ["grad", "back", "action"] {
        g.check(name, tree);
    }
    g.shape("forward", &[2]);
    g.shape("weights", &[2]);
    g.check(
        "unknownIndex",
        &format!("(Int) -> Index(List[Float, {tree}], i)"),
    );
    g.check("valueAt", "Float");
    g.check("treeAt", tree);
    for name in ["wrongSeed", "wrongOutput", "wrongIndex", "badAt", "badKey"] {
        g.unknown(name);
    }
}

#[test]
fn generic_reshape_shares_a_dtype_and_list_slots_retain_distinct_ranks() {
    let g = Graph::new(
        r#"
...std::tensor::prelude.
pub split(x,h) = reshape(x,[h,2]).
pub concrete = split(Float32[1,2,3,4],2).
pub integral = split(tensor("Int64", [1,2]),1).
pub bad = split(Float32[1,2,3],2).
pub invalid = split("text",2).
pub weights = [Float32[[1,2],[3,4]], Float32[0,0]].
pub matrix = weights[0].
pub bias = weights[1].
pub counted = reshape(matrix,[shapeOf(matrix)[0],2]).
pub adjusted = matrix + bias.
"#,
    );
    g.check("split", "(DenseTensor(T0), Int) -> DenseTensor(T0)");
    let split = g.dimensions("split", "Symbolic");
    assert_eq!(g.objects(split[0], "sizeParameter").len(), 1);
    g.check("integral", "DenseTensor(Int64)");
    g.check("concrete", "DenseTensor(Float32)");
    g.shape("concrete", &[2, 2]);
    g.shape("bias", &[2]);
    for name in ["matrix", "adjusted", "counted"] {
        g.shape(name, &[2, 2]);
    }
    let ty = g.one(g.binding("weights"), "scheme");
    assert_eq!(g.objects(ty, "indexedSlot").len(), 2);
    g.unknown("bad");
    g.unknown("invalid");
}

#[test]
fn conditional_dispatch_is_local_to_the_supplied_flag_and_keeps_strict_arguments() {
    let g = Graph::new(
        r#"
...std::rdf::prelude.
pub keep(x)=x.
pub reader(x)=load("private").
pub choose(flag: Bool, x)=if(flag, reader, keep)(x).
pub forward(flag: Bool, x)=choose(flag,x).
pub guarded(flag: Bool, x)=if(flag, reader(x), keep(x)).
pub plain=choose(false,4).
pub forwarded=forward(false,4).
pub viaFlag=choose(true,4).
pub lazy=guarded(false,4).
pub forced=guarded(true,4).
pub strict=guarded(false,load("arg")).
pub unknown(flag: Bool)=guarded(flag,4).
"#,
    );
    for name in ["plain", "forwarded", "lazy"] {
        g.effects(name, "NoKnownEffect");
    }
    for name in ["viaFlag", "forced", "strict", "unknown", "guarded"] {
        g.effects(name, "Possible");
    }
    let context = g.one(g.one(g.decl("lazy"), "body"), "callContext");
    let chosen = g.one(context, "selectedBranch");
    assert_eq!(g.objects(chosen, "whenFalse").len(), 1);
    let host = g.one(g.decl("reader"), "body");
    assert_ne!(g.one(g.decl("strict"), "mayEffect"), host);
    assert_eq!(g.one(g.decl("forced"), "mayEffect"), host);
}

#[test]
fn unresolved_recursive_contexts_do_not_claim_purity() {
    let g = Graph::new(
        r#"
...std::rdf::prelude.
pub loop(f,x)=loop(f,f(x)).
pub clean(x)=x.
pub file(x)=load("input").
pub open(f)=loop(f,4).
pub cycle=loop(clean,4).
pub triggered=loop(file,4).
"#,
    );
    for name in ["open", "cycle", "triggered"] {
        assert!(
            !g.objects(g.decl(name), "unknownEffectAt").is_empty(),
            "{name}"
        );
    }
    assert!(!g.objects(g.decl("triggered"), "mayEffect").is_empty());
}

#[test]
fn method_contracts_require_the_exact_factory_and_a_resolved_receiver() {
    let g = Graph::new(
        r#"
...std::rdf::prelude.
{ linearAlgebra } = std::tensor.
{ vec } = std::math.
math=linearAlgebra(Float32).
pub magnitude = math::norm(vec([3,4])).
pub calculate(m, x, y) = m::add(x, y).
pub known = calculate(math, 2, 3).
pub read(x,y) = load("file").
pub other = calculate((add: read),2,3).
pub open(m) = calculate(m, 1, 2).
"#,
    );
    for name in ["magnitude", "known"] {
        g.effects(name, "NoKnownEffect");
        g.check(name, "Float");
    }
    g.effects("other", "Possible");
    assert!(!g.objects(g.decl("open"), "unknownEffectAt").is_empty());
    assert!(
        g.0.iter().any(|t| t.predicate == e("contextTarget")
            && t.object == Term::NamedNode(e("native:LinearAdd")))
    );
}

#[test]
fn export_lookup_forces_only_matching_values_in_merged_namespaces() {
    let g = Graph::new(
        r#"
...std::rdf::prelude.
{ candidates, mergeExports, moduleOf } = std::prelude.
first = {
    pub name = "safe".
    pub data = load("hidden").
    pub fetch(x) = load(x).
}.
second = moduleOf("name", "same").
all = mergeExports([first, second]).
pub safe = candidates(all, "name").
pub latent = candidates(first, "fetch").
pub forced = candidates(all, "data").
pub dynamic(key) = candidates(all,key).
pub via = dynamic("data").
pub clean = dynamic("name").
"#,
    );
    for name in ["safe", "latent", "clean"] {
        g.effects(name, "NoKnownEffect");
    }
    for name in ["forced", "via"] {
        g.effects(name, "Possible");
    }
    g.effects("dynamic", "Unknown");
    assert_eq!(
        g.one(g.decl("forced"), "mayEffect"),
        g.one(g.decl("data"), "body")
    );
}

#[test]
fn external_inputs_keep_key_provenance_separate_from_lexical_shadows() {
    let g = Graph::new(
        r#"
pub extent = config::("head_dim").
pub width = extent * 2.
pub table = weights::("embed.weight").
pub selectWeight(key) = weights::(key).
pub local(config) = config::("head_dim").
pub actual = local((head_dim: 4, extra: true)).
pub inner = {
    weights=(x: "here").
    weights::x
}.
"#,
    );
    for name in ["extent", "width", "table", "selectWeight"] {
        g.unknown(name);
    }
    g.check("actual", "Int");
    g.check("inner", "String");
    let config = g.one(g.binding("extent"), "dependsOnInput");
    assert_eq!(g.one(g.binding("width"), "dependsOnInput"), config);
    let weights = g.one(g.binding("table"), "dependsOnInput");
    assert_ne!(config, weights);
    for (input, field) in [(config, "head_dim"), (weights, "embed.weight")] {
        assert!(
            matches!(g.objects(g.one(input,"requiredKey"),"fieldName").as_slice(),[Term::Literal(v)] if v.value()==field)
        );
    }
    assert_eq!(g.one(g.binding("selectWeight"), "dependsOnInput"), weights);
    for name in ["local", "actual", "inner"] {
        assert!(g.objects(g.binding(name), "dependsOnInput").is_empty());
    }
}

#[test]
fn symbolic_relations_have_proofs_or_explicit_obligations() {
    let g = Graph::new(
        r#"
...std::tensor::prelude.
pub flat(n: Int,m: Int,v: Float32[n,m]) = reshape(v,[m*n]).
pub wrong(n: Int,m: Int,v: Float32[n,m]) = reshape(v,[m*n+1]).
pub needs(n: Int,m: Int,v: Float32[n]): Float32[m] = v.
pub works = needs(2,2,Float32[3,4]).
pub fails = needs(2,3,Float32[3,4]).
pub prev(n: Int,v: Float32[n]) = v[n-1].
pub past(n: Int,v: Float32[n]) = v[n].
pub minus = Float32[1,2][-1].
pub negative = reshape(Float32[1],[-1]).
pub word = reshape(Float32[1],["bad"]).
pub grow(x,n) = reshape(x,[n+1]).
pub larger = grow(Float32[1,2],1).
pub notInt = grow(Float32[1,2],"no").
pub cut(n: Int,v: Float32[n]) = slice(v,1,n).
pub reversed(n: Int,v: Float32[n]) = slice(v,n,n-1).
pub impossibleAxis = transpose(Float32[[1]],"x",1).
pub badRoute = gather(Float32[1,2],["bad"]).
pub keyed: Float32[["x","y"]] = [1,2].
pub other: Float32[["y","x"]] = [3,4].
pub keyedProduct = keyed @ other.
pub mixed = keyed @ Float32[1,2].
"#,
    );
    let relation = |name: &str, kind: &str, status: &str| {
        assert_eq!(
            g.one(g.binding(name), "typeStatus"),
            &e("Inferred"),
            "{name}: {:?}",
            g.text(name, "typeReason")
        );
        let Some(node) = g
            .objects(g.binding(name), "sizeConstraint")
            .into_iter()
            .find_map(|t| match t {
                Term::NamedNode(node)
                    if g.one(node, "relation") == &e(kind)
                        && g.one(node, "constraintStatus") == &e(status) =>
                {
                    Some(node)
                }
                _ => None,
            })
        else {
            panic!("missing {kind} {status} on {name}")
        };
        for side in ["leftShape", "rightShape"] {
            let shape = g.one(node, side);
            assert_eq!(
                g.number(shape, "rank"),
                Some(g.objects(shape, "dimension").len())
            );
        }
    };
    relation("flat", "EqualCellCount", "Resolved");
    relation("prev", "IndexInBounds", "Resolved");
    relation("prev", "AtMost", "Unknown");
    relation("needs", "EqualDimensions", "Unknown");
    relation("cut", "AtMost", "Unknown");
    relation("keyedProduct", "CompatibleKeys", "Unknown");
    g.shape("works", &[2]);
    g.shape("larger", &[2]);
    g.check("grow", "(DenseTensor(T0), Int) -> DenseTensor(T0)");
    for bad in [
        "wrong",
        "fails",
        "past",
        "minus",
        "negative",
        "word",
        "notInt",
        "reversed",
        "impossibleAxis",
        "badRoute",
        "mixed",
    ] {
        g.unknown(bad);
    }
}

#[test]
fn specializing_local_queries_preserves_source_effects_and_open_queries() {
    let g = Graph::new(
        r#"
...std::rdf::prelude.
p = pattern(?v) { <urn:a> <urn:b> ?v. }.
pub ask(srcValue) = match(srcValue,p).
pub local = ask(snapshot(graph {})).
pub loaded = ask(snapshot(load("unused"))).
pub remote = ask(<https://example.invalid/test>).
"#,
    );
    g.effects("ask", "OpenSet");
    g.effects("local", "NoKnownEffect");
    g.effects("loaded", "Possible");
    let operations = |name: &str| {
        g.objects(g.decl(name), "mayEffect")
            .into_iter()
            .flat_map(|t| match t {
                Term::NamedNode(id) => g.objects(id, "operation"),
                _ => vec![],
            })
            .filter_map(|v| match v {
                Term::Literal(l) => Some(l.value()),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(operations("loaded"), vec!["load"]);
    g.effects("remote", "Possible");
    assert_eq!(operations("remote"), vec!["remoteMatch"]);
}

#[test]
fn finite_choices_are_instantiated_per_draw_and_shared_within_it() {
    let g = Graph::new(
        r#"
{ uniform } = std::random.
{ expectation } = std::nn.
{ gradient } = std::diff.
same(x) = x.
flip(x) = 1 - x.
twice(f)(x) = f(f(x)).
a = uniform([same, flip]).
first(d) = expectation(d, f => f(0)).
pub once = first(a).
pub shared = expectation(a, f => gradient(twice(f))(0)).
pub fresh = expectation(a, f => expectation(a, g => gradient(x => f(g(x)))(0))).
pub rows = uniform([(n: 1), (n: 2, extra: "keep")]).
pub avg = expectation(rows, r => r::n).
pub empty = expectation(uniform([]), x => x).
pub missing = expectation(uniform([(n: 1), (m: 2)]),r => r::n).
pub nonnumeric = expectation(uniform(["abc"]),x => x).
"#,
    );
    for name in ["empty", "missing", "nonnumeric", "first"] {
        g.unknown(name);
    }
    g.check("avg", "Rational");
    g.check("once", "Rational");
    for (name, n, children) in [("shared", 2, 0), ("fresh", 6, 4)] {
        g.check(name, "Float");
        let cases = g.objects(g.binding(name), "drawCase");
        assert_eq!(cases.len(), n);
        let mut nested = 0;
        for case in &cases {
            let Term::NamedNode(id) = case else {
                panic!("missing case node")
            };
            if !g.objects(id, "parentDraw").is_empty() {
                assert!(cases.contains(&&Term::NamedNode(g.one(id, "parentDraw").clone())));
                nested += 1;
            }
            for pred in [
                "expectationSite",
                "drawSource",
                "drawType",
                "callbackResult",
            ] {
                g.one(id, pred);
            }
        }
        assert_eq!(nested, children);
    }
}

#[test]
fn staged_differentiation_and_jacobian_blocks_follow_runtime_order() {
    use ebo_runtime::program::{Engine, Value};
    let body = r#"
...std::tensor::prelude.
{ gradient, hessian, jacobian } = std::diff.
{ square } = std::math.
{ map } = std::collections.
p = Float64[1, 2].
loss(x) = sum(square(x)).
h = hessian(loss).
scale(x) = Float64[1,2,3] * x[0].
pub jac = jacobian(scale)(p).
pub hess = h(p).
pub grad = gradient(loss)(p).
pub mapped = map(gradient(x => x*x), [1.0,2.0]).
pub nested = jacobian(r => (score: r::x[0], values: r::x), (x:p)).
pub block = nested::values::x.
pub vector = nested::score::x.
"#;
    let g = Graph::new(body);
    g.check("mapped", "List(Float)");
    let p = Program::link(
        Source::new("verified", format!("...std::prelude.\n{body}")),
        |_, _| panic!("unexpected import"),
    )
    .unwrap();
    let mut deny = |_: &str, _: &str| panic!("unexpected read");
    let mut engine = Engine::new(&p, &mut deny);
    for name in ["jac", "hess", "grad", "block", "vector"] {
        let value = engine
            .run_checked(Some(name))
            .unwrap()
            .values
            .pop()
            .unwrap()
            .1;
        let Value::Dense(t) = value else {
            panic!("expected tensor")
        };
        g.check(name, &format!("DenseTensor({})", t.dtype()));
        g.shape(name, t.shape());
    }
    let invalid = Graph::new(
        r#"
...std::tensor::prelude.
{ gradient, hvp, hessian, jvp } = std::diff.
{ square } = std::math.
p=Float64[1,2].
pub wrongCurve=hessian(x=>x)(p).
pub wrongGrad=gradient(x=>x)(p).
pub wrongSeed=hvp(x=>sum(square(x)),p,Float64[1]).
pub wrongSlot=jvp(x=>x,[Float64[1],Float64[1,2]],[Float64[1],Float64[1,2,3]]).
"#,
    );
    for name in ["wrongCurve", "wrongGrad", "wrongSeed", "wrongSlot"] {
        invalid.unknown(name);
    }
}

#[test]
fn graph_projections_require_feature_contracts_and_preserve_pending_cells() {
    let g = Graph::new(
        r#"
...std::rdf::prelude.
...std::tensor::prelude.
:: = <urn:demo:>.
bo { age 32; salary 10 }.
cy age 30.
people = subjects(self,[::bo,::cy]).
pub projected = people::{age, salary}.
pub typed: Float32[_,_] = people::{age,salary}.
pub optional: Float32?[people,[::age,::salary]] = projected.
pub mask = present(optional).
pub filled = fill(optional,0).
pub ready = completeRows(optional).
pub evidence = cellEvidence(typed,::bo,::age).
pub status = evidence::status.
pub wrong: Float32[people,[::age]]=people::{age,salary}.
pub wrongRank: Float32[people]=projected.
pub wrongIncidence: Float32[people,people]=edge(::age).
pub chosen: Bool[people,people]=edge(::age).
"#,
    );
    g.check("projected", "Path");
    g.check("typed", "DenseTensor(Float32)");
    g.check("optional", "FeatureCells(Float32)");
    g.check("ready", "DenseTensor(Float32)");
    g.check("chosen", "DenseTensor(Bool)");
    g.check("status", "String");
    for name in ["typed", "optional", "ready"] {
        let dims = g.dimensions(name, "Partial");
        assert_eq!(g.number(dims[1], "size"), Some(2));
        assert_eq!(g.objects(dims[1], "axisSource").len(), 1);
    }
    for (name, dtype) in [("mask", "Bool"), ("filled", "Float32")] {
        g.check(
            name,
            &format!("IfSettled(DenseTensor({dtype}), FeatureCells({dtype}))"),
        );
        let ty = g.one(g.binding(name), "scheme");
        for pred in ["settledType", "pendingType"] {
            g.one(g.one(ty, pred), "typeShape");
        }
    }
    for name in ["wrong", "wrongRank", "wrongIncidence"] {
        g.unknown(name);
    }
}

#[test]
fn later_argument_groups_specialize_earlier_receivers_and_guards() {
    let g = Graph::new(
        r#"
pub read(r)(key) = r::(key).
pub decide(v)(flag: Bool) = if(flag, v, "no").
pub apply(f)(r)(name) = f(r::(name)).
pub twice(x) = x+x.
pub chosen = read((x:1,y:"s"))("y").
pub named = read((x:1,y:"s"))(key:"x").
pub absent = read((x:1,y:"s"))("z").
pub on = decide(7)(true).
pub off = decide(7)(false).
pub result = apply(twice)((x:4, y:true))("x").
pub invalid = apply(twice)((x:4,y:true))("y").
pub typed(T:Type)(a:T)(b:T) = (left: a, right: b).
pub pair = typed(Int)(1)(b:2).
pub conflict = typed(Int)(1)("x").
"#,
    );
    for name in ["chosen", "off"] {
        g.check(name, "String");
    }
    for name in ["named", "on", "result"] {
        g.check(name, "Int");
    }
    g.check("pair", "(left: Int, right: Int)");
    for name in ["absent", "invalid", "conflict"] {
        g.unknown(name);
    }
}

#[test]
fn rdf_class_calls_use_proposal_policy_and_respect_lexical_shadowing() {
    let g = Graph::new(
        r#"
...std::rdf::prelude.
:: = <urn:example:>.
shape Employee = shape { name: String }.
bo: Employee { name "Bo" }.
pub refName = name.
pub proposal = Employee(id: ::ada, name: "Ada").
pub explicit = ::Employee(id: ::ada, name: "Ada").
pub bad = Employee(id: 1).
pub plain(Employee, x) = Employee(x).
pub keep(x) = x.
pub local = plain(keep, "value").
pub select(name) = name.
pub shadow = select(false).
"#,
    );
    g.check("refName", "IRI");
    g.check("local", "String");
    g.check("shadow", "Bool");
    g.effects("plain", "Unknown");
    g.effects("local", "NoKnownEffect");
    for name in ["proposal", "explicit"] {
        g.check(name, "Graph");
        g.effects(name, "Possible");
        let call = g.one(g.decl(name), "mayEffect");
        assert_eq!(
            g.one(call, "proposalClass").as_str(),
            "urn:example:Employee"
        );
        assert_eq!(g.one(call, "targetStatus"), &e("Resolved"));
        assert_eq!(g.one(call, "possibleTarget"), &e("native:propose"));
    }
    g.unknown("bad");
}

#[test]
fn spread_arguments_and_record_extensions_preserve_callback_origins() {
    let g = Graph::new(
        r#"
...std::rdf::prelude.
keep(x)=x.
read(x)=load(x).
pub invoke(f,x) = f(x).
pub selectFn(handlers,x) = handlers::apply(x).
pub named = invoke(...(f:keep,x:"input")).
pub positional = invoke(...(read,"input")).
pub via = (apply: read, name:"open").
pub open = selectFn((...via,extra: true),"input").
pub safe = selectFn((tag:1,...(apply:keep)),"text").
pub conflict = selectFn((...via,apply: keep),"text").
pub dynamic(other) = invoke(...other).
"#,
    );
    g.check("named", "String");
    g.check("positional", "Graph");
    g.check("open", "Graph");
    g.check("safe", "String");
    g.unknown("conflict");
    for id in ["named", "safe"] {
        g.effects(id, "NoKnownEffect");
    }
    for id in ["positional", "open"] {
        g.effects(id, "Possible");
    }
    g.effects("dynamic", "Unknown");
}

#[test]
fn multiple_open_rows_remain_disjoint_from_each_other_and_from_named_fields() {
    let g = Graph::new(
        r#"
pub combine(a,b)=(...a, ...b, marked:true).
pub three(a,b,c)=(...a, ...b, ...c, marked:true).
pub good=combine((x:1),(y:"s")).
pub several=three((x:1),(y:"s"),(z:5)).
pub duplicate=combine((x:1),(x:2)).
pub left=combine((marked:1),(y:"s")).
pub right=combine((x:1),(marked:"s")).
pub repeat(r)=(...r, ...r, more:1).
pub collision(a, b)={ x=(...a, ...b, marked:true). (x,a::tag,b::tag) }.
pub invalid=combine(1, (x:3)).
"#,
    );
    g.check("combine", "(R0, R1) -> (marked: Bool, ...RowUnion(R0, R1))");
    g.check("good", "(marked: Bool, x: Int, y: String)");
    g.check("several", "(marked: Bool, x: Int, y: String, z: Int)");
    for name in [
        "duplicate",
        "left",
        "right",
        "repeat",
        "collision",
        "invalid",
    ] {
        g.unknown(name);
    }
    let scheme = g.one(g.binding("three"), "scheme");
    let tail = g.one(g.one(scheme, "resultType"), "rowTail");
    let pair = g.one(tail, "leftRow");
    for row in [
        g.one(pair, "leftRow"),
        g.one(pair, "rightRow"),
        g.one(tail, "rightRow"),
    ] {
        assert!(
            matches!(g.objects(row,"lacksField").as_slice(),[Term::Literal(k)] if k.value()=="marked")
        );
    }
}

#[test]
fn each_use_of_a_known_callback_gets_its_own_arguments_and_result() {
    let g = Graph::new(
        r#"
pub pick(r, k) = r::(k).
pub visit(f, r) = (f(r,"x"),f(k:"label",r:r)).
pub row = (x: 17, label: "name", other: true).
pub known = visit(pick, row).
pub absent = visit(pick, (x:17,other:0)).
pub test(f) = (f(true),f(false)).
pub decide(flag:Bool)=if(flag, 12, "twelve").
pub branch = test(decide).
pub captured(x) = test(flag=>if(flag,x,"no")).
pub result = captured(4).
pub identity(x) = x.
pub distinct(f) = (f(1), f("two")).
pub pair = distinct(identity).
pub takesInt(i:Int)=i.
pub bad = distinct(takesInt).
pub escapes(f) = (f(true), f).
pub escaped = escapes(identity).
"#,
    );
    for name in ["known", "branch", "result", "pair"] {
        g.check(name, "Tuple(Int, String)");
    }
    for name in ["absent", "bad"] {
        g.unknown(name);
    }
    g.check("escaped", "Tuple(Bool, (Bool) -> Bool)");
    let mut signatures = 0;
    for t in &g.0 {
        if t.predicate == e("callSignature") {
            let Term::NamedNode(instance) = &t.object else {
                panic!()
            };
            g.one(instance, "instantiatedAt");
            g.one(instance, "resultType");
            signatures += 1;
        }
    }
    assert!(signatures >= 6, "only {signatures} instances");
}

#[test]
fn finite_maps_preserve_guard_key_and_size_witnesses_by_position() {
    let g = Graph::new(
        r#"
...std::tensor::prelude.
{ map } = std::collections.
choose(flag:Bool) = if(flag,1,"two").
pub row = (x: 17, label:"abc").
pub v = Float32[1,2,3,4].
pub reshaped(n:Int)=reshape(v,[n,4/n]).
pub values = [true, false].
pub visit(f,xs) = map(f,xs).
pub xs = map(choose,values).
pub forwarded = visit(choose, values).
pub ys = map(k=>row::(k), ["x","label"]).
pub bad = map(k=>row::(k), ["x","absent"]).
pub zs = map(reshaped,[1,2,4]).
pub invalid = map(reshaped,[1,3]).
pub left = xs[0].
pub right = ys[1].
pub first = zs[0].
pub second = zs[1].
pub third = zs[2].
pub missing = zs[3].
"#,
    );
    for name in ["xs", "ys", "forwarded"] {
        g.check(name, "List[Int, String]");
    }
    g.check("left", "Int");
    g.check("right", "String");
    g.shape("first", &[1, 4]);
    g.shape("second", &[2, 2]);
    g.shape("third", &[4, 1]);
    for name in ["missing", "bad", "invalid"] {
        g.unknown(name);
    }
}

#[test]
fn matrix_adapters_and_batched_callbacks_check_runtime_dimensions() {
    let g = Graph::new(
        r#"
...std::tensor::prelude.
{ random } = std::random.
{ batchMean, gradient } = std::diff.
{ mean, square } = std::math.
{ quantize, quantizedWeight, dequantize, freeze, linear, loraInit, lora, mergeLora } = std::nn.
pub w=Float64[[1,2,3],[4,5,6]].
pub packed=freeze(quantize(w,"Int4")).
pub restored=dequantize(packed).
pub projected=linear(Float64[[2,3,4]],packed).
pub selected=gather(packed,[1,0,1]).
pub initialize(rank:Int) = loraInit(packed,rank:rank,rng:random(29)).
pub factors=initialize(2).
pub a=factors[0].
pub b=factors[1].
pub c=lora(Float64[[2,3,4]],packed,a,b,1).
pub merged=mergeLora(packed,a,b,1).
pub words=tensor("UInt32",[[1,2,3,4]]).
pub scales=tensor("BFloat16",[[-0.5]]).
pub affine=quantizedWeight(words,scales,offsets:scales,groupSize:32).
pub dense=dequantize(affine).
pub pick=gather(affine,[0,0]).
pub rows = (x: Float64[1,2,3,4,5],y: Float64[1,2,3,4,5]).
pub loss(p,d)=mean(square(p::w * d::x + p::bias - d::y)) / 2.
pub objective(p)=batchMean(loss,p,rows,chunkSize:2).
pub start=(w:1,bias:2).
pub evaluated=objective(start).
pub g=gradient(objective,start).
pub badRank=initialize(3).
pub zero=initialize(0).
pub storage=quantizedWeight(words,scales,offsets:scales,groupSize:64).
pub badGroup=quantizedWeight(words,scales,offsets:scales,groupSize:16).
pub wrongAdapter=lora(Float64[[2,3,4]],packed,b,a,1).
pub wrongRow=gather(packed,[0,2]).
pub wrongAxis=gather(packed,[0],1).
pub uneven=batchMean(loss,start,(x:Float64[1,2],y:Float64[1,2,3]),chunkSize:2).
pub invalid=batchMean(loss,start,rows,chunkSize:0).
pub requireTwo(p, d)=mean(reshape(d::x,[2])).
pub short=batchMean(requireTwo,start,rows,chunkSize:2).
pub nonscalar(p, d)=d::x.
pub incorrect=batchMean(nonscalar,start,rows,chunkSize:2).
"#,
    );
    g.check("packed", "Quantized");
    g.check("factors", "List(DenseTensor(Float64))");
    g.check("evaluated", "Float");
    g.check("g", "(bias: Float, w: Float)");
    let weight = g.one(g.binding("packed"), "scheme");
    let compute = g.one(weight, "computeType");
    g.one(compute, "typeShape");
    for (name, shape) in [
        ("restored", [2, 3]),
        ("projected", [1, 2]),
        ("selected", [3, 3]),
        ("a", [3, 2]),
        ("b", [2, 2]),
        ("c", [1, 2]),
        ("merged", [2, 3]),
        ("dense", [1, 32]),
        ("pick", [2, 32]),
    ] {
        g.shape(name, &shape);
    }
    for name in [
        "badRank",
        "zero",
        "storage",
        "badGroup",
        "wrongAdapter",
        "wrongRow",
        "wrongAxis",
        "uneven",
        "invalid",
        "short",
        "incorrect",
    ] {
        g.unknown(name);
    }
}

#[test]
fn optimizer_state_preserves_parameter_fields_and_axes_across_iterations() {
    let g = Graph::new(
        r#"
...std::tensor::prelude.
{ iterate } = std::collections.
{ adamw, restoreTraining, trainingCheckpoint } = std::nn.
pub start = (w:Float64[[1,2]],bias:Float64[1]).
pub initial = adamw(start,rate:0.1).
pub step(s,i) = adamw(s, s::params).
pub trained = iterate(initial,2,step).
pub restored = restoreTraining(initial,trainingCheckpoint(trained)).
pub weightsOfState = restored::params::w.
pub moment = trained::first::bias.
pub index = restored::step.
pub bad = adamw(initial,(w:Float64[[1,2,3]],bias:Float64[1])).
pub wrong = adamw((wrong:1), rate:0.5).
pub missing = trained::params::unseen.
pub unknown(p) = adamw(p,rate:0.1).
"#,
    );
    g.check("trained", "Optimizer");
    g.check("index", "Int");
    let tree = g.one(g.one(g.binding("trained"), "scheme"), "parameterTree");
    assert_eq!(g.objects(tree, "typeSlot").len(), 2);
    g.shape("weightsOfState", &[1, 2]);
    g.shape("moment", &[1]);
    for name in ["bad", "wrong", "missing", "unknown"] {
        g.unknown(name);
    }
}

#[test]
fn typed_path_observations_distinguish_a_known_range_from_settlement() {
    let g = Graph::new(
        r#"
...std::rdf::prelude.
{ count } = std::collections.
:: = <urn:people:>.
pub Details = shape { label: String; rank: Int?; live: Bool }.
pub Person = shape { employer: Details?; friends: Cardinality(Details,0,3); website: IRI }.
pub schemaOfPerson = Person.
pub ctx = graph { ada employer acme. acme label "Acme". }.
pub who = view(schemaOfPerson, ctx[::ada]).
pub nameOf = unique(who::employer::label).
pub owner = unique(who::website).
pub live = unique(who::friends::live).
pub number = count(who::friends).
pub atLeast = exists(who::employer).
pub rank = otherwise(who::employer::rank,0).
pub unknown = unique(who::employer::missing).
pub bad = unique((label: "a")).
pub invalid = otherwise(who::employer::rank,"0").
pub selectName(v) = unique(v::label).
pub selectVia = selectName(who::employer).
pub badVia = selectName((label: "wrong")).
pub untyped = unique(ctx[::ada]).
"#,
    );
    for (name, dtype) in [
        ("nameOf", "String"),
        ("rank", "Int"),
        ("owner", "IRI"),
        ("live", "Bool"),
        ("selectVia", "String"),
    ] {
        g.check(name, &format!("IfSettled({dtype}, Path({dtype}))"));
        let ty = g.one(g.binding(name), "scheme");
        let pending = g.one(ty, "pendingType");
        assert_eq!(g.one(ty, "settledType"), g.one(pending, "endpointType"));
    }
    g.check(
        "selectName",
        "((label: Path(T0), ...R1)) -> IfSettled(T0, Path(T0))",
    );
    g.check("number", "IfSettled(Int, Path)");
    g.check("atLeast", "IfSettled(Bool, Path)");
    for name in ["unknown", "bad", "invalid", "badVia", "untyped"] {
        g.unknown(name);
    }
}

#[test]
fn lexical_callback_effects_require_every_candidate_to_be_covered() {
    let g = Graph::new(
        r#"
...std::rdf::prelude.
{ map } = std::collections.
{ uniform } = std::random.
{ expectation } = std::nn.
{ gradient } = std::diff.
pub same(x)=x.
pub flip(x)=1-x.
pub twice(f)(x)=f(f(x)).
pub known=expectation(uniform([same,flip]), f=>gradient(twice(f))(0)).
pub p = pattern(?v) { <urn:a> <urn:b> ?v. }.
pub local = map(g=>match(g,p),[snapshot(graph {}),graph {}]).
pub mixed = map(g=>match(g,p),[snapshot(graph {}),<https://example.invalid/>]).
pub missing(inputs) = map(g=>match(g,p),inputs).
"#,
    );
    g.effects("twice", "Unknown");
    g.effects("known", "NoKnownEffect");
    g.effects("local", "NoKnownEffect");
    g.effects("mixed", "Possible");
    g.effects("missing", "OpenSet");
    let mut summaries = vec![];
    let mut applications = vec![];
    for t in &g.0 {
        let (NamedOrBlankNode::NamedNode(site), Term::NamedNode(head)) = (&t.subject, &t.object)
        else {
            continue;
        };
        if t.predicate != e("callee") {
            continue;
        }
        if g.objects(site, "possibleTarget")
            .iter()
            .any(|target| matches!(target,Term::NamedNode(n) if n.as_str().ends_with("#match")))
        {
            summaries.push(g.one(site, "effectStatus").clone());
        }
        if g.objects(head, "possibleTarget")
            .iter()
            .any(|target| matches!(target,Term::NamedNode(n) if n.as_str().ends_with("#gradient")))
        {
            applications.push(site);
        }
    }
    summaries.sort();
    let mut expected = [e("Possible"), e("OpenSet"), e("NoKnownEffect")];
    expected.sort();
    assert_eq!(summaries, expected);
    assert_eq!(applications.len(), 1);
    let inner = applications[0];
    assert_eq!(g.one(inner, "effectStatus"), &e("NoKnownEffect"));
    assert_eq!(g.objects(inner, "callContext").len(), 2);
}

#[test]
fn member_and_index_families_specialize_with_their_own_binders() {
    let g = Graph::new(
        r#"
pub get(r, key) = r::(key).
pub second(xs) = xs[1].
pub atIndex(xs, i) = xs[i].
pub through(r, field) = get(r, field).
pub knowKey(r) = get(r, "name").
pub pair = (3, "three").
pub record = (name:"Ada", age:40).
pub projectField(k:String) = get(record, k).
pub member = through(record,"age").
pub name = projectField("name").
pub wrong = get(record,"absent").
pub invalid = second((42,true))[0].
pub out = atIndex(pair, 2).
pub firstEntry = atIndex(pair, 0).
pub secondEntry = atIndex(pair, 1).
pub invalidKey(r, i:Int) = r::(i).
pub bogus(k:String) = get(7,k).
"#,
    );
    g.check("get", "(T0, T1) -> Member(T0, key)");
    g.check("through", "(T0, T1) -> Member(T0, field)");
    g.check("knowKey", "((name: T0, ...R1)) -> T0");
    g.check(
        "projectField",
        "(String) -> Member((age: Int, name: String), k)",
    );
    g.check("second", "(T0) -> Index(T0, 1)");
    g.check("atIndex", "(T0, T1) -> Index(T0, i)");
    for name in ["member", "firstEntry"] {
        g.check(name, "Int");
    }
    for name in ["name", "secondEntry"] {
        g.check(name, "String");
    }
    for name in ["wrong", "invalid", "out", "invalidKey", "bogus"] {
        g.unknown(name);
    }
    let ty = |name| g.one(g.one(g.binding(name), "scheme"), "resultType");
    assert_ne!(
        g.one(ty("get"), "selectorParameter"),
        g.one(ty("through"), "selectorParameter")
    );
    for name in ["get", "atIndex"] {
        let receiver = g.one(ty(name), "receiverType");
        let selector = g.one(ty(name), "selectorType");
        assert_ne!(receiver, selector);
        let formals = g
            .objects(g.one(g.binding(name), "scheme"), "typeSlot")
            .into_iter()
            .filter_map(|v| {
                if let Term::NamedNode(slot) = v {
                    Some(g.one(slot, "slotType"))
                } else {
                    None
                }
            })
            .collect::<Vec<_>>();
        assert!(formals.contains(&receiver) && formals.contains(&selector));
    }
    assert_eq!(g.number(ty("second"), "constantIndex"), Some(1));
}

#[test]
fn counts_and_indexed_literals_are_value_evidence_only_at_their_own_sites() {
    let g = Graph::new(
        r#"
...std::tensor::prelude.
{ count, concat } = std::collections.
pub dims = [2, 3].
pub m = Float32[[1,2],[3,4],[5,6]].
pub v = Float32[1,2,3,4,5,6].
pub k = count(dims).
pub w = count(m).
pub fromList = reshape(v,[count(dims),3]).
pub annotated:Float32[count(dims),w] = [[1,2,3],[4,5,6]].
pub badAnnotation:Float32[count(dims),w] = [[1,2],[3,4],[5,6]].
pub badAxis = shapeOf(m)[2].
pub fromAlias = reshape(v,[k,w]).
pub fromIndex = reshape(v,[dims[1],dims[0]]).
pub fromPlus = reshape(v,[count(dims)+1,2]).
pub fromRank = reshape(v,[count(shapeOf(m)),3]).
pub shapeFrom(n:Int, xs:Float32[n,2]) = reshape(xs,[count(xs),2]).
pub through = shapeFrom(3,m).
pub fromBad = reshape(v,[count(dims),2]).
pub badIndex = reshape(v,[dims[2],2]).
pub badType = count(17).
pub badScalar = count(tensor("Float32",[],[1])).
pub more = concat([0],[1])[1].
pub path = graph {}[<urn:item>].
pub alias = path.
pub via = count(alias).
pub direct = count(graph {}[<urn:item>]).
pub length(xs) = count(xs).
pub known = length(dims).
pub pending = length(path).
pub invalid = length("wrong").
"#,
    );
    for name in ["k", "w", "more", "known"] {
        g.check(name, "Int");
    }
    for name in ["fromList", "fromRank", "fromAlias", "annotated"] {
        g.shape(name, &[2, 3]);
    }
    for name in ["fromIndex", "fromPlus", "through"] {
        g.shape(name, &[3, 2]);
    }
    g.check(
        "length",
        "(T0{count}) -> IfKind(T0{count}, Path, IfSettled(Int, Path), Int)",
    );
    g.dimensions("shapeFrom", "Symbolic");
    for name in ["via", "direct", "pending"] {
        g.check(name, "IfSettled(Int, Path)");
    }
    for name in [
        "fromBad",
        "badAnnotation",
        "badAxis",
        "badIndex",
        "badType",
        "badScalar",
        "invalid",
    ] {
        g.unknown(name);
    }
}

#[test]
fn contextual_indices_choose_callbacks_but_keep_strict_arguments() {
    let g = Graph::new(
        r#"
...std::rdf::prelude.
keep(x) = x.
read(x) = load(x).
which(fs, i, x) = fs[i](x).
ops = (keep, read).
pub pure = which(ops, 0, "unused").
pub file = which(ops, 1, "file").
pub direct = ops[0](1).
pub directRead = ops[1]("file").
pub strict = which(ops, 0, load("argument")).
pub invalid = which(ops, 2, "file").
pub dynamic(i) = which(ops, i, "file").
pub only = which([keep,keep], 0, 4).
pub nested = ((keep,read),(read,keep))[1,1](1).
"#,
    );
    for name in ["pure", "direct", "only", "nested"] {
        g.effects(name, "NoKnownEffect");
    }
    for name in ["file", "directRead", "strict"] {
        g.effects(name, "Possible");
    }
    g.check("pure", "String");
    g.check("direct", "Int");
    g.unknown("invalid");
    for name in ["which", "dynamic", "invalid"] {
        assert!(
            !g.objects(g.decl(name), "unknownEffectAt").is_empty(),
            "{name}"
        );
    }
}

#[test]
fn graph_indices_follow_the_key_and_projected_row_arity() {
    let g = Graph::new(
        r#"
...std::rdf::prelude.
source = graph { <urn:a> <urn:p> <urn:b>. }.
one = match(snapshot(source), pattern(?a) { ?a <urn:p> <urn:b>. }).
both = match(snapshot(source), pattern(?a,?b) { ?a <urn:p> ?b. }).
pub row(xs) = xs[0].
pub single = row(one).
pub tuple = row(both).
pub triple = source[0].
pub lookup(k) = source[k].
pub fact = lookup(0).
pub path = lookup(<urn:a>).
pub nested = row(both)[0].
pub bad = source["x"].
pub badSnapshot = snapshot(source)[0].
pub rec = (name:"Ada", x:2).
pub badRecord = rec["name"].
pub field = rec::("name").
"#,
    );
    g.check("lookup", "(T0) -> Index(Graph, k)");
    g.check("single", "Term");
    g.check("nested", "Term");
    for name in ["tuple", "triple", "fact"] {
        g.check(name, "List(Term)");
    }
    g.check("path", "Path");
    g.check("field", "String");
    for name in ["bad", "badSnapshot", "badRecord"] {
        g.unknown(name);
    }
}

#[test]
fn matching_primitive_types_do_not_leak_a_branch_value_into_selectors() {
    let g = Graph::new(
        r#"
pub pick(r,k) = r::(k).
pub atIndex(xs,i) = xs[i].
pub byFlag(flag:Bool) = pick((x: 1, y: "a"), if(flag,"x","y")).
pub byIndex(flag:Bool) = atIndex((1,"a"), if(flag,0,1)).
pub direct(flag:Bool) = (x:1,y:"a")::(if(flag,"x","y")).
pub directIndex(flag:Bool) = (1,"a")[if(flag,0,1)].
pub x = byFlag(true).
pub y = byFlag(false).
pub a = byIndex(true).
pub b = byIndex(false).
"#,
    );
    for name in ["x", "a"] {
        g.check(name, "Int");
    }
    for name in ["y", "b"] {
        g.check(name, "String");
    }
    for name in ["byFlag", "byIndex", "direct", "directIndex"] {
        g.check(name, "(Bool) -> if(flag, Int, String)");
    }
}

#[test]
fn closed_record_lookups_have_exact_tags_and_ordered_entries() {
    let g = Graph::new(
        r#"
{ entries, get, map } = std::collections.
pub fields = (z: 2, a: "first").
pub cells = entries(fields).
pub first = cells[0]::value.
pub last = cells[1]::value.
pub stored = get(fields, "a").
pub missing = get(fields, "absent").
pub invalid = missing::value.
pub unknown(k) = get(fields,k).
pub fill = unknown("z")::value.
pub follow = map(cell=>get(fields,cell::key)::value,cells).
"#,
    );
    g.check("first", "String");
    g.check("last", "Int");
    g.check("stored", "(tag: String, value: String)");
    g.check("missing", "(tag: String)");
    g.check("follow", "List[String, Int]");
    g.check("fill", "Int");
    g.unknown("invalid");
    g.unknown("unknown");
}

#[test]
fn mapped_paths_retain_the_axis_and_typed_observations_across_callbacks() {
    let g = Graph::new(
        r#"
...std::rdf::prelude.
{ count, map } = std::collections.
:: = <urn:test:>.
pub Item = shape { price: Int; quantity: Int }.
pub Order = shape { items: Cardinality(Item,1,10) }.
pub data = graph {
    order items a.
    a { price 50; quantity 3 }.
}.
pub bill = view(Order,data[::order]).
pub charge(item) = unique(item::price) * unique(item::quantity).
pub amounts = map(charge,bill::items).
pub corrected = map(v=>v+1,amounts).
pub single = corrected[::a].
pub total = sum(corrected).
pub floor = max(0,total).
pub bounded = min([2,3,4]).
pub wrong = max(false,1).
pub notList = count(corrected).
pub missing = map(x=>unique(x::missing),bill::items).
"#,
    );
    for name in ["amounts", "corrected"] {
        g.check(name, "Mapped(Int)");
    }
    for name in ["single", "total", "floor", "bounded"] {
        g.check(name, "Int");
    }
    for name in ["notList", "missing", "wrong"] {
        g.unknown(name);
    }
    let axis = |name| g.one(g.one(g.binding(name), "scheme"), "mappedFrom");
    assert_eq!(axis("amounts"), axis("corrected"));
    assert!(!g.objects(g.binding("total"), "deferredCheck").is_empty());
}

#[test]
fn keyed_values_carry_order_and_frame_cells_remain_header_dependent() {
    let g = Graph::new(
        r#"
...std::rdf::prelude.
...std::nn::prelude.
{ keys, keyed, values, align, dot } = std::tensor.
{ map } = std::collections.
{ exp } = std::math.
:: = <urn:items:>.
pub a = keyed([::x,::y],[1,2]).
pub b = keyed([::y,::x],[2,1]).
pub c = keyed([::x,::z],[2,1]).
pub duplicate = keyed([::x,::x],[1,2]).
pub tooFew = keyed([::x,::y],[1]).
pub mismatch = dot(a,b).
pub badSet = align(c,keys(a)).
pub corrected = align(b,keys(a)).
pub aligned = dot(a,corrected).
pub unchecked = dot(values(a),values(b)).
pub integerDot = dot([1,2],[3,4]).
pub expDot = dot(map(exp,[0,1]),[1,2]).
pub badDot = dot([1,2],[1]).
pub header = frame(load("unused")).
pub rows = values(header).
pub cells = rows[0].
pub cell = cells[0].
"#,
    );
    for name in ["duplicate", "tooFew", "mismatch", "badSet", "badDot"] {
        g.unknown(name);
    }
    g.check("integerDot", "Int");
    g.check("expDot", "Float");
    g.check("aligned", "Rational");
    g.check("unchecked", "Rational");
    let axis = |name| g.one(g.one(g.binding(name), "scheme"), "keyedBy");
    assert_eq!(axis("a"), axis("corrected"));
    assert_ne!(axis("a"), axis("b"));
    g.check("rows", "List(List(FrameElement(Float | Int)))");
    g.check("cell", "FrameElement(Float | Int)");
    let cell = g.one(g.binding("cell"), "scheme");
    assert_eq!(g.objects(cell, "possibleType").len(), 2);
    assert_eq!(g.objects(cell, "headerSource").len(), 1);
    assert!(!g.objects(g.binding("cell"), "deferredCheck").is_empty());
}

#[test]
fn native_record_cases_use_required_fields_and_keep_content_checks() {
    let g = Graph::new(
        r#"
{ graphDelta, applyDelta, reverseDelta, compactDelta } = std::collections.
pub a = graph { <urn:a> <urn:p> 1. }.
pub b = graph { <urn:a> <urn:p> 2. }.
pub full = graphDelta(a,b).
pub compact = compactDelta(a,b).
pub back(x) = reverseDelta(x).
pub inverse = back(full).
pub short = back(compact).
pub restored = applyDelta(applyDelta(a,full),inverse).
pub changed = applyDelta(a,compact).
pub minimum = applyDelta(a,(before:a,after:b,extra:1)).
pub mixed = applyDelta(a,(before:a,after:b,base:1)).
pub incomplete = applyDelta(a,(before:a,other:b)).
pub invalid = graphDelta(1,b).
pub error = reverseDelta((base:"",target:1,inserted:a,removed:b)).
"#,
    );
    for n in ["full", "inverse"] {
        g.check(
            n,
            "(after: Graph, before: Graph, inserted: Graph, removed: Graph)",
        );
    }
    for n in ["compact", "short"] {
        g.check(
            n,
            "(base: String, inserted: Graph, removed: Graph, target: String)",
        );
    }
    for n in ["restored", "changed", "minimum"] {
        g.check(n, "Graph");
        assert!(!g.objects(g.binding(n), "deferredCheck").is_empty());
    }
    for n in ["back", "mixed", "incomplete", "invalid", "error"] {
        g.unknown(n);
    }
}

#[test]
fn persistent_maps_keep_distinct_rdf_keys_and_discard_unknown_updates() {
    let g = Graph::new(
        r#"
{ emptyMap, put, drop, get, entries, map } = std::collections.
pub original = put(emptyMap(), <urn:a>, 3).
pub mixed = put(original, "urn:a", true).
pub revised = put(mixed, <urn:a>, "new").
pub deleted = drop(revised, "urn:a").
pub old = get(original, <urn:a>)::value.
pub pick(m,k) = get(m,k)::value.
pub text = pick(revised,<urn:a>).
pub flag = pick(revised,"urn:a").
pub gone = get(deleted,"urn:a").
pub rows = entries(revised).
pub items = map(row=>get(revised,row::key)::value, rows).
pub dynamic(k: String) = get(put(revised,k,4),"urn:a").
pub bad = put(revised,[1],4).
pub absent = get(drop(original,<urn:a>),<urn:a>)::value.
pub union(cond) = get(if(cond,original,revised),<urn:a>)::value.
"#,
    );
    g.check("old", "Int");
    g.check("text", "String");
    g.check("flag", "Bool");
    g.check("gone", "(tag: String)");
    g.check("items", "List[String, Bool]");
    g.check("revised", "Map");
    let slots = g.objects(g.one(g.binding("revised"), "scheme"), "mapSlot");
    assert_eq!(slots.len(), 2);
    for slot in slots {
        let Term::NamedNode(slot) = slot else {
            panic!()
        };
        for key in ["slotKeySource", "slotType", "slotKeyType"] {
            g.one(slot, key);
        }
    }
    for name in ["dynamic", "bad", "absent", "union"] {
        g.unknown(name);
    }
}

#[test]
fn equality_narrows_a_key_only_under_the_correct_comprehension_binder() {
    let g = Graph::new(
        r#"
{ emptyMap, put, get } = std::collections.
pub rates = put(emptyMap(), <urn:ops>, 5).
pub rows = [(team: <urn:ops>, alt: <urn:a>), (team: <urn:b>, alt: <urn:ops>)].
pub kept = [get(rates,m::team)::value for m in rows if m::team == <urn:ops>].
pub reverse = [get(rates,m::team)::value for m in rows if <urn:ops> == m::team].
pub wrong = [get(rates,m::alt)::value for m in rows if m::team == <urn:ops>].
pub all = [get(rates,m::team)::value for m in rows].
pub shadow = [[get(rates,m::team)::value for m in rows] for m in rows if m::team == <urn:ops>].
pub different = [get(rates,m::team)::value for m in rows if m::team != <urn:ops>].
"#,
    );
    for name in ["kept", "reverse"] {
        g.check(name, "List(Int)");
    }
    for name in ["wrong", "all", "shadow", "different"] {
        g.unknown(name);
    }
    assert_eq!(
        g.0.iter()
            .filter(|t| t.predicate == e("requiredIri"))
            .count(),
        2
    );
}

#[test]
fn local_proofs_survive_an_unrelated_failure_and_preserve_lexical_inputs() {
    let g = Graph::new(
        r#"
pub keep(v) = v.
pub broken(n:Int) = (bad: count(17), saved: keep(n), literal: count([2,4])).
pub shadow(count) = (first: count(1), again: count([1])).
pub open(f) = (bad:count(false), value:f(1)).
"#,
    );
    for name in ["broken", "shadow", "open"] {
        g.unknown(name);
    }
    let proofs: Vec<_> =
        g.0.iter()
            .filter_map(|t| {
                let (NamedOrBlankNode::NamedNode(s), Term::NamedNode(v)) = (&t.subject, &t.object)
                else {
                    return None;
                };
                (t.predicate == e("localResult")).then_some((s, v))
            })
            .collect();
    assert_eq!(proofs.len(), 2, "{proofs:?}");
    let mut lexical = 0;
    for (site, ty) in proofs {
        assert_eq!(g.one(site, "typeStatus"), &e("Inferred"));
        assert_eq!(g.one(site, "inferredType"), ty);
        assert!(
            matches!(g.objects(ty,"constructor").as_slice(), [Term::Literal(name)] if name.value()=="Int")
        );
        if !g.objects(site, "lexicalInput").is_empty() {
            let input = g.one(site, "inputConstraint");
            assert_eq!(g.one(input, "assumedBinder"), g.one(site, "lexicalInput"));
            assert_eq!(g.one(input, "slotType"), ty);
            lexical += 1;
        }
    }
    assert_eq!(lexical, 1);
}

#[test]
fn native_domains_intersect_recur_into_records_and_are_checked_per_use() {
    let g = Graph::new(
        r#"
{ toJson } = std::json.
{ format } = std::text.
{ sortOrder } = std::collections.
pub show(x)=format("=",x).
pub showBoth(x)=(text:format(x),json:toJson(x)).
pub json(r)=toJson((n:1, ...r)).
pub order(xs)=sortOrder(xs).
pub a=show(2).
pub b=show("a").
pub ok=json((items:[true,false],label:"b")).
pub ranks=order(["z","a"]).
pub wrong=show(false).
pub badJson=toJson((a:1,fields:[(n:graph {},k:2)])).
pub badTail=json((item:<urn:iri>,label:"b")).
pub badOrder=order([true,false]).
pub domain(x)=(a:vocabulary(x),b:format(x)).
pub good=domain("urn:base:").
pub conflict=domain(<urn:item>).
pub member=good::a.
pub key=member::alice.
pub dynamic=member::("alice").
"#,
    );
    g.check("show", "(T0{format}) -> String");
    g.check(
        "showBoth",
        "(T0{format & toJson}) -> (json: String, text: String)",
    );
    g.check("order", "(List(T0{sortOrder})) -> List(Int)");
    for name in ["a", "b", "ok"] {
        g.check(name, "String");
    }
    g.check("ranks", "List(Int)");
    for name in ["wrong", "badJson", "badTail", "badOrder", "conflict"] {
        g.unknown(name);
    }
    g.check("key", "IRI");
    g.check("dynamic", "IRI");
    let domain = g.one(
        g.one(g.one(g.binding("domain"), "scheme"), "typeSlot"),
        "slotType",
    );
    assert_eq!(g.objects(domain, "constrainedBy").len(), 2);
    assert!(
        matches!(g.objects(domain,"allowedKind").as_slice(),[Term::Literal(k)] if k.value()=="String")
    );
}

#[test]
fn domains_include_nested_lists_and_constrain_graph_sources() {
    let g = Graph::new(
        r#"
...std::rdf::prelude.
{ parseCsv } = std::csv.
{ sortOrder } = std::collections.
{ toJson } = std::json.
:: = <urn:people:>.
pub Person = shape { age:Int }.
pub table = parseCsv("a,b\nc,d").
pub cell = table[1][0].
pub bad = parseCsv(true).
pub age(g,key)=unique(view(Person,g[key])::age).
pub read = age(graph {},::alice).
pub wrong = age(17,::alice).
pub wrongKey = age(graph {},1).
pub text = toJson((age:read,label:cell)).
pub positions = sortOrder([read]).
pub item = table[read][0].
"#,
    );
    g.check("table", "List(List(String))");
    g.check("cell", "String");
    g.check("age", "(T0{view}, Term) -> IfSettled(Int, Path(Int))");
    g.check("read", "IfSettled(Int, Path(Int))");
    g.check("text", "String");
    g.check("positions", "List(Int)");
    g.check("item", "String");
    for name in ["bad", "wrong", "wrongKey"] {
        g.unknown(name);
    }
    for name in ["text", "positions", "item"] {
        assert!(
            g.objects(g.binding(name), "deferredCheck")
                .iter()
                .any(|v| matches!(v,Term::Literal(r) if r.value().contains("settled"))),
            "{name}"
        );
    }
}

#[test]
fn branch_joins_keep_pending_fields_and_loops_do_not_reuse_the_seed() {
    let g = Graph::new(
        r#"
...std::rdf::prelude.
{ iterate } = std::collections.
:: = <urn:test:>.
pub Info = shape { n:Int }.
pub observed = unique(view(Info,graph {}[::subject])::n).
pub merged(x) = if(x==0,(a:(item:observed,label:"a"),b:3),(a:(item:2,label:"b"),b:1)).
pub wrong(x) = if(x==0,(item:observed,tag:true),(item:"no",tag:true)).
pub select(r,k) = r::(k).
pub step(previous, i) = "last".
pub values = (first:3,last:"finished").
pub zeroSteps = select(values,iterate("first",0,step)).
pub once = select(values,iterate("first",1,step)).
pub uncertain(n:Int) = select(values,iterate("first",n,step)).
"#,
    );
    g.check(
        "merged",
        "(T0) -> (a: (item: IfSettled(Int, Path(Int)), label: String), b: Int)",
    );
    g.unknown("wrong");
    g.check("zeroSteps", "Int");
    g.check("once", "String");
    g.unknown("uncertain");
}

#[test]
fn explanation_type_depends_on_the_exact_set_of_projected_keys() {
    let g = Graph::new(
        r#"
...std::rdf::prelude.
:: = <urn:example:>.
pub source = graph { ada owns thing. }.
pub q = pattern(?who,?what) { ?who owns ?what. }.
pub rows = match(snapshot(source),q).
pub exact = why(rows,what: ::thing,who: ::ada).
pub some = why(rows,who: ::ada).
pub bad = whyNot(rows,who: ::ada).
pub no = whyNot(rows,who: ::ada,what: ::absent).
pub typo = why(rows,which: ::thing).
pub badKey = why(rows,who:[1]).
pub trace = why(1+2).
pub path = why(source[::ada]).
pub unknownCols(xs) = require(count(std::collections::rowRecords(xs)) > 0, why(xs,who: ::ada)).
pub row = unknownCols(rows).
"#,
    );
    g.check("exact", "Explanation");
    g.check("some", "Explanations");
    g.check("no", "Explanation");
    g.check("trace", "Calculation");
    g.check("path", "Path");
    g.check("unknownCols", "(Rows) -> ByKey(Explanation, Explanations)");
    g.check("row", "Explanations");
    for name in ["bad", "typo", "badKey"] {
        g.unknown(name);
    }
    let result = g.one(g.one(g.binding("unknownCols"), "scheme"), "resultType");
    for pred in ["completeResult", "partialResult", "coverageTest"] {
        g.one(result, pred);
    }
}

#[test]
fn capture_evidence_has_stable_order_across_linked_snapshots() {
    let source = r#"
...std::prelude.
pub collect(a,b,c) = {
    first = (a,b,c).
    second = (c,a,b).
    pair = (first, second).
    pair
}.
"#;
    let p = Program::link(Source::new("captures", source), |_, _| {
        panic!("unexpected import")
    })
    .unwrap();
    let rows = semantic_graph(&p);
    let captures = |rows: &[Triple]| {
        rows.iter()
            .filter(|t| {
                ["captureUse", "enclosingParameter", "requiresCapture"]
                    .iter()
                    .any(|key| t.predicate == e(key))
            })
            .cloned()
            .collect::<Vec<_>>()
    };
    let expected = captures(&rows);
    assert!(!expected.is_empty());
    assert_eq!(expected, captures(&semantic_graph(&p)));
}

#[test]
fn captured_schemes_use_generic_frames_and_retain_open_fields() {
    let g = Graph::new(
        r#"
{ format } = std::text.
pub profile(cfg) = {
    field = cfg::name.
    indirect = field.
    label = format("=",indirect).
    label
}.
pub numeric = profile((name:1,x:true)).
pub text = profile((name:"hi",z:1)).
pub rejected = profile((name:true,z:2)).
pub outer(x:Int) = {
    pass(y) = {
        inner = x.
        inner
    }.
    pass("unused")
}.
pub shadow(x) = { ignore(x:Bool) = { useLocal = x. useLocal }. ignore(true) }.
"#,
    );
    g.check("numeric", "String");
    g.check("text", "String");
    g.unknown("rejected");
    g.check("label", "String");
    g.check("inner", "Int");
    g.check("useLocal", "Bool");
    for n in ["field", "indirect"] {
        g.unknown(n);
        let t = g.one(g.binding(n), "conditionalScheme");
        let slot = g.one(g.binding(n), "inputConstraint");
        let field = g.one(g.one(slot, "slotType"), "typeSlot");
        assert_eq!(g.one(field, "slotType"), t);
        assert_eq!(
            g.one(slot, "assumedBinder"),
            g.one(g.binding(n), "requiresCapture")
        );
    }
    let cfg = g.one(g.binding("field"), "requiresCapture");
    assert_eq!(g.one(g.binding("label"), "requiresCapture"), cfg);
    assert!(
        g.objects(g.binding("profile"), "requiresCapture")
            .is_empty()
    );
    assert_eq!(g.objects(g.binding("useLocal"), "requiresCapture").len(), 1);
}

#[test]
fn positional_literals_and_infix_rules_agree_with_interpreter() {
    use ebo_runtime::program::{Engine, Value};
    let body = r#"
...std::rdf::prelude.
...std::tensor::prelude.
{ Int64 } = std::types.
:: = <urn:fixture:>.
pub mixed = [1,true].
pub tensors = [Float64[1,2],Int64[1,2]].
pub nested = [(x:1),(x:"two")].
pub second = nested[1]::x.
pub pair(a,b) = [a,b].
pub flag = pair("two",true)[1].
pub added = graph { a b c. } | graph { d e f. }.
pub removed = added - graph { a b c. }.
p = pattern(?s) { ?s b c. }.
rows1 = match(snapshot(added),p).
rows2 = match(snapshot(removed),p).
pub same = rows1 & rows2.
pub changed = (rows1 | rows2) - same.
"#;
    let g = Graph::new(body);
    g.check("mixed", "List[Int, Bool]");
    g.check("tensors", "List[DenseTensor(Float64), DenseTensor(Int64)]");
    g.check("nested", "List[(x: Int), (x: String)]");
    g.check("pair", "(T0, T1) -> List[T0, T1]");
    g.check("second", "String");
    g.check("flag", "Bool");
    for name in ["added", "removed"] {
        g.check(name, "Graph");
    }
    for name in ["same", "changed"] {
        g.check(name, "Rows");
    }
    let p = Program::link(
        Source::new("verified", format!("...std::prelude.\n{body}")),
        |_, _| panic!("unexpected import"),
    )
    .unwrap();
    let mut deny = |_: &str, _: &str| panic!("unexpected read");
    let mut engine = Engine::new(&p, &mut deny);
    let mut value = |name| {
        engine
            .run_checked(Some(name))
            .unwrap()
            .values
            .pop()
            .unwrap()
            .1
    };
    let Value::List(items) = value("mixed") else {
        panic!("expected mixed list")
    };
    assert!(matches!(&items[..], [Value::Integer(1), Value::Bool(true)]));
    let Value::List(items) = value("tensors") else {
        panic!("expected tensors")
    };
    assert!(matches!(&items[..], [Value::Dense(a),Value::Dense(b)] if a.dtype()!=b.dtype()));
    assert!(matches!(value("second"), Value::String(_)));
    assert!(matches!(value("flag"), Value::Bool(true)));
    assert!(matches!(value("removed"), Value::Graph(_)));
    assert!(matches!(value("changed"), Value::Rows(_)));

    let invalid = Graph::new(
        r#"
pub bad = graph {} & graph {}.
pub stringMinus = "no" - 1.
pub wrongGraph = graph {} - 1.
pub boolMinus = true - false.
pub oob = [1,true][2].
pub element = [1,count(17)].
"#,
    );
    for name in [
        "bad",
        "oob",
        "element",
        "stringMinus",
        "wrongGraph",
        "boolMinus",
    ] {
        invalid.unknown(name);
    }
}

#[test]
fn count_cases_link_back_to_the_constrained_record_field() {
    let g = Graph::new(
        r#"
pub sizeOf(r) = count(r::items).
pub total(r) = sizeOf(r)+1.
pub simple = sizeOf((items:[1,true], other:7)).
pub path = sizeOf((items:graph {}[<urn:missing>])).
pub invalid = sizeOf((items:true)).
pub empty = sizeOf((wrong:1)).
"#,
    );
    let result = g.one(g.one(g.binding("sizeOf"), "scheme"), "resultType");
    assert!(g.0.contains(&Triple::new(
        result.clone(),
        oxrdf::vocab::rdf::TYPE,
        e("KindCaseType")
    )));
    let var = g.one(result, "kindInput");
    assert_eq!(g.objects(var, "allowedKind").len(), 9);
    assert_eq!(g.one(var, "constrainedBy"), &e("native:count"));
    assert!(
        matches!(g.objects(result,"testedKind").as_slice(),[Term::Literal(k)] if k.value()=="Path")
    );
    let yes = g.one(result, "trueType");
    let no = g.one(result, "falseType");
    assert_eq!(g.one(yes, "settledType"), no);
    assert!(
        matches!(g.objects(g.one(yes, "pendingType"), "constructor").as_slice(),
        [Term::Literal(k)] if k.value()=="Path")
    );
    assert!(
        matches!(g.objects(no,"constructor").as_slice(),[Term::Literal(k)] if k.value()=="Int")
    );
    g.check("simple", "Int");
    g.check("path", "IfSettled(Int, Path)");
    g.unknown("invalid");
    g.unknown("empty");
    assert!(!g.objects(g.binding("total"), "deferredCheck").is_empty());
}

#[test]
fn overloaded_operators_share_the_same_variable_in_all_supported_cases() {
    let g = Graph::new(
        r#"
...std::tensor::prelude.
pub square(x) = x*x.
pub plus(x,y) = x+y.
pub suffix(x) = x+"!".
pub conflict(x) = (a:x*2, b:x+"!").
pub distance(a,b) = square(a-b).
pub noWay(x) = x*true.
pub bad = square("no").
pub s = plus("a","b").
pub n = square(3).
pub matrix = square(Float32[[1,2],[3,4]]).
pub ratio(x) = x/x.
pub fraction = ratio(3).
pub measure = distance(1,4).
pub invalid = distance(graph {},graph {}).
pub diff(a,b) = a-b.
pub changes = diff(graph {},graph {}).
"#,
    );
    g.check(
        "square",
        "(T0{Multiply}) -> Multiply(T0{Multiply}, T0{Multiply})",
    );
    let square = g.one(g.binding("square"), "operatorConstraint");
    assert_eq!(
        square,
        g.one(g.one(g.binding("square"), "scheme"), "resultType")
    );
    assert_eq!(g.one(square, "operatorRule"), &e("native:Multiply"));
    assert_eq!(
        g.one(square, "leftOperandType"),
        g.one(square, "rightOperandType")
    );
    assert_eq!(g.objects(square, "applicableCase").len(), 5);
    assert_eq!(
        g.objects(
            g.one(g.binding("plus"), "operatorConstraint"),
            "applicableCase"
        )
        .len(),
        26
    );
    let only = g.one(g.binding("suffix"), "operatorConstraint");
    assert_eq!(g.one(only, "applicableCase"), &e("native:StringSum"));
    assert_eq!(
        g.objects(g.binding("distance"), "operatorConstraint").len(),
        2
    );
    // Graph, rows and pattern differences cannot feed multiplication.
    let equations = g.objects(g.binding("distance"), "operatorConstraint");
    for relation in equations {
        let Term::NamedNode(relation) = relation else {
            panic!("expected a type")
        };
        let cases = g.objects(relation, "applicableCase");
        assert!(cases.len() == 5 || cases.len() == 25);
        assert!(!cases.contains(&&Term::NamedNode(e("native:GraphDifference"))));
    }
    for name in ["bad", "noWay", "conflict", "invalid"] {
        g.unknown(name);
    }
    g.check("s", "String");
    g.check("n", "Int");
    g.check("measure", "Int");
    g.check("fraction", "Rational");
    g.check("matrix", "DenseTensor(Float32)");
    g.shape("matrix", &[2, 2]);
    g.check("changes", "Graph");
}

#[test]
fn iterations_retain_index_obligations_without_leaking_the_loop_variable() {
    let g = Graph::new(
        r#"
{ iterate } = std::collections.
pub contains(xs, key) = {
    step(seen,i) = seen | xs[i] == key.
    iterate(false,count(xs),step)
}.
pub first = contains([1,2],1).
pub second = contains([1,true],true).
pub bad = contains("str","s").
pub escapes(xs,x) = {
    step(prev,i) = xs[i].
    iterate(x,4,step)
}.
"#,
    );
    g.check("contains", "(T0{OrdinalIndex & count}, T1) -> Bool");
    g.check("first", "Bool");
    g.check("second", "Bool");
    g.unknown("bad");
    g.unknown("escapes");
    let slot = g.one(g.binding("contains"), "selectionConstraint");
    assert_ne!(g.one(slot, "iterationSource"), g.one(slot, "selectorType"));
    let domain = g.one(slot, "receiverType");
    assert!(
        g.objects(domain, "allowedKind")
            .iter()
            .all(|k| matches!(k,Term::Literal(v) if v.value()!="Path"))
    );
    assert_eq!(g.objects(domain, "constrainedBy").len(), 2);
}

#[test]
fn selected_adapter_matrices_share_rank_and_recheck_every_actual_shape() {
    let g = Graph::new(
        r#"
...std::tensor::prelude.
{ lora, linear, mergeLora } = std::nn.
w = Float64[[1,2,3],[4,5,6]].
w2 = Float64[[1,2],[3,4],[5,6]].
pub apply(x,p) = lora(x,w,p[0],p[1],1).
pub merged(p) = mergeLora(w,p[0],p[1],1).
pub projectionFor(x) = linear(x,w).
a = Float64[[1],[2],[3]].
b = Float64[[4,5]].
pub ok = apply(Float64[[1,2,3]],[a,b]).
pub also = apply(Float64[1,2,3],(a,b)).
pub badInputs = projectionFor(Float64[1,2]).
pub wrong = apply(Float64[1,2,3],[b,a]).
pub invalid = merged([a,Float64[[1,2],[3,4]]]).
pub impossible(p) = (merged(p),mergeLora(w2,p[0],p[1],1)).
pub empty = merged([]).
pub short = merged([a]).
pub negative = [1,2][-1].
pub known = [1,2,3][0].
"#,
    );
    g.check(
        "apply",
        "(DenseTensor(Float64), T0{MatrixIndex}) -> DenseTensor(Float64)",
    );
    g.check("merged", "(T0{MatrixIndex}) -> DenseTensor(Float64)");
    g.check(
        "projectionFor",
        "(DenseTensor(Float64)) -> DenseTensor(Float64)",
    );
    g.shape("ok", &[1, 2]);
    g.shape("also", &[2]);
    g.check("known", "Int");
    for name in [
        "wrong",
        "invalid",
        "badInputs",
        "impossible",
        "empty",
        "short",
        "negative",
    ] {
        g.unknown(name);
    }
    let factors = g.objects(g.binding("apply"), "selectionConstraint");
    assert_eq!(factors.len(), 2);
    let mut rank = vec![];
    for factor in factors {
        let Term::NamedNode(factor) = factor else {
            panic!("expected factor")
        };
        let index = g.number(factor, "constantIndex").unwrap();
        let shape = g.one(g.one(factor, "requiredType"), "typeShape");
        assert_eq!(g.number(shape, "rank"), Some(2));
        for dim in g.objects(shape, "dimension") {
            let Term::NamedNode(dim) = dim else {
                panic!("expected dimension")
            };
            if g.number(dim, "position") == Some(index) {
                assert_eq!(g.number(dim, "size"), Some(3 - index));
            } else {
                rank.push(g.one(dim, "lastAxisOf"));
            }
        }
    }
    assert_eq!(rank.len(), 2);
    assert_eq!(rank[0], rank[1]);
}

#[test]
fn reductions_distinguish_empty_collections_and_native_float_results() {
    use ebo_runtime::program::{Engine, Value};
    let body = r#"
...std::tensor::prelude.
{ map }=std::collections.
{ square,mean }=std::math.
pub empty=sum([]).
pub native=square(2).
pub literal=2*2.
pub average=mean([1,2]).
pub scores=sum(map(square,[1,2,3])).
pub total=sum([1,square(2)]).
pub vecs=sum([Float64[1,2],Float64[3,4]]).
pub energy(xs)=sum(map(x=>x*x,xs)).
pub concrete=energy([2,3]).
"#;
    let g = Graph::new(body);
    for name in ["empty", "literal", "concrete"] {
        g.check(name, "Int");
    }
    for name in ["native", "scores", "total"] {
        g.check(name, "Float");
    }
    g.check("average", "Rational");
    g.check("vecs", "DenseTensor(Float64)");
    g.shape("vecs", &[2]);
    let result = g.one(g.one(g.binding("energy"), "scheme"), "resultType");
    assert_ne!(
        g.one(result, "emptyResult"),
        g.one(result, "nonemptyResult")
    );
    let p = Program::link(
        Source::new("verified", format!("...std::prelude.\n{body}")),
        |_, _| panic!("unexpected import"),
    )
    .unwrap();
    let mut deny = |_: &str, _: &str| panic!("unexpected read");
    let mut engine = Engine::new(&p, &mut deny);
    let mut value = |name| {
        engine
            .run_checked(Some(name))
            .unwrap()
            .values
            .pop()
            .unwrap()
            .1
    };
    assert!(matches!(value("empty"), Value::Integer(0)));
    assert!(matches!(value("native"),Value::Float(v) if v.value()==4.0));
    assert!(matches!(value("literal"), Value::Integer(4)));
    assert!(matches!(value("scores"),Value::Float(v) if v.value()==14.0));
    let bad = Graph::new(r#"{mean}=std::math. pub none=mean([]). pub wrong=sum([true])."#);
    bad.unknown("none");
    bad.unknown("wrong");
}

#[test]
fn classification_matches_batch_shape_dtype_and_class_bounds() {
    let g = Graph::new(
        r#"
...std::tensor::prelude.
{ crossEntropy } = std::nn.
{ Int64 } = std::types.
x=Float64[[1,2,3],[4,5,6]].
pub single=crossEntropy(Float64[0,1],1).
pub ok=crossEntropy(x,[0,2]).
pub vector=crossEntropy(x,Int64[0,2]).
pub wrong=crossEntropy(x,[0,3]).
pub negative=crossEntropy(x,[0,-1]).
pub badLength=crossEntropy(x,[1]).
pub badRank=crossEntropy(x,Int64[[0],[1]]).
pub badData=crossEntropy(x,Float64[0,1]).
pub badClass=crossEntropy(Int64[1,2],0).
"#,
    );
    for name in ["single", "ok", "vector"] {
        g.check(name, "Float");
    }
    for name in [
        "wrong",
        "negative",
        "badLength",
        "badRank",
        "badData",
        "badClass",
    ] {
        g.unknown(name);
    }
}

#[test]
fn mask_context_controls_precision_and_requires_square_scores() {
    use ebo_runtime::program::{Engine, Value};
    let body = r#"
...std::tensor::prelude.
{softmax, causalMask}=std::nn.
x=Float64[[1,2],[3,4]].
pub masked=causalMask(x).
pub separate=softmax(masked).
pub fused=softmax(causalMask(x)).
pub product=fused @ x.
pub single=softmax(causalMask(Float32[[1,2],[3,4]])).
"#;
    let g = Graph::new(body);
    let p = Program::link(
        Source::new("verified", format!("...std::prelude.\n{body}")),
        |_, _| panic!("unexpected import"),
    )
    .unwrap();
    let mut deny = |_: &str, _: &str| panic!("unexpected read");
    let mut engine = Engine::new(&p, &mut deny);
    for name in ["masked", "separate", "fused", "product", "single"] {
        let Value::Dense(t) = engine
            .run_checked(Some(name))
            .unwrap()
            .values
            .pop()
            .unwrap()
            .1
        else {
            panic!("expected scores")
        };
        g.check(name, &format!("DenseTensor({})", t.dtype()));
        g.shape(name, t.shape());
    }
    assert_eq!(
        g.objects(g.one(g.decl("fused"), "body"), "maskedScores")
            .len(),
        1
    );
    assert!(
        g.objects(g.one(g.decl("separate"), "body"), "maskedScores")
            .is_empty()
    );
    let bad = Graph::new(
        r#"
...std::tensor::prelude.
{softmax,causalMask}=std::nn.
pub wrong=softmax(causalMask(Float64[[1,2]])).
pub scalar=causalMask(Float32[1,2]).
"#,
    );
    bad.unknown("wrong");
    bad.unknown("scalar");
}

#[test]
fn ebo_callback_binding_proof_needs_the_actual_call_frame() {
    use ebo_runtime::{
        program::{Value, offline_call},
        view::Data,
    };
    use std::collections::HashSet;
    let g = Graph::new(
        r#"
...std::rdf::prelude.
pub read(p)=load(p).
pub ignore(p)=0.
pub useFn(f,p)=f(p).
pub pure=useFn(ignore,"a").
pub file=useFn(read,"b").
"#,
    );
    let selected = |t: &Triple| {
        ["effectParameter", "contextParameter", "callbackBinding"]
            .iter()
            .any(|key| t.predicate == e(key))
    };
    let data = Value::Graph(
        Data::new(
            "calls".into(),
            ebo_data::Dataset::from_triples(g.0.iter().filter(|t| !selected(t)).cloned()),
        )
        .into(),
    );
    let replay = |source: &str| {
        let p = Program::link(Source::new("rules", source), |_, _| {
            panic!("unexpected import")
        })
        .unwrap();
        let Value::Derivation(proof) =
            offline_call(&p, "explainBindings", vec![data.clone()]).unwrap()
        else {
            panic!("expected proof")
        };
        proof
            .rows()
            .map(|[s, p, o]| Triple::new((*s).clone(), (*p).clone(), (*o).clone()))
            .filter(selected)
            .collect::<HashSet<_>>()
    };
    const RULES: &str = include_str!("../../../docs/semantic-rules.ebo");
    let expected =
        g.0.iter()
            .filter(|t| selected(t))
            .cloned()
            .collect::<HashSet<_>>();
    assert_eq!(replay(RULES), expected);
    let removed = replay(&RULES.replace("?parent, e::boundArgument,", "?parent, e::noArgument,"));
    assert_eq!(expected.len() - removed.len(), 2);
    assert!(removed.iter().all(|t| t.predicate != e("callbackBinding")));
}

#[test]
fn nested_parameter_groups_keep_their_individual_index_layouts() {
    let g = Graph::new(
        r#"
...std::tensor::prelude.
first=[Float64[[1,2,3]],Float64[[1],[2],[3]]].
second=[Float64[[1,2]],Float64[[1],[2]]].
tree=[first,second].
pub a=tree[0][0].
pub b=tree[1][0].
pub c=tree[1][1].
pub product=tree[0][0] @ tree[0][1].
pub wrong=tree[0][0] @ tree[1][1].
"#,
    );
    g.shape("a", &[1, 3]);
    g.shape("b", &[1, 2]);
    g.shape("c", &[2, 1]);
    g.shape("product", &[1, 1]);
    g.unknown("wrong");
}
