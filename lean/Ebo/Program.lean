/-
What an Ebo program means. `ebo proof lean` writes a program as an `Expr` for
each of its nodes, and this file says what every such expression evaluates to.

An evaluation ends in one of four ways, and only the first two say something
about the program:

* `ok`: this is the value.
* `failed`: Ebo reports an error here, for example for `1 / 0`.
* `unknown`: the program needs something that this file does not define.
* `limit`: the evaluation went deeper than allowed.

Ebo has far more builtins than this file defines. A `Host` stands for all the
others. Nothing here assumes anything about it, so a theorem that holds for
every host holds for Ebo.

Ebo also stops a program that uses too much memory, too many steps or numbers
that are too large. Those limits are not part of this file.
-/
import Ebo.Infer
import Ebo.Dense

namespace Ebo

inductive Outcome where
  | ok (v : Value)
  /-- Ebo reports an error, whatever the undefined parts do. -/
  | failed (why : String)
  /-- The program needs something that this file does not define. -/
  | unknown (what : String)
  /-- The step limit was too low. -/
  | limit
  deriving Inhabited

def Outcome.bind : Outcome → (Value → Outcome) → Outcome
  | .ok v, f => f v
  | .failed why, _ => .failed why
  | .unknown what, _ => .unknown what
  | .limit, _ => .limit

/-- Whether the outcome is about the program and not about this file. -/
def Outcome.settled : Outcome → Bool
  | .ok _ | .failed _ => true
  | _ => false

/-- Everything that Ebo does and this file does not define. -/
structure Host where
  /-- Call a standard function or an operator. -/
  call : String → List Value → Outcome
  /-- Evaluate an expression. -/
  eval : Env → Expr → Outcome

/-- The host that knows nothing. It names what a program needed. -/
def Host.unknown : Host where
  call f _ := .unknown f
  eval _ e := .unknown <| match e with
    | .call (.std iri) _ => iri
    | .other "Call" _ (.std iri :: _) => iri
    | .other kind text _ => s!"{kind} {text}"
    | .std iri => iri
    | .name id => s!"name {id}"
    | .typed .. | .check .. => "type check"
    | .graph _ => "blank nodes made inside a function"
    | _ => "expression"

def Reply.outcome (h : Host) (what : String) (args : List Value) : Reply → Outcome
  | .value v => .ok v
  | .fails why => .failed why
  | .ask => h.call what args

inductive Found where
  | value (v : Value)
  | code (e : Expr) (env : Env)

def lookup {α : Type} : List (Nat × α) → Nat → Option α
  | [], _ => none
  | (k, v) :: rest, id => bif k == id then some v else lookup rest id

def find : Env → Nat → Option Found
  | [], _ => none
  | .values known :: rest, id => match lookup known id with
    | some v => some (.value v)
    | none => find rest id
  | .defs known :: rest, id => match lookup known id with
    | some e => some (.code e (.defs known :: rest))
    | none => find rest id

def field : List (String × Value) → String → Option Value
  | [], _ => none
  | (k, v) :: rest, name => bif k == name then some v else field rest name

def zero : Reply := .fails "division by zero"

/-- Operators on whole numbers. -/
def integers (op : Op) (a b : Int) : Reply := match op with
  | .add => .value (.int (a + b))
  | .sub => .value (.int (a - b))
  | .mul => .value (.int (a * b))
  | .div => bif decide (b = 0) then zero else .value (quotient a b)
  | op => order op a b

/-- Operators on fractions. -/
def fractions (op : Op) : Int × Int → Int × Int → Reply
  | (a, b), (c, d) => match op with
    | .add => .value (quotient (a * d + c * b) (b * d))
    | .sub => .value (quotient (a * d - c * b) (b * d))
    | .mul => .value (quotient (a * c) (b * d))
    | .div => bif decide (c = 0) then zero else .value (quotient (a * d) (b * c))
    | op => order op (a * d) (c * b)

/-- Whether two lists are equal in every place, where `eq` may not know. One
place that differs is enough. -/
def pairwise {α : Type} (eq : α → α → Option Bool) : List α → List α → Option Bool
  | [], [] => some true
  | a :: as, b :: bs => match eq a b, pairwise eq as bs with
    | some false, _ | _, some false => some false
    | some true, some true => some true
    | _, _ => none
  | _, _ => some false

/-- Whether two parts of a list, tuple or record are equal. A whole number and a
fraction are always different here, because a fraction is in lowest terms. Values
that are not inert are left open, and so is everything below `depth` levels. -/
def alike : (depth : Nat) → Value → Value → Option Bool
  | 0, _, _ => none
  | d + 1, a, b => match a, b with
    | .int a, .int b => some (decide (a = b))
    | .frac a b, .frac c d => some (decide (a = c) && b == d)
    | .str a, .str b | .iri a, .iri b => some (a == b)
    | .bool a, .bool b => some (a == b)
    | .tensor a, .tensor b => some (a == b)
    | .float p a, .float q b => bif p == q then some (a.same b) else none
    | .float .., b | b, .float .. | .tensor _, b | b, .tensor _ =>
      bif b.inert then some false else none
    | .list as, .list bs | .tuple as, .tuple bs => pairwise (alike d) as bs
    | .record as, .record bs =>
      bif as.length == bs.length then
        pairwise (fun a b => match a, b with
          | some a, some b => alike d a b
          | _, _ => some false) (as.map (some ·.2)) (as.map fun (k, _) => field bs k)
      else some false
    | a, b => bif a.inert && b.inert then some false else none

def namesDiffer (a b : List String) : Bool := !(a.length == b.length && a.all (· ∈ b))

def union (a b : Rdf.Plan) : Reply :=
  bif namesDiffer a.columns b.columns then .fails "union needs the same columns"
  else .value (.pattern (.union a b))

/-- An operator on values other than numbers with rounding and tensors. -/
def plain (op : Op) : Value → Value → Reply
  | .int a, .int b => integers op a b
  | .str a, .str b => match op with
    | .add => .value (.str (a ++ b))
    | _ => same op (a == b)
  | .bool a, .bool b => same op (a == b)
  | .iri a, .iri b => same op (a == b)
  | .graph g, .graph h => match op with
    | .sub => .value (.graph (g.minus h))
    | .eq => .value (.bool (g.same h))
    | .ne => .value (.bool !g.same h)
    | _ => .ask
  | .pattern p, .pattern q => match op with
    | .sub => .value (.pattern (.minus p q))
    | _ => .ask
  | .rows a, .rows b => match op with
    | .sub => .value (.rows (a.minus b))
    | _ => .ask
  | a, b => match a.number, b.number with
    | some a, some b => fractions op a b
    | _, _ => match op with
      | .eq | .ne => match alike 64 a b with
        | some equal => same op equal
        | none => .ask
      | _ => bif a.inert && b.inert then .fails "expected numbers" else .ask

/-- An operator on values other than `&`, `|` and `implies`. -/
def binary (op : Op) (a b : Value) : Reply := match op with
  | .dot => Dense.times a b
  | op => bif Dense.Value.dense a || Dense.Value.dense b then Dense.calculate op a b
    else plain op a b

def Op.name : Op → String
  | .add => "+" | .sub => "-" | .mul => "*" | .div => "/" | .dot => "@"
  | .eq => "==" | .ne => "!=" | .lt => "<" | .le => "<=" | .gt => ">" | .ge => ">="
  | .and => "&" | .or => "|" | .implies => "implies"

/-- The left side of `&`, `|` or `implies` when it decides the answer alone. -/
def decided : Op → Value → Option Bool
  | .and, .bool false => some false
  | .or, .bool true => some true
  | .implies, .bool false => some true
  | _, _ => none

def Op.logical : Op → Bool
  | .and | .or | .implies => true
  | _ => false

/-- The answer of `&`, `|` or `implies` once the left side decided nothing. -/
def second (op : Op) : Value → Value → Reply
  | .bool _, .bool b => .value (.bool b)
  | .pattern p, .pattern q => match op with
    | .and => .value (.pattern (.join p q))
    | .or => union p q
    | _ => .ask
  | .rows a, .rows b => match op with
    | .and => .value (.rows (a.join b))
    | .or => bif namesDiffer a.columns b.columns then .fails "union needs the same columns"
      else .value (.rows (a.union b))
    | _ => .ask
  | .graph g, .graph h => match op with
    | .or => .value (.graph (g.union h))
    | _ => .ask
  | .bool _, b | b, _ => bif b.inert then .fails "expected a Boolean" else .ask

def negated : Value → Reply
  | .int n => .value (.int (-n))
  | .frac n d => .value (.frac (-n) d)
  | v => bif v.inert then .fails "expected a number" else Dense.negated v

def member (name : String) : Value → Reply
  | .record fields => match field fields name with
    | some v => .value v
    | none => .fails s!"no field {name}"
  | .weights w => Dense.member w name
  | v => .need "a record" v.inert

/-- One step along a predicate from the nodes of a path, or a field of a record. -/
def stepped (name iri : String) : Value → Reply
  | .path g nodes => .value (.path g ((nodes.flatMap fun s =>
      g.filterMap fun t => bif decide (t.s = s) && t.p == iri then some t.o else none).eraseDups))
  | v => member name v

def at_ : Value → Value → Reply
  | .graph g, .iri s => .value (.path g [.iri s])
  | .list items, .int (.ofNat i) | .tuple items, .int (.ofNat i) => match items[i]? with
    | some v => .value v
    | none => .fails "out of bounds"
  | .list _, k | .tuple _, k => .need "a whole number" k.inert
  | v, k => bif (match v with | .iri _ => false | v => v.simple) && k.inert
    then .fails "expected a list" else Dense.select v [k]

/-- The types that this file defines. -/
def typeOf : Expr → Option (Value → Bool)
  | .std "urn:ebo:std:types#Int" => some fun | .int _ => true | _ => false
  | .std "urn:ebo:std:types#Bool" => some fun | .bool _ => true | _ => false
  | .std "urn:ebo:std:types#String" => some fun | .str _ => true | _ => false
  | .std "urn:ebo:std:types#Clause" => some fun | .clause _ => true | _ => false
  | .std "urn:ebo:std:types#Theory" => some fun | .theory _ => true | _ => false
  | .std "urn:ebo:std:types#Derivation" => some fun | .derivation _ => true | _ => false
  | _ => none

/-- A rule, a theory or a derivation. -/
def Value.logical : Value → Bool
  | .clause _ | .theory _ | .derivation _ => true
  | _ => false

/-- One answer for several checks. One that fails is enough. -/
def every : List (Option Bool) → Option Bool
  | [] => some true
  | a :: rest => match a, every rest with
    | some false, _ | _, some false => some false
    | some true, some true => some true
    | _, _ => none

/-- Whether a value has a type, given the value of the type: a standard type,
or a record or tuple of types. A record may have more fields than its type.
Nothing means that this file cannot tell, as below `depth` levels. -/
def hasType : (depth : Nat) → (type v : Value) → Option Bool
  | 0, _, _ => none
  | d + 1, type, v => match type with
    | .std s => match typeOf (.std s) with
      | some test => bif v.inert || v.logical then some (test v) else none
      | none => none
    | .record types => match v with
      | .record fields => every (types.map fun (k, t) => match field fields k with
        | some v => hasType d t v
        | none => some false)
      | v => bif v.inert then some false else none
    | .tuple types => match v with
      | .tuple items => bif types.length == items.length then
          every ((types.zip items).map fun (t, v) => hasType d t v)
        else none
      | _ => none
    | _ => none

/-- The lengths that a tensor type gives for its axes. -/
def lengths : List Value → Option (List Nat)
  | [] => some []
  | .int (.ofNat n) :: rest => (lengths rest).map (n :: ·)
  | _ => none

/-- A value with a declared tensor type. A list becomes a tensor, and a tensor
must already have the dtype and the shape. -/
def shaped (t : Tensor.Dtype) (shape : List Nat) : Value → Reply
  | .tensor x => bif decide (x.dtype = t) && x.shape == shape then .value (.tensor x)
      else .fails "wrong type"
  | .list items => match Dense.build t items with
    | .value (.tensor x) => bif x.shape == shape then .value (.tensor x)
        else .fails "wrong type"
    | r => r
  | v => bif v.simple then .fails "wrong type" else .ask

/-! ### Graphs and patterns -/

/-- The RDF term that a captured value stands for. -/
def Value.asTerm : Value → Option Rdf.Term
  | .iri s => some (.iri s)
  | .term t => some t
  | .int n => some (.literal (.typed (toString n) (Rdf.xsd "integer")))
  | .str s => some (.literal (.typed s (Rdf.xsd "string")))
  | .bool b => some (.literal (.typed (toString b) (Rdf.xsd "boolean")))
  | _ => none

def mentioned : List Value → List String
  | [] => []
  | .tuple [s, _, o] :: rest =>
    let own := [s, o].filterMap fun | .variable x => some x | _ => none
    own ++ mentioned rest
  | _ :: rest => mentioned rest

def port (names : List String) (v : Value) : Option Rdf.Port := match v with
  | .variable x => some (.var (names.idxOf x))
  | v => v.asTerm.map .const

def atom (names : List String) : Value → Reply ⊕ Rdf.Atom
  | .tuple [s, p, o] => match port names s, p, port names o with
    | some s, .iri p, some o => .inr ⟨s, p, o⟩
    | _, _, _ => .inl <| bif [s, p, o].all fun v => v.inert || v.asTerm.isSome
        || (match v with | .variable _ => true | _ => false)
      then .fails "a pattern needs RDF terms" else .ask
  | _ => .inl .ask

def atoms (names : List String) : List Value → Reply ⊕ List Rdf.Atom
  | [] => .inr []
  | v :: rest => match atom names v with
    | .inl r => .inl r
    | .inr a => match atoms names rest with
      | .inl r => .inl r
      | .inr as => .inr (a :: as)

/-- Give each variable a number. A column needs a variable of the body. -/
def lowered (columns : List String) (body : List Value) : Reply :=
  let names := (mentioned body).eraseDups
  match atoms names body with
  | .inl r => r
  | .inr as => bif columns.all (· ∈ names) then
      .value (.pattern (.body ⟨columns, columns.map names.idxOf, names.length, as⟩))
    else .fails "unbound output"

/-- The columns that arguments such as `?x, ?y` name, if all are visible and none
comes twice. -/
def columns (visible : List String) (args : List Value) : Reply ⊕ List String :=
  match args.mapM fun | .variable x => some x | _ => none with
  | none => .inl .ask
  | some names => bif names.eraseDups.length == names.length && names.all (· ∈ visible)
    then .inr names else .inl (.fails "no such column, or a column twice")

def covered : List Value → Option (List String)
  | [] => some []
  | .iri p :: rest => (covered rest).map (p :: ·)
  | _ => none

def Value.part : Value → Reply ⊕ Part
  | .iri s => .inr (.name s)
  | .variable x => .inr (.var x)
  | v => .inl <| bif v.inert then .fails "expected an IRI or a bare logical variable" else .ask

def template : Value → Reply ⊕ (Part × Part × Part)
  | .list [s, p, o] => match s.part, p.part, o.part with
    | .inr s, .inr p, .inr o => .inr (s, p, o)
    | .inl r, _, _ | _, .inl r, _ | _, _, .inl r => .inl r
  | .list _ => .inl (.fails "expected [subject, predicate, object]")
  | v => .inl <| bif v.inert then .fails "expected a triple template" else .ask

def templates : List Value → Reply ⊕ List (Part × Part × Part)
  | [] => .inr []
  | v :: rest => match template v with
    | .inl r => .inl r
    | .inr t => match templates rest with
      | .inl r => .inl r
      | .inr ts => .inr (t :: ts)

def Part.isVar : Part → Bool
  | .var _ => true
  | .name _ => false

def Clause.parts (t : Part × Part × Part) : List Part := [t.1, t.2.1, t.2.2]

/-- `rule(body, head)` -/
def rule (body : List Value) (head : Value) : Reply := match templates body with
  | .inl r => r
  | .inr body => match template head with
    | .inl r => r
    | .inr head =>
      bif body.isEmpty || decide (body.length > 32) then .fails "a rule requires 1..=32 premises"
      else bif (Clause.parts head).all fun p => !p.isVar || (body.flatMap Clause.parts).contains p
        then .value (.clause ⟨body, head⟩)
      else .fails "unbound head variable"

def clauses : List Value → Reply ⊕ List Clause
  | [] => .inr []
  | .clause c :: rest => match clauses rest with
    | .inl r => .inl r
    | .inr cs => .inr (c :: cs)
  | v :: _ => .inl <| bif v.inert then .fails "theory requires a list of rules" else .ask

/-- `theory(rules)` -/
def theory (items : List Value) : Reply := match clauses items with
  | .inl r => r
  | .inr cs =>
    bif decide (cs.length > 1024) then .fails "at most 1024 rules per theory"
    else bif cs.eraseDups.length == cs.length then .value (.theory cs)
    else .fails "duplicate clause in theory"

/-- A fact of a rule search: the IRIs of its subject, predicate and object. -/
abbrev Fact := String × String × String

/-- What the variables of a rule stand for. -/
abbrev Binding := List (String × String)

def Part.unify (p : Part) (iri : String) (b : Binding) : Option Binding :=
  match p with
  | .name n => if n = iri then some b else none
  | .var x => match b.lookup x with
    | some v => if v = iri then some b else none
    | none => some ((x, iri) :: b)

def unify (t : Part × Part × Part) (f : Fact) (b : Binding) : Option Binding :=
  ((t.1.unify f.1 b).bind (t.2.1.unify f.2.1)).bind (t.2.2.unify f.2.2)

/-- All ways the facts satisfy the body. `probes` is at least what Ebo counts against its budget,
and there is no answer above it. -/
def joins (facts : List Fact) (budget : Nat) :
    List (Part × Part × Part) → List Binding → Nat → Option (List Binding × Nat)
  | [], bs, probes => some (bs, probes)
  | t :: rest, bs, probes =>
    let probes := probes + bs.length * (1 + facts.length)
    bif decide (probes ≤ budget) then
      joins facts budget rest (bs.flatMap fun b => facts.filterMap (unify t · b)) probes
    else none

def Part.ground (b : Binding) : Part → String
  | .name n => n
  | .var x => (b.lookup x).getD x

/-- One round: every rule on the same facts. It also counts the matches. -/
def conclude (facts : List Fact) (budget : Nat) :
    List Clause → List Fact → Nat → Nat → Option (List Fact × Nat × Nat)
  | [], heads, probes, matched => some (heads, probes, matched)
  | c :: rest, heads, probes, matched => match joins facts budget c.body [[]] probes with
    | none => none
    | some (bs, probes) =>
      let heads := bs.foldl (fun heads b =>
        let f := (c.head.1.ground b, c.head.2.1.ground b, c.head.2.2.ground b)
        bif facts.contains f || heads.contains f then heads else heads ++ [f]) heads
      conclude facts budget rest heads probes (matched + bs.length)

/-- Apply the rules until nothing new appears. No answer if Ebo might reach a limit first. -/
def closure (rules : List Clause) (budget : Nat) :
    Nat → List Fact → Nat → Nat → Option (List Fact)
  | 0, _, _, _ => none
  | rounds + 1, facts, probes, matched =>
    match conclude facts budget rules [] probes matched with
    | none => none
    | some (heads, probes, matched) =>
      bif decide (matched ≤ 16384 ∧ facts.length + heads.length ≤ 16384) then
        bif heads.isEmpty then some facts
        else closure rules budget rounds (facts ++ heads) probes matched
      else none

def assertions : Rdf.Graph → Option (List Fact)
  | [] => some []
  | ⟨.iri s, p, .iri o⟩ :: rest => (assertions rest).map ((s, p, o) :: ·)
  | _ => none

/-- `derive(snapshot, theory)`, with Ebo's budget of probes. -/
def derive (g : Rdf.Graph) (rules : List Clause) (budget : Int) : Reply :=
  match assertions g.distinct with
  | none => .fails "rule inference requires IRI triples"
  | some given =>
    bif decide (budget > 10000000) then .fails "rule search input exceeds limits"
    else bif decide (budget < 0 ∨ given.length > 16384) then .ask
    else match closure rules budget.toNat 16385 given 0 0 with
      | some facts => .value (.derivation (facts.map fun f => ⟨.iri f.1, f.2.1, .iri f.2.2⟩))
      | none => .ask

/-- A plain value as a kind and a text, to compare two of them. -/
def Value.key? : Value → Option (Nat × Int × String)
  | .int n => some (0, n, "")
  | .str s => some (1, 0, s)
  | .bool b => some (2, if b then 1 else 0, "")
  | .iri s => some (3, 0, s)
  | _ => none

/-- A value that `position` compares here. -/
def Value.key : Value → Bool
  | .int _ | .str _ | .bool _ | .iri _ => true
  | _ => false

/-- `position(list, key)`: where the key first is. -/
def position (items : List Value) (key : Value) : Reply :=
  bif !(key.key && items.all Value.key) then .ask
  else match items.findIdx? (fun v => decide (v.key? = key.key?)) with
    | some i => .value (.int i)
    | none => .fails "missing ordered key"

/-- `format`: texts and whole numbers, one after another. -/
def format : List Value → String → Reply
  | [], done => .value (.str done)
  | .str s :: rest, done => format rest (done ++ s)
  | .int n :: rest, done => format rest (done ++ toString n)
  | v :: _, _ => match v with
    | .bool _ | .iri _ | .list _ | .record _ | .tuple _ => .fails "format expects strings and numbers"
    | _ => .ask

def profile : String → Option (List Infer.Rule)
  | "infer:subclass" => some Infer.subclass
  | "infer:rdfs" | "infer:rdfsClosure" => some Infer.rdfsClosure
  | "infer:owlRL" => some Infer.owlRL
  | _ => none

/-- `snapshot(graph, infer: name)` -/
def infer (g : Rdf.Graph) (name : String) : Reply :=
  bif name == "infer:none" then .value (.snapshot g (.only []))
  else match profile name with
  | none => .ask
  | some rules => match Infer.closure rules 4097 g.distinct 0 with
    | .inr facts => .value (.inferred facts)
    | .inl r => r

/-- Whether two keys are of one kind that Ebo orders here: whole numbers, texts,
booleans or names. -/
def oneKind : List Value → Bool
  | [] => true
  | .int _ :: rest => rest.all fun v => match v with | .int _ => true | _ => false
  | .str _ :: rest => rest.all fun v => match v with | .str _ => true | _ => false
  | .bool _ :: rest => rest.all fun v => match v with | .bool _ => true | _ => false
  | .iri _ :: rest => rest.all fun v => match v with | .iri _ => true | _ => false
  | _ => false

/-- How RDF keys are ordered: by their spelling, also for numbers. -/
def Value.spelling : Value → String
  | .int n => toString n
  | .str s => s
  | .bool b => if b then "true" else "false"
  | .iri s => s
  | _ => ""

/-- Put `x` before the first item that is not below it. Sorting by these insertions
keeps the order of equal items, and the kernel can run it. -/
def insertBy {α : Type} (le : α → α → Bool) (x : α) : List α → List α
  | [] => [x]
  | y :: rest => bif le x y then x :: y :: rest else y :: insertBy le x rest

def sortBy {α : Type} (le : α → α → Bool) (items : List α) : List α :=
  items.foldr (insertBy le) []

/-- `uniqueKeys(items)` -/
def uniqueKeys (items : List Value) : Reply :=
  bif !oneKind items then .ask
  else
    let sorted := sortBy (fun a b => decide (a.spelling ≤ b.spelling)) items
    .value <| .list <| sorted.foldr (init := []) fun v kept => match kept with
      | u :: _ => bif v.spelling == u.spelling then kept else v :: kept
      | [] => [v]

/-- `sortOrder(keys)`: the places of the keys from the least up. Equal keys keep
their order. Numbers are ordered by value here. -/
def sortOrder (keys : List Value) : Reply :=
  bif !oneKind keys then .ask
  else
    let le (a b : Value) : Bool := match a, b with
      | .int m, .int n => decide (m ≤ n)
      | .str x, .str y => decide (x ≤ y)
      | _, _ => true
    match keys with
    | .int _ :: _ | .str _ :: _ | [] =>
      .value <| .list <| (sortBy (fun a b => le a.1 b.1) keys.zipIdx).map fun a => .int a.2
    | _ => .ask

/-- The value of a field in each record, with the record. -/
def fieldKeys (field : String) : List Value → Reply ⊕ List (Value × Value)
  | [] => .inr []
  | .record fs :: rest => match fs.lookup field with
    | none => .inl (.fails "missing key")
    | some k => match fieldKeys field rest with
      | .inl r => .inl r
      | .inr found => .inr ((k, .record fs) :: found)
  | v :: _ => .inl <| bif v.inert then .fails "expected record" else .ask

/-- `groupByKey` and `indexByKey`: the records of each key, with the keys in order. -/
def byKey (one : Bool) (items : List Value) (field : String) : Reply :=
  match fieldKeys field items with
  | .inl r => r
  | .inr found => match uniqueKeys (found.map (·.1)) with
    | .value (.list keys) =>
      let group (k : Value) := found.filterMap fun p =>
        bif p.1.spelling == k.spelling then some p.2 else none
      bif !one then
        .value <| .list <| keys.map fun k => .record [("items", .list (group k)), ("key", k)]
      else bif keys.length != found.length then .fails "duplicate key"
      else .value <| .list <| keys.map fun k =>
        .record [("key", k), ("value", (group k).headD k)]
    | r => r

def joinLists : List Value → List Value → Reply
  | [], done => .value (.list done)
  | .list items :: rest, done => joinLists rest (done ++ items)
  | v :: _, _ => bif v.inert then .fails "expected only lists" else .ask

def joinTexts : List Value → String → Reply
  | [], done => .value (.str done)
  | .str t :: rest, done => joinTexts rest (done ++ t)
  | v :: _, _ => bif v.inert then .fails "concat requires strings" else .ask

/-- `concat` of lists or of texts. Tensors and other parts are not defined here. -/
def concat : List Value → Reply
  | .list items :: rest => joinLists rest items
  | .str t :: rest => joinTexts rest t
  | [] => .value (.str "")
  | .int _ :: _ | .bool _ :: _ => .fails "concat requires strings"
  | _ => .ask

/-- `at(list, index)` -/
def itemAt (items : List Value) (i : Int) : Reply :=
  bif decide (i < 0) then .fails "expected a nonnegative integer"
  else match items[i.toNat]? with
    | some v => .value v
    | none => .fails "list index out of bounds"

/-! Text. Only ASCII texts have a case and spaces here: Unicode's rules are not
defined. -/

def ascii (cs : List Char) : Bool := cs.all fun c => decide (c.toNat < 128)

def space (c : Char) : Bool := c == ' ' || decide (9 ≤ c.toNat ∧ c.toNat ≤ 13)

def trimmed (cs : List Char) : List Char :=
  (cs.dropWhile space).reverse.dropWhile space |>.reverse

def textMap (f : List Char → List Char) (x : String) : Reply :=
  bif ascii x.data then .value (.str ⟨f x.data⟩) else .ask

/-- The pieces of a text between the places of `sep`, from the left. `skip` counts
the characters of a separator still to pass. -/
def pieces (sep : List Char) : List Char → Nat → List Char → List String
  | [], _, done => [⟨done.reverse⟩]
  | _ :: rest, skip + 1, done => pieces sep rest skip done
  | c :: rest, 0, done =>
    bif sep.isPrefixOf (c :: rest) then
      ⟨done.reverse⟩ :: pieces sep rest (sep.length - 1) []
    else pieces sep rest 0 (c :: done)

def split (x sep : String) : Reply :=
  bif sep.data.isEmpty then .ask
  else .value (.list ((pieces sep.data x.data 0 []).map .str))

def texts : List Value → Reply ⊕ List String
  | [] => .inr []
  | .str t :: rest => match texts rest with
    | .inl r => .inl r
    | .inr ts => .inr (t :: ts)
  | v :: _ => .inl <| bif v.inert then .fails "expected text" else .ask

def joinedText (sep : String) : List String → String
  | [] => ""
  | [t] => t
  | t :: rest => t ++ sep ++ joinedText sep rest

def joinWith (items : List Value) (sep : String) : Reply := match texts items with
  | .inl r => r
  | .inr ts => .value (.str (joinedText sep ts))

def replace (x before after : String) : Reply :=
  bif before.data.isEmpty then .ask
  else .value (.str (joinedText after (pieces before.data x.data 0 [])))

def words (x : String) : Reply :=
  bif !ascii x.data then .ask
  else
    let cut := x.data.foldr (init := [[]]) fun c done => match done with
      | w :: ws => bif space c then [] :: w :: ws else (c :: w) :: ws
      | [] => [[c]]
    .value (.list ((cut.filter (!·.isEmpty)).map fun w => .str ⟨w⟩))

def digitsValue : List Char → Nat → Option Nat
  | [], n => some n
  | c :: rest, n =>
    bif c.isDigit then digitsValue rest (n * 10 + (c.toNat - 48)) else none

/-- `parseInt`: a signed whole number of 64 bits. -/
def parseInt (x : String) : Reply :=
  let (minus, digits) := match x.data with
    | '-' :: rest => (true, rest)
    | '+' :: rest => (false, rest)
    | all => (false, all)
  match bif digits.isEmpty then none else digitsValue digits 0 with
  | none => .fails "invalid signed integer"
  | some n =>
    let v : Int := if minus then -(n : Int) else (n : Int)
    bif decide (-9223372036854775808 ≤ v ∧ v ≤ 9223372036854775807) then .value (.int v)
    else .fails "invalid signed integer"

def noBlank : Rdf.Term → Bool
  | .blank _ => false
  | .quoted s _ o => noBlank s && noBlank o
  | _ => true

/-- `isomorphic` of two graphs without blank nodes: they have the same triples. -/
def isomorphic (g h : Rdf.Graph) : Reply :=
  bif (g ++ h).all fun t => noBlank t.s && noBlank t.o then .value (.bool (g.same h)) else .ask

/-- `lines`: the pieces between line feeds, without the carriage return before one. -/
def lines (x : String) : Reply :=
  let all := pieces ['\n'] x.data 0 []
  let cut (t : String) : String :=
    match t.data.reverse with
    | '\r' :: rest => ⟨rest.reverse⟩
    | _ => t
  let ended := all.dropLast.map cut
  .value (.list ((match all.getLast? with
    | some last => bif last.data.isEmpty then ended else ended ++ [last]
    | none => ended).map .str))

/-! CSV without quotes. A text that needs quoting is not defined here. -/

def bare (cs : List Char) : Bool := cs.all fun c => c != '"' && c != '\r' && c != '\n'

/-- `parseCsv`: the rows of a text, empty lines skipped. All rows are equally long. -/
def parseCsv (x : String) : Reply :=
  bif x.data.any (fun c => c == '"' || c == '\ufeff') then .ask
  else
    let rows := (pieces ['\n'] (x.data.map fun c => if c == '\r' then '\n' else c) 0 []).filter
      (!·.data.isEmpty)
    let cells := rows.map fun r => pieces [','] r.data 0 []
    bif decide (cells.length > 65536) then .ask
    else bif cells.all (fun r => r.length == (cells.headD []).length) then
      .value (.list (cells.map fun r => .list (r.map .str)))
    else .fails "CSV rows of different lengths"

def csvRows : List Value → Option (List (List String))
  | [] => some []
  | .list items :: rest => match texts items, csvRows rest with
    | .inr row, some rows => some (row :: rows)
    | _, _ => none
  | _ => none

/-- `toCsv`: defined when no field needs quoting and the rows are equally long. -/
def toCsv (items : List Value) : Reply := match csvRows items with
  | none => .ask
  | some rows =>
    let plain (row : List String) : Bool :=
      !row.isEmpty && row != [""] && row.all fun f => bare f.data && !f.data.contains ','
    bif rows.all (fun r => plain r && r.length == (rows.headD []).length) then
      .value (.str (String.join (rows.map fun r => joinedText "," r ++ "\n")))
    else .ask

/-- `gcd` and `lcm` of two whole numbers that are not negative and fit 64 bits. -/
def divisors (least : Bool) (a b : Int) : Reply :=
  bif decide (a < 0 ∨ b < 0 ∨ a > 9223372036854775807 ∨ b > 9223372036854775807) then .ask
  else
    let n : Nat := if least then Nat.lcm a.toNat b.toNat else Nat.gcd a.toNat b.toNat
    bif decide (n > 9223372036854775807) then .ask else .value (.int n)

def codepoints (x : String) : Reply :=
  bif decide (x.data.length > 65536) then .ask
  else .value (.list (x.data.map fun c => .int c.toNat))

/-! JSON. `null` is a value of its own, kept apart from every other. -/

def nullValue : Value := .std "urn:ebo:json:null"

def jsonChar (c : Char) : List Char :=
  if c == '"' then ['\\', '"']
  else if c == '\\' then ['\\', '\\']
  else if c == '\n' then ['\\', 'n']
  else if c == '\r' then ['\\', 'r']
  else if c == '\t' then ['\\', 't']
  else if c.toNat == 8 then ['\\', 'b']
  else if c.toNat == 12 then ['\\', 'f']
  else if c.toNat < 32 then
    ['\\', 'u', '0', '0', if c.toNat < 16 then '0' else '1', Nat.digitChar (c.toNat % 16)]
  else [c]

def jsonText (t : String) : String := ⟨'"' :: t.data.flatMap jsonChar ++ ['"']⟩

/-- `toJson` of whole numbers, texts, booleans, `null`, lists and records. -/
def writeJson : Nat → Value → Option String
  | 0, _ => none
  | d + 1, v => match v with
    | .int n => some (toString n)
    | .str t => some (jsonText t)
    | .bool b => some (if b then "true" else "false")
    | .std s => bif s == "urn:ebo:json:null" then some "null" else none
    | .list items => (items.mapM (writeJson d)).map fun ts => "[" ++ joinedText "," ts ++ "]"
    | .record fields =>
      ((sortBy (fun a b => decide (a.1 ≤ b.1)) fields).mapM fun f =>
          (writeJson d f.2).map fun t => jsonText f.1 ++ ":" ++ t).map
        fun ts => "{" ++ joinedText "," ts ++ "}"
    | _ => none

def kindOfJson : Value → Option String
  | .int _ => some "integer"
  | .str _ => some "string"
  | .bool _ => some "boolean"
  | .list _ => some "array"
  | .record _ => some "object"
  | .std s => bif s == "urn:ebo:json:null" then some "null" else none
  | _ => none

def said : Option String → Reply
  | some t => .value (.str t)
  | none => .ask

/-- A whole number or a fraction as a numerator and a denominator. -/
def asRatio : Value → Option (Int × Nat)
  | .int n => some (n, 1)
  | .frac n d => some (n, d)
  | _ => none

def exactNumbers : List Value → Reply ⊕ List (Value × Int × Nat)
  | [] => .inr []
  | v :: rest => match asRatio v with
    | none => .inl <| match v with
      | .str _ | .bool _ => .fails "expected an exact rational"
      | _ => .ask
    | some r => match exactNumbers rest with
      | .inl e => .inl e
      | .inr rs => .inr ((v, r) :: rs)

/-- `max` or `min` of whole numbers and fractions. -/
def extreme (largest : Bool) (items : List Value) : Reply := match exactNumbers items with
  | .inl r => r
  | .inr [] => .ask
  | .inr (first :: rest) =>
    let less (a b : Value × Int × Nat) : Bool := decide (a.2.1 * b.2.2 < b.2.1 * a.2.2)
    .value (rest.foldl (init := first) fun best next =>
      bif (if largest then less best next else less next best) then next else best).1

def floor (v : Value) : Reply := match asRatio v with
  | some (n, d) => .value (.int (Int.fdiv n d))
  | none => .ask

/-! Maps. The keys of one map are of one kind, ordered by their spelling. -/

def mapKey (k : Value) : Bool := oneKind [k]

def putInto (k v : Value) : List (Value × Value) → List (Value × Value)
  | [] => [(k, v)]
  | (j, w) :: rest =>
    bif j.spelling == k.spelling then (k, v) :: rest
    else bif decide (k.spelling ≤ j.spelling) then (k, v) :: (j, w) :: rest
    else (j, w) :: putInto k v rest

/-- Run `then_` if the key can stand beside the keys of the map. -/
def keyed (es : List (Value × Value)) (k : Value) (then_ : Reply) : Reply :=
  bif oneKind (k :: es.map (·.1)) then then_ else .ask

def found : Option Value → Value
  | some v => .record [("tag", .str "Some"), ("value", v)]
  | none => .record [("tag", .str "None")]

def atKey (es : List (Value × Value)) (k : Value) : Option Value :=
  (es.find? fun e => e.1.spelling == k.spelling).map (·.2)

def entry (k v : Value) : Value := .record [("key", k), ("value", v)]

/-- The value of an RDF term, for the terms that have a plain one. -/
def plainTerm : Rdf.Term → Option Value
  | .iri s => some (.iri s)
  | .literal (.typed text datatype) =>
    bif datatype == "http://www.w3.org/2001/XMLSchema#string" then some (.str text)
    else bif datatype == "http://www.w3.org/2001/XMLSchema#integer" then
      match text.data with
      | [] => none
      | cs => (digitsValue cs 0).bind fun n => bif toString n == text then some (.int n) else none
    else none
  | _ => none

/-- `rowRecords(rows)`: each answer with the number of its witnesses. Only names
are turned into values here. -/
def rowRecords (r : Rdf.Rows) : Reply :=
  let names : List String := r.columns.map fun c => ⟨c.data.dropWhile (· == '?')⟩
  match r.keys.mapM fun k => (k.mapM plainTerm).map fun vs =>
      Value.record [("fields", .record (names.zip vs)),
        ("witnesses", .int (r.bag.filter fun j => decide (j = k)).length)] with
  | some out => .value (.list out)
  | none => .ask

/-- `variant(schema, tag, value)`: the value must have the type of its tag. -/
def variant (schema : Value) (tag : String) (v : Value) : Reply :=
  match schema with
  | .record types => match field types tag with
    | none => .fails "unknown variant tag"
    | some t => match hasType 64 t v with
      | some true => .value (.record [("tag", .str tag), ("value", v)])
      | some false => .fails "wrong type"
      | none => .ask
  | _ => .ask

/-- `unique(path)`: the one value that the path reaches. -/
def single (ns : List Rdf.Term) : Reply := match ns with
  | [n] => match plainTerm n with
    | some v => .value v
    | none => .ask
  | _ => .fails "unique requires one endpoint"

/-- The functions of `std::logic`. -/
def logic (iri : String) (args : List Value) : Reply :=
  match iri, args with
  | "urn:ebo:std:rdf#snapshot(infer)", [.graph g, .str name] => infer g name
  | "urn:ebo:std:rdf#match", [.inferred g, .pattern p] =>
    bif p.settled (.only []) then .value (.rows (p.rows g)) else .ask
  | "urn:ebo:std:collections#position", [.list items, key] => position items key
  | "urn:ebo:std:collections#uniqueKeys", [.list items] => uniqueKeys items
  | "urn:ebo:std:collections#sortOrder", [.list keys] => sortOrder keys
  | "urn:ebo:std:collections#groupByKey", [.list items, .str field] => byKey false items field
  | "urn:ebo:std:collections#indexByKey", [.list items, .str field] => byKey true items field
  | "urn:ebo:std:collections#concat", parts => concat parts
  | "urn:ebo:std:collections#at", [.list items, .int i] => itemAt items i
  | "urn:ebo:std:rdf#add", [.snapshot g (.only []), .graph h] =>
    .value (.snapshot (g.distinct.union h.distinct) (.only []))
  | "urn:ebo:std:rdf#remove", [.snapshot g (.only []), .graph h] =>
    .value (.snapshot (g.distinct.minus h) (.only []))
  | "urn:ebo:std:rdf#asserted", [.snapshot g (.only [])] => .value (.graph g.distinct)
  | "urn:ebo:std:rdf#isomorphic", [.graph g, .graph h] => isomorphic g h
  | "urn:ebo:std:rdf#unique", [.path _ ns] => single ns
  | "urn:ebo:std:rdf#otherwise", [.path _ ns, other] => match ns with
    | [] => .value other
    | _ => single ns
  | "urn:ebo:std:prelude#variant", [schema, .str tag, v] => variant schema tag v
  | "urn:ebo:std:collections#emptyMap", [] => .value (.map [])
  | "urn:ebo:std:collections#put", [.map es, k, v] => keyed es k (.value (.map (putInto k v es)))
  | "urn:ebo:std:collections#drop", [.map es, k] => keyed es k (.value (.map (es.filter fun e => e.1.spelling != k.spelling)))
  | "urn:ebo:std:collections#get", [.map es, k] => keyed es k (.value (found (atKey es k)))
  | "urn:ebo:std:collections#get", [.record fields, .str name] => .value (found (fields.lookup name))
  | "urn:ebo:std:collections#entries", [.map es] => .value (.list (es.map fun e => entry e.1 e.2))
  | "urn:ebo:std:collections#entries", [.record fields] => .value (.list
    ((sortBy (fun a b => decide (a.1 ≤ b.1)) fields).map fun f => entry (.str f.1) f.2))
  | "urn:ebo:std:collections#rowRecords", [.rows r] => rowRecords r
  | "urn:ebo:std:math#max", [.list items] => extreme true items
  | "urn:ebo:std:math#max", [a, b] => extreme true [a, b]
  | "urn:ebo:std:math#min", [.list items] => extreme false items
  | "urn:ebo:std:math#min", [a, b] => extreme false [a, b]
  | "urn:ebo:std:math#floor", [v] => floor v
  | "urn:ebo:std:json#null", [] => .value nullValue
  | "urn:ebo:std:json#toJson", [v] => said (writeJson 100 v)
  | "urn:ebo:std:json#jsonKind", [v] => said (kindOfJson v)
  | "urn:ebo:std:json#isNull", [v] => match kindOfJson v with
    | some k => .value (.bool (k == "null"))
    | none => .ask
  | "urn:ebo:std:text#lines", [.str x] => lines x
  | "urn:ebo:std:csv#parseCsv", [.str x] => parseCsv x
  | "urn:ebo:std:csv#toCsv", [.list rows] => toCsv rows
  | "urn:ebo:std:math#gcd", [.int a, .int b] => divisors false a b
  | "urn:ebo:std:math#lcm", [.int a, .int b] => divisors true a b
  | "urn:ebo:std:text#codepoints", [.str x] => codepoints x
  | "urn:ebo:std:text#trim", [.str x] => textMap trimmed x
  | "urn:ebo:std:text#upper", [.str x] => textMap (·.map Char.toUpper) x
  | "urn:ebo:std:text#lower", [.str x] => textMap (·.map Char.toLower) x
  | "urn:ebo:std:text#words", [.str x] => words x
  | "urn:ebo:std:text#split", [.str x, .str sep] => split x sep
  | "urn:ebo:std:text#join", [.list items, .str sep] => joinWith items sep
  | "urn:ebo:std:text#replace", [.str x, .str before, .str after] => replace x before after
  | "urn:ebo:std:text#parseInt", [.str x] => parseInt x
  | "urn:ebo:std:text#format", part :: parts => format (part :: parts) ""
  | "urn:ebo:std:logic#rule", [.list body, head] => rule body head
  | "urn:ebo:std:logic#theory", [.list items] => theory items
  | "urn:ebo:std:logic#derive", [.snapshot g _, .theory rs] =>
    derive g rs 1000000
  | "urn:ebo:std:logic#derive(budget)", [.snapshot g _, .theory rs, .int budget] =>
    derive g rs budget
  | "urn:ebo:std:logic#conclusions", [.derivation g] =>
    .value (.graph g)
  | _, _ => .ask

/-- The standard functions of graphs, patterns and rows, and then those of tensors. The name lists the
named arguments, which follow the others. -/
def relational (iri : String) (args : List Value) : Reply :=
  match iri, args with
  | "urn:ebo:std:rdf#snapshot", [.graph g] => .value (.snapshot g (.only []))
  | "urn:ebo:std:rdf#snapshot(complete)", [.graph g, .bool b] =>
    .value (.snapshot g (bif b then .all else .only []))
  | "urn:ebo:std:rdf#snapshot(complete)", [.graph g, .list ps] => match covered ps with
    | some ps => .value (.snapshot g (.only ps))
    | none => .ask
  | "urn:ebo:std:rdf#match", [.graph g, .pattern p] =>
    bif p.settled (.only []) then .value (.rows (p.rows g)) else .ask
  | "urn:ebo:std:rdf#match", [.snapshot g c, .pattern p] =>
    bif p.settled c then .value (.rows (p.rows g)) else .ask
  | "urn:ebo:std:rdf#project", .pattern p :: names => match columns p.columns names with
    | .inr names => .value (.pattern (.project names p))
    | .inl r => r
  | "urn:ebo:std:rdf#project", .rows r :: names => match columns r.columns names with
    | .inr names => .value (.rows (r.project names))
    | .inl r => r
  | "urn:ebo:std:rdf#atLeast(by,distinct)", [.pattern p, .int n, by_, .variable d] =>
    let by_ := match by_ with | .list names => names | v => [v]
    match columns p.columns by_, columns p.columns [.variable d] with
    | .inr by_, .inr _ => bif decide (n ≤ 0) then .fails "expected a positive threshold"
      else .value (.pattern (.atLeast n.toNat by_ d p))
    | .inl r, _ | _, .inl r => r
  | iri, args => match logic iri args with
    | .ask => Dense.function iri args
    | r => r

/-- Evaluate a list of things from left to right. -/
def all {α : Type} (f : α → Outcome) : List α → (List Value → Outcome) → Outcome
  | [], k => k []
  | a :: rest, k => (f a).bind fun v => all f rest fun vs => k (v :: vs)

/-- Join the lists that `f` gives for each item. -/
def joined (h : Host) (f : Value → Outcome) : List Value → List Value → Outcome
  | [], done => .ok (.list done)
  | a :: rest, done => (f a).bind fun
    | .list items => joined h f rest (done ++ items)
    | v => h.call "for" [v]

/-- `iterate`: `f` gets the last answer and the number of steps before it. -/
def repeated (f : Value → Value → Outcome) (steps : Nat) : Nat → Value → Outcome
  | 0, v => .ok v
  | left + 1, v => (f v (.int (steps - (left + 1) : Nat))).bind (repeated f steps left)

/-- The standard functions that this file defines. Ebo evaluates all of their
arguments. For any other function it does not say whether that happens. -/
def defined : List String :=
  ["urn:ebo:std:collections#count", "urn:ebo:std:collections#map",
    "urn:ebo:std:collections#iterate", "urn:ebo:std:rdf#snapshot",
    "urn:ebo:std:rdf#snapshot(complete)", "urn:ebo:std:rdf#match", "urn:ebo:std:rdf#project",
    "urn:ebo:std:rdf#atLeast(by,distinct)", "urn:ebo:std:logic#rule",
    "urn:ebo:std:logic#theory", "urn:ebo:std:logic#derive", "urn:ebo:std:logic#derive(budget)",
    "urn:ebo:std:logic#conclusions", "urn:ebo:std:collections#position",
    "urn:ebo:std:text#format", "urn:ebo:std:rdf#snapshot(infer)",
    "urn:ebo:std:collections#uniqueKeys", "urn:ebo:std:collections#sortOrder",
    "urn:ebo:std:collections#groupByKey", "urn:ebo:std:collections#indexByKey",
    "urn:ebo:std:collections#concat", "urn:ebo:std:collections#at",
    "urn:ebo:std:rdf#add", "urn:ebo:std:rdf#remove", "urn:ebo:std:rdf#asserted",
    "urn:ebo:std:rdf#isomorphic",
    "urn:ebo:std:rdf#unique", "urn:ebo:std:rdf#otherwise",
    "urn:ebo:std:prelude#variant", "urn:ebo:std:prelude#caseOf",
    "urn:ebo:std:collections#emptyMap", "urn:ebo:std:collections#put", "urn:ebo:std:collections#drop", "urn:ebo:std:collections#get", "urn:ebo:std:collections#entries", "urn:ebo:std:collections#rowRecords",
    "urn:ebo:std:math#max", "urn:ebo:std:math#min", "urn:ebo:std:math#floor",
    "urn:ebo:std:json#null", "urn:ebo:std:json#toJson", "urn:ebo:std:json#jsonKind", "urn:ebo:std:json#isNull",
    "urn:ebo:std:text#lines", "urn:ebo:std:csv#parseCsv", "urn:ebo:std:csv#toCsv", "urn:ebo:std:math#gcd", "urn:ebo:std:math#lcm", "urn:ebo:std:text#codepoints",
    "urn:ebo:std:text#trim", "urn:ebo:std:text#upper", "urn:ebo:std:text#lower", "urn:ebo:std:text#words", "urn:ebo:std:text#split", "urn:ebo:std:text#join", "urn:ebo:std:text#replace", "urn:ebo:std:text#parseInt"] ++ Dense.names

/-- `sum` of a list adds its items to 0 from left to right. -/
def total : List Value → Value → Reply
  | [], sum => .value sum
  | .tensor _ :: _, _ => .ask
  | x :: rest, sum => match binary .add sum x with
    | .value sum => total rest sum
    | r => r

/-- Whether the handlers have the labels of the schema and no others. -/
def covers (schema : Value) (handlers : List (String × Value)) : Bool :=
  match schema with
  | .record types => types.length == handlers.length &&
      types.all fun t => handlers.any fun h => h.1 == t.1
  | _ => false

/-- Standard functions. `f` calls a function value. -/
def standard (h : Host) (f : Value → List Value → Outcome) (iri : String)
    (args : List Value) : Outcome :=
  match iri, args with
  | "urn:ebo:std:math#sum", [.list items] => Reply.outcome h iri args (total items (.int 0))
  | "urn:ebo:std:collections#count", [v] => Reply.outcome h iri args <| match v with
    | .list items => .value (.int items.length)
    | .rows r => .value (.int r.keys.length)
    | .path _ ns => .value (.int ns.length)
    | .graph g => .value (.int g.length)
    | .tensor ⟨_, d :: _, _⟩ => .value (.int d)
    | v => .need "a list" v.inert
  | "urn:ebo:std:collections#map", [g, v] => match v with
    | .list items => all (fun v => f g [v]) items fun vs => .ok (.list vs)
    | v => Reply.outcome h iri args (.need "a list" v.simple)
  | "urn:ebo:std:collections#iterate", [v, n, g] => match n, g with
    | .int (.ofNat steps), .function [_, _] _ _ => repeated (fun v i => f g [v, i]) steps steps v
    | .int _, .function .. => .failed "iterate needs a count and a function of two arguments"
    | n, g => Reply.outcome h iri args (.need "a count and a function" (n.inert && g.inert))
  | "urn:ebo:std:prelude#caseOf", [schema, .record item, .record handlers] =>
    match item.lookup "tag", item.lookup "value" with
    | some (.str tag), some payload => match variant schema tag payload with
      | .value _ => match handlers.lookup tag with
        | some handler => match covers schema handlers with
          | true => f handler [payload]
          | false => .failed "handlers do not match the schema"
        | none => .failed "handlers do not match the schema"
      | r => Reply.outcome h iri args r
    | _, _ => Reply.outcome h iri args .ask
  | iri, args => Reply.outcome h iri args (relational iri args)

/-- Call a value. `ev` evaluates with one step less. -/
def apply (h : Host) (ev : Env → Expr → Outcome) (f : Value) (args : List Value) : Outcome :=
  match f with
  | .function params body env =>
    bif params.length == args.length then ev (.values (params.zip args) :: env) body
    else .failed "wrong number of arguments"
  | f => Reply.outcome h "call" (f :: args) (.need "a function"
    (match f with | .list _ => true | f => f.simple))

/-- Whether an environment is that of a file or of blocks in it, and not of a
call. Such code runs once. -/
def Env.once : Env → Bool
  | [] => true
  | .defs _ :: rest => once rest
  | .values _ :: _ => false

def Rdf.Term.closed : Rdf.Term → Bool
  | .blank _ => false
  | .quoted s _ o => s.closed && o.closed
  | _ => true

/-- The value that a declared type accepts, which is a new tensor for a list
with a tensor type. `ev` evaluates the type, and `other` is for what this file
cannot tell. -/
def declared (ev : Env → Expr → Outcome) (env : Env) (type : Expr) (v : Value)
    (other : Outcome) : Outcome :=
  let tensor (s : String) (keys : List Value) : Outcome :=
    match Dense.dtype s, lengths keys with
    | some t, some shape => match shaped t shape v with
      | .value w => .ok w
      | .fails why => .failed why
      | .ask => other
    | _, _ => other
  let whole : Outcome := (ev env type).bind fun t => match hasType 64 t v with
    | some true => .ok v
    | some false => .failed "wrong type"
    | none => other
  match type with
  | .index (.std s) key => bif (Dense.dtype s).isSome then
      (ev env key).bind fun k => tensor s [k]
    else whole
  | .items (.std s) keys => bif (Dense.dtype s).isSome then all (ev env) keys (tensor s)
    else whole
  | _ => whole

/-- The parts of `if(condition, then, else)`, which Ebo evaluates like a choice. -/
def chosen (iri : String) : List Expr → Option (Expr × Expr × Expr)
  | [c, a, b] => bif iri == "urn:ebo:std:prelude#if" then some (c, a, b) else none
  | _ => none

/-- The parts of `require(condition, value)`: the value is evaluated only if the
condition holds. The last part is what a refusal says. -/
def required (iri : String) : List Expr → Option (Expr × Expr × String)
  | [c, a] => bif iri == "urn:ebo:std:prelude#require" then some (c, a, "precondition failed")
      else none
  | [c, a, .str why] =>
    bif iri == "urn:ebo:std:prelude#require(message)" then some (c, a, why) else none
  | _ => none

def evalWith (h : Host) (ev : Env → Expr → Outcome) (env : Env) (e : Expr) : Outcome :=
  match e with
  | .int n => .ok (.int n)
  | .decimal s => (Dense.literal s).outcome h s!"the number {s}" []
  | .str s => .ok (.str s)
  | .bool b => .ok (.bool b)
  | .iri s => .ok (.iri s)
  | .std s => .ok (.std s)
  | .name id => match find env id with
    | some (.value v) => .ok v
    | some (.code e env) => ev env e
    | none => h.eval env (.name id)
  | .member e name => (ev env e).bind fun v => (member name v).outcome h s!"::{name}" [v]
  | .step e name iri =>
    (ev env e).bind fun v => (stepped name iri v).outcome h s!"::{name}" [v]
  | .call f args => (ev env f).bind fun f => match f with
    | .std iri => match chosen iri args with
      | some (c, a, b) => (ev env c).bind fun
        | .bool true => ev env a
        | .bool false => ev env b
        | v => (Reply.need "a Boolean" v.inert).outcome h "if" [v]
      | none => match required iri args with
        | some (c, a, why) => (ev env c).bind fun
          | .bool true => ev env a
          | .bool false => .failed why
          | v => (bif v.inert then .fails "require expects a Boolean condition" else .ask :
              Reply).outcome h "require" [v]
        | none =>
          bif defined.contains iri then all (ev env) args (standard h (apply h ev) iri)
          else h.eval env (.call (.std iri) args)
    | f => all (ev env) args (apply h ev f)
  | .index e key => (ev env e).bind fun v => (ev env key).bind fun k =>
    (at_ v k).outcome h "index" [v, k]
  | .items e keys => (ev env e).bind fun v => all (ev env) keys fun ks =>
    (Dense.select v ks).outcome h "index" (v :: ks)
  | .not e => (ev env e).bind fun
    | .bool b => .ok (.bool !b)
    | v => (Reply.need "a Boolean" v.inert).outcome h "!" [v]
  | .neg e => (ev env e).bind fun v => (negated v).outcome h "-" [v]
  | .bin op a b => (ev env a).bind fun a =>
    bif op.logical then match decided op a with
      | some b => .ok (.bool b)
      | none => (ev env b).bind fun b => (second op a b).outcome h op.name [a, b]
    else (ev env b).bind fun b => (binary op a b).outcome h op.name [a, b]
  | .ite c a b => (ev env c).bind fun
    | .bool true => ev env a
    | .bool false => ev env b
    | v => (Reply.need "a Boolean" v.inert).outcome h "if" [v]
  | .lam params body => .ok (.function params body env)
  | .block defs body => ev (.defs defs :: env) body
  | .list items => all (ev env) items fun vs => .ok (.list vs)
  | .tuple items => all (ev env) items fun vs => .ok (.tuple vs)
  | .record fields => all (fun f => ev env f.2) fields fun vs =>
    .ok (.record ((fields.map (·.1)).zip vs))
  | .each id items body => (ev env items).bind fun
    | .list items => joined h (fun v => ev (.values [(id, v)] :: env) body) items []
    | v => (Reply.need "a list" (match v with | .tuple _ => true | v => v.simple)).outcome h
      "for" [v]
  | .typed e type => (ev env e).bind fun v =>
    declared ev env type v (h.eval env (.typed e type))
  | .check id type next => match find env id with
    | some (.value v) => (declared ev env type v (h.eval env (.check id type next))).bind fun w =>
      ev (.values [(id, w)] :: env) next
    | _ => h.eval env (.check id type next)
  | .variable name => .ok (.variable name)
  | .term t => .ok (.term t)
  | .graph facts =>
    -- Each run of a graph literal makes new blank nodes.
    bif Env.once env || facts.all fun t => t.s.closed && t.o.closed then
      .ok (.graph (Rdf.Graph.distinct facts))
    else h.eval env (.graph facts)
  | .pattern columns body => all (ev env) body fun vs =>
    (lowered columns vs).outcome h "pattern" vs
  | .other kind text parts => h.eval env (.other kind text parts)

/-- What an expression evaluates to. The number bounds how deep it may go,
because an Ebo program need not end. -/
def eval (h : Host) : Nat → Env → Expr → Outcome
  | 0, _, _ => .limit
  | n + 1, env, e => evalWith h (eval h n) env e

structure Program where
  /-- The named definitions of every file. -/
  defs : List (Nat × Expr)
  /-- What the first file computes. Its expression statements are named "0",
  "1" and so on. Definitions without parameters keep their names. -/
  results : List (String × Expr)
  /-- Every other statement, such as an RDF fact. -/
  statements : List Expr

def Program.env (p : Program) : Env := [.defs p.defs]

/-- The value of the result at a place in the list. -/
def Program.answer (p : Program) (h : Host) (limit i : Nat) : Outcome :=
  match p.results[i]? with
  | some (_, e) => eval h limit p.env e
  | none => .failed "no such result"

/-- Call a definition, given by its number, on values. -/
def Program.call (p : Program) (h : Host) (limit id : Nat) (args : List Value) : Outcome :=
  (eval h limit p.env (.name id)).bind fun f => apply h (eval h limit) f args

/-! ## An answer without the host is the answer -/

/-- `b` says what `a` says, if `a` says something about the program. -/
def Outcome.le (a b : Outcome) : Prop := a.settled = true → b = a

theorem Outcome.le.refl (a : Outcome) : a.le a := fun _ => rfl

theorem le_limit (b : Outcome) : Outcome.limit.le b := fun h => nomatch h

theorem le_unknown (what : String) (b : Outcome) : (Outcome.unknown what).le b :=
  fun h => nomatch h

theorem le_bind {a b : Outcome} {f g : Value → Outcome} (h : a.le b)
    (k : ∀ v, (f v).le (g v)) : (a.bind f).le (b.bind g) := by
  cases a with
  | ok w => rw [h rfl]; exact k w
  | failed w => rw [h rfl]; exact .refl _
  | unknown => exact le_unknown _ _
  | limit => exact le_limit _

theorem le_all {α : Type} {f g : α → Outcome} (h : ∀ a, (f a).le (g a)) :
    ∀ (items : List α) {k l : List Value → Outcome}, (∀ vs, (k vs).le (l vs)) →
      (all f items k).le (all g items l)
  | [], _, _, kl => kl []
  | a :: rest, _, _, kl => le_bind (h a) fun _ => le_all h rest fun _ => kl _

theorem le_reply (h : Host) (what : String) (args : List Value) (r : Reply) :
    (r.outcome .unknown what args).le (r.outcome h what args) := by
  cases r with
  | value | fails => exact .refl _
  | ask => exact le_unknown _ _

theorem le_joined (h : Host) {f g : Value → Outcome} (fg : ∀ v, (f v).le (g v)) :
    ∀ items done, (joined .unknown f items done).le (joined h g items done)
  | [], _ => .refl _
  | a :: rest, done => le_bind (fg a) fun v => by
    cases v
    case list => exact le_joined h fg rest _
    all_goals exact le_unknown _ _

theorem le_repeated {f g : Value → Value → Outcome} (fg : ∀ v i, (f v i).le (g v i))
    (steps : Nat) : ∀ left v, (repeated f steps left v).le (repeated g steps left v)
  | 0, _ => .refl _
  | left + 1, _ => le_bind (fg _ _) (le_repeated fg steps left)

theorem le_standard (h : Host) {f g : Value → List Value → Outcome}
    (fg : ∀ v vs, (f v vs).le (g v vs)) (iri : String) (args : List Value) :
    (standard .unknown f iri args).le (standard h g iri args) := by
  unfold standard
  split
  · exact le_reply _ _ _ _
  · exact le_reply _ _ _ _
  · split
    · exact le_all (fun _ => fg _ _) _ fun _ => .refl _
    · exact le_reply _ _ _ _
  · split
    · exact le_repeated (fun _ _ => fg _ _) _ _ _
    · exact .refl _
    · exact le_reply _ _ _ _
  · repeat' split
    all_goals first | exact fg _ _ | exact le_reply _ _ _ _ | exact .refl _
  · exact le_reply _ _ _ _

theorem le_apply (h : Host) {ev ev' : Env → Expr → Outcome}
    (le : ∀ env e, (ev env e).le (ev' env e)) (f : Value) (args : List Value) :
    (apply .unknown ev f args).le (apply h ev' f args) := by
  cases f
  case function params body env =>
    simp only [apply]
    cases params.length == args.length
    · exact .refl _
    · exact le _ _
  all_goals
    simp only [apply]
    exact le_reply _ _ _ _

theorem le_declared {ev ev' : Env → Expr → Outcome} (le : ∀ env e, (ev env e).le (ev' env e))
    (env : Env) (type : Expr) (v : Value) {a b : Outcome} (other : a.le b) :
    (declared ev env type v a).le (declared ev' env type v b) := by
  have tensor : ∀ (s : String) (keys : List Value),
      (match Dense.dtype s, lengths keys with
        | some t, some shape => match shaped t shape v with
          | .value w => Outcome.ok w
          | .fails why => .failed why
          | .ask => a
        | _, _ => a).le
      (match Dense.dtype s, lengths keys with
        | some t, some shape => match shaped t shape v with
          | .value w => Outcome.ok w
          | .fails why => .failed why
          | .ask => b
        | _, _ => b) := by
    intro s keys
    split
    · split
      · exact .refl _
      · exact .refl _
      · exact other
    · exact other
  have whole : ∀ type : Expr,
      ((ev env type).bind fun t => match hasType 64 t v with
        | some true => Outcome.ok v
        | some false => .failed "wrong type"
        | none => a).le
      ((ev' env type).bind fun t => match hasType 64 t v with
        | some true => Outcome.ok v
        | some false => .failed "wrong type"
        | none => b) := by
    intro type
    refine le_bind (le _ _) fun t => ?_
    split
    · exact .refl _
    · exact .refl _
    · exact other
  unfold declared
  dsimp only
  split
  · rename_i s key
    cases (Dense.dtype s).isSome
    · exact whole _
    · exact le_bind (le _ _) fun _ => tensor _ _
  · rename_i s keys
    cases (Dense.dtype s).isSome
    · exact whole _
    · exact le_all (le _) _ fun _ => tensor _ _
  · exact whole _

theorem le_evalWith (h : Host) {ev ev' : Env → Expr → Outcome}
    (le : ∀ env e, (ev env e).le (ev' env e)) (env : Env) (e : Expr) :
    (evalWith .unknown ev env e).le (evalWith h ev' env e) := by
  cases e <;> simp only [evalWith]
  case name id =>
    cases find env id with
    | none => exact le_unknown _ _
    | some f => cases f with
      | value => exact .refl _
      | code => exact le _ _
  case member | step | neg => exact le_bind (le _ _) fun _ => le_reply _ _ _ _
  case call =>
    refine le_bind (le _ _) fun f => ?_
    split
    · cases chosen _ _ with
      | some parts =>
        refine le_bind (le _ _) fun v => ?_
        split
        · exact le _ _
        · exact le _ _
        · exact le_reply _ _ _ _
      | none =>
        cases required _ _ with
        | some parts =>
          refine le_bind (le _ _) fun v => ?_
          split
          · exact le _ _
          · exact Outcome.le.refl _
          · exact le_reply _ _ _ _
        | none =>
          cases defined.contains _
          · exact le_unknown _ _
          · exact le_all (le _) _ fun _ => le_standard h (le_apply h le) _ _
    · exact le_all (le _) _ fun _ => le_apply h le _ _
  case index => exact le_bind (le _ _) fun _ => le_bind (le _ _) fun _ => le_reply _ _ _ _
  case decimal => exact le_reply _ _ _ _
  case items => exact le_bind (le _ _) fun _ => le_all (le _) _ fun _ => le_reply _ _ _ _
  case not =>
    refine le_bind (le _ _) fun v => ?_
    split
    · exact .refl _
    · exact le_reply _ _ _ _
  case bin op a b =>
    refine le_bind (le _ _) fun a => ?_
    cases op.logical
    · exact le_bind (le _ _) fun _ => le_reply _ _ _ _
    · simp only [cond_true]
      cases decided op a with
      | some => exact .refl _
      | none => exact le_bind (le _ _) fun _ => le_reply _ _ _ _
  case ite =>
    refine le_bind (le _ _) fun v => ?_
    split
    · exact le _ _
    · exact le _ _
    · exact le_reply _ _ _ _
  case block => exact le _ _
  case list | tuple => exact le_all (le _) _ fun _ => .refl _
  case record => exact le_all (fun _ => le _ _) _ fun _ => .refl _
  case each =>
    refine le_bind (le _ _) fun v => ?_
    split
    · exact le_joined h (fun _ => le _ _) _ _
    · exact le_reply _ _ _ _
  case typed e type =>
    exact le_bind (le _ _) fun _ => le_declared le _ _ _ (le_unknown _ _)
  case check id type next =>
    split
    · exact le_bind (le_declared le _ _ _ (le_unknown _ _)) fun _ => le _ _
    · exact le_unknown _ _
  case graph facts =>
    cases (Env.once env || facts.all fun t => t.s.closed && t.o.closed)
    · exact le_unknown _ _
    · exact .refl _
  case pattern => exact le_all (le _) _ fun _ => le_reply _ _ _ _
  case other => exact le_unknown _ _
  all_goals exact .refl _

theorem le_eval (h : Host) : ∀ (n m : Nat) (_ : n ≤ m) (env : Env) (e : Expr),
    (eval .unknown n env e).le (eval h m env e)
  | 0, _, _, _, _ => le_limit _
  | n + 1, m + 1, nm, env, e =>
    le_evalWith h (le_eval h n m (Nat.le_of_succ_le_succ nm)) env e

/-- A value or an error found without help is what every host gives, and a
higher step limit does not change it. -/
theorem Program.answer_final {p : Program} {n i : Nat} {o : Outcome}
    (found : p.answer .unknown n i = o) (settled : o.settled = true) :
    ∀ (h : Host) (m : Nat), n ≤ m → p.answer h m i = o := by
  intro h m nm
  subst found
  unfold Program.answer at settled ⊢
  cases e : p.results[i]? with
  | none => rfl
  | some r => rw [e] at settled; exact le_eval h n m nm _ _ settled

/-! ### Files that a program loads

`load` reads a file when it runs, so the file is not part of the program. A program
file states the contents that it assumes, and its theorems are about the program with
each `load` of such a path replaced by those triples. -/

mutual
def Expr.loaded (files : List (String × Rdf.Graph)) : Expr → Expr
  | .call f args => match f, args with
    | .std "urn:ebo:std:rdf#load", [.str path] => match files.lookup path with
      | some g => .graph g
      | none => .call f args
    | _, _ => .call (f.loaded files) (Expr.loadedList files args)
  | .member e n => .member (e.loaded files) n
  | .step e n i => .step (e.loaded files) n i
  | .index e k => .index (e.loaded files) (k.loaded files)
  | .items e ks => .items (e.loaded files) (Expr.loadedList files ks)
  | .not e => .not (e.loaded files)
  | .neg e => .neg (e.loaded files)
  | .bin op a b => .bin op (a.loaded files) (b.loaded files)
  | .ite c a b => .ite (c.loaded files) (a.loaded files) (b.loaded files)
  | .lam ps b => .lam ps (b.loaded files)
  | .block ds b => .block (Expr.loadedDefs files ds) (b.loaded files)
  | .list es => .list (Expr.loadedList files es)
  | .tuple es => .tuple (Expr.loadedList files es)
  | .record fs => .record (Expr.loadedFields files fs)
  | .each i xs b => .each i (xs.loaded files) (b.loaded files)
  | .typed e t => .typed (e.loaded files) (t.loaded files)
  | .check i t n => .check i (t.loaded files) (n.loaded files)
  | .pattern cs as => .pattern cs (Expr.loadedList files as)
  | .other k t ps => .other k t (Expr.loadedList files ps)
  | e => e

def Expr.loadedList (files : List (String × Rdf.Graph)) : List Expr → List Expr
  | [] => []
  | e :: rest => e.loaded files :: Expr.loadedList files rest

def Expr.loadedDefs (files : List (String × Rdf.Graph)) : List (Nat × Expr) → List (Nat × Expr)
  | [] => []
  | (i, e) :: rest => (i, e.loaded files) :: Expr.loadedDefs files rest

def Expr.loadedFields (files : List (String × Rdf.Graph)) :
    List (String × Expr) → List (String × Expr)
  | [] => []
  | (n, e) :: rest => (n, e.loaded files) :: Expr.loadedFields files rest
end

def Program.loaded (p : Program) (files : List (String × Rdf.Graph)) : Program :=
  { defs := Expr.loadedDefs files p.defs
    results := Expr.loadedFields files p.results
    statements := Expr.loadedList files p.statements }

end Ebo
