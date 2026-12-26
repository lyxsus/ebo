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
import Ebo.WatchCalls
import Ebo.Dense
import Ebo.Packed
import Ebo.StoredColumns
import Ebo.TextQueries
import Ebo.Tables
import Ebo.Portable
import Ebo.TextRuns
import Ebo.ReadJson
import Ebo.Xml
import Ebo.Attention
import Ebo.Labels
import Ebo.Differentials
import Ebo.Scored
import Ebo.Linear
import Ebo.Relations
import Ebo.Cardinality
import Ebo.Inventory
import Ebo.GraphComparison
import Ebo.GraphTypes
import Ebo.Reflection
import Ebo.Shapes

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
  | .watchTargets _ :: rest, id => find rest id
  | .values known :: rest, id => match lookup known id with
    | some v => some (.value v)
    | none => find rest id
  | .defs known :: rest, id => match lookup known id with
    | some e => some (.code e (.defs known :: rest))
    | none => find rest id

/-- In a type context an IRI is a class name. Resolve simple aliases in
their own scope. Unsupported declarations and cycles leave the check open. -/
def graphAnnotation : Nat → Env → Expr → Option GraphType
  | 0, _, _ => none
  | d + 1, env, .name id => match find env id with
    | some (.code (.std _) _) => none
    | some (.code e scope) => graphAnnotation d scope e
    | some (.value v) => GraphType.ofValue v
    | _ => none
  | d + 1, env, .bin op a b => do
    GraphType.combine op (← graphAnnotation d env a) (← graphAnnotation d env b)
  | _ + 1, _, .other "Structure" _ parts => GraphType.record parts
  | _ + 1, _, e => GraphType.atom <$> GraphAtom.read e

/-- Compare arrow contracts only after resolving both sides. Inputs
are contravariant and outputs covariant. Tuple bundles and dependent
signatures require additional type rules. -/
inductive GraphSignature where
  | value (ty : GraphType)
  | arrow (input output : GraphSignature)

def GraphSignature.read : Nat → Env → Expr → Option GraphSignature
  | 0, _, _ => none
  | d + 1, env, .other "Binary" "->" [a, b] => do
    return .arrow (← read d env a) (← read d env b)
  | d + 1, env, .name i => match find env i with
    | some (.code (.other "Binary" "->" [a, b]) scope) =>
      read d scope (.other "Binary" "->" [a, b])
    | _ => GraphSignature.value <$> graphAnnotation 12 env (.name i)
  | _ + 1, env, e => GraphSignature.value <$> graphAnnotation 12 env e

def GraphSignature.size : GraphSignature → Nat
  | .value t => t.size
  | .arrow a b => 1 + a.size + b.size

def GraphSignature.subtype : Nat → GraphSignature → GraphSignature → Option Bool
  | 0, _, _ => none
  | _ + 1, .value a, .value b => a.subtype b
  | d + 1, .arrow a b, .arrow x y => do
    if ← subtype d x a then subtype d b y else return false
  | _ + 1, _, _ => none

/-- Resolve only a direct, public selection on a known definition block.
The receiver itself, if returned, still requires the host's module instance. -/
def publicSelection (env : Env) (receiver : Expr) (name : String) : Option (Env × Expr) := do
  let (body, scope) ← match receiver with
    | .name id => match find env id with
      | some (.code e scope) => some (e, scope)
      | _ => none
    | e => some (e, env)
  let .exports ds names := body | none
  let id ← names.lookup name
  return (.defs ds :: scope, .name id)

/-- A watchChanges field can be observed directly or through a declaration
in its own lexical scope. No partial value is exposed as a complete record. -/
private def watchSelection (env : Env) (receiver : Expr) : Option (Env × Expr) := do
  let (body, scope) ← match receiver with
    | .name id => match find env id with
      | some (.code e scope) => some (e, scope)
      | _ => none
    | e => some (e, env)
  let .call (.std "urn:ebo:std:collections#watchChanges") [arg] := body | none
  return (scope, arg)

/-- A mandatory first read. Never follow a lambda body, a conditional branch,
a call, or the right operand of a short-circuiting operator. -/
def Expr.firstRead : Expr → Option Nat
  | .name i => some i
  | .member e _ | .step e _ _ | .not e | .neg e | .index e _ | .items e _
  | .bin _ e _ | .ite e _ _ => e.firstRead
  | _ => none

/-- Follow mandatory reads within one simultaneous declaration frame. Only
returning to the starting binding proves a cycle. Running out of search depth
or leaving this frame just resumes ordinary evaluation. -/
def readsBack (defs : List (Nat × Expr)) (start : Nat) : Nat → Expr → Bool
  | 0, _ => false
  | n + 1, e => match e.firstRead with
    | none => false
    | some i => bif i == start then true else
      match lookup defs i with
      | none => false
      | some next => readsBack defs start n next

def strictCycle (id : Nat) (e : Expr) : Env → Bool
  | .defs defs :: _ => match e.firstRead with
    | none => false
    | some _ => readsBack defs id defs.length e
  | _ => false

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

namespace Decimal

/-- Convert only for the arithmetic operation. A signed decimal is never
an ordinary integer or a rewrite rule for integer arithmetic. -/
def parts : Value → Option (Int × Int)
  | .negativeZero => some (0, 1)
  | .decimal n d => some (n, d)
  | v => v.number

def sign (v : Value) : Bool := match v with
  | .negativeZero => true
  | .int n | .frac n _ | .decimal n _ => decide (n < 0)
  | _ => false

def signbit (v : Value) : Reply :=
  match v with
  | .float _ x => .value (.bool x.neg)
  | _ => match parts v with
    | some _ => .value (.bool (sign v))
    | none => .ask

theorem signbit_negate (p : Tensor.Precision) (x : Float.Num) :
    signbit (.float p x.negate) = .value (.bool (!x.neg)) := rfl

/-- The sign bit is independent of the numerator only at zero. -/
def zeroSign (op : Op) (a b : Bool) : Bool := match op with
  | .add => a && b
  | .sub => a && !b
  | .mul | .div => a != b
  | _ => false

private def small (a : Int × Int) : Bool :=
  decide (a.1.natAbs < 2 ^ 256 ∧ 0 < a.2 ∧ a.2 < 2 ^ 256)

/-- Prove the zero case from power monotonicity, without reducing 2^256. -/
private theorem small_zero_one : small (0, 1) = true := by
  have positive : (0 : Nat) < 2 ^ 256 := Nat.two_pow_pos _
  have more : (2 : Nat) ^ 0 < 2 ^ 256 :=
    Nat.pow_lt_pow_of_lt (by decide) (by decide)
  have oneBound : (1 : Nat) < 2 ^ 256 := by
    simpa only [Nat.pow_zero] using more
  have signed : (1 : Int) < ((2 ^ 256 : Nat) : Int) := Int.ofNat_lt.mpr oneBound
  rw [Int.natCast_pow] at signed
  change decide ((0 : Nat) < 2 ^ 256 ∧ (0 : Int) < 1 ∧ (1 : Int) < 2 ^ 256) = true
  exact decide_eq_true ⟨positive, by decide, signed⟩

def calculate (op : Op) (x y : Value) : Reply :=
  match parts x, parts y with
  | some a, some b =>
    bif small a && small b then
      match fractions op a b with
      | .value (.int n) =>
        bif n == 0 && zeroSign op (sign x) (sign y) then .value .negativeZero
        else .value (.decimal n 1)
      | .value (.frac n d) => .value (.decimal n d)
      | result => result
    else .ask
  | _, _ => .ask

/-- A comparison's Boolean reply is unchanged by decimal result handling.
Prove this with abstract operands so the bound checks are not reduced. -/
private theorem calculate_bool {op : Op} {x y : Value} {a b : Int × Int} {answer : Bool}
    (left : parts x = some a) (right : parts y = some b)
    (fitsLeft : small a = true) (fitsRight : small b = true)
    (result : fractions op a b = .value (.bool answer)) :
    calculate op x y = .value (.bool answer) := by
  simp [calculate, left, right, fitsLeft, fitsRight, result]

private def decimalValue : Value → Bool
  | .decimal .. | .negativeZero => true
  | _ => false

/-- Only integral exponents. With bases under 256 bits, exponents up to
64 keep the numerator and denominator inside the 16,384-bit runtime bound.
A reciprocal goes through the same normalization as ordinary division. -/
def power (x y : Value) : Reply :=
  match parts x, parts y with
  | some a, some (e, 1) =>
    if small a = true ∧ e.natAbs ≤ 64 then
      if a.1 = 0 ∧ e ≤ 0 then .fails "zero raised to a nonpositive power" else
      let n := a.1 ^ e.natAbs
      let d := a.2 ^ e.natAbs
      let value := if e < 0 then quotient d n else quotient n d
      bif decimalValue x || decimalValue y then
        match value with
        | .int k =>
          bif k == 0 && sign x && e.natAbs % 2 == 1 then .value .negativeZero
          else .value (.decimal k 1)
        | .frac k den => .value (.decimal k den)
        | _ => .ask
      else .value value
    else .ask
  | _, _ => .ask

theorem zero_nonpositive {e : Int} (nonpos : e ≤ 0) (within : e.natAbs ≤ 64) :
    power (.int 0) (.int e) = .fails "zero raised to a nonpositive power" := by
  simp [power, parts, Value.number, small_zero_one, within, nonpos]

theorem zeros_compare :
    calculate .eq .negativeZero (.decimal 0 1) = .value (.bool true) ∧
      signbit .negativeZero = .value (.bool true) ∧
      signbit (.decimal 0 1) = .value (.bool false) := by
  refine ⟨?_, rfl, rfl⟩
  exact calculate_bool (a := (0, 1)) (b := (0, 1))
    (x := .negativeZero) (y := .decimal 0 1) (op := .eq)
    (answer := true) rfl rfl small_zero_one small_zero_one rfl

theorem sign_of_product_zero (a b : Bool) :
    zeroSign .mul a b = true ↔ a ≠ b := by
  cases a <;> cases b <;> decide

end Decimal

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
    | .shard a, .shard b => some (decide (a = b))
    | .term a, .term b => some (decide (a = b))
    | .std "urn:ebo:json:null", .std "urn:ebo:json:null" => some true
    | .std "urn:ebo:json:null", v | v, .std "urn:ebo:json:null" =>
      match v with
      | .term _ => some false
      | _ => bif v.inert then some false else none
    | .term t, v | v, .term t => v.asTerm.map (fun u => decide (t = u))
    | .bytes a, .bytes b => some (a == b)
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
  | a@(.decimal ..), b | a, b@(.decimal ..) => Decimal.calculate op a b
  | .negativeZero, b => Decimal.calculate op .negativeZero b
  | a, .negativeZero => Decimal.calculate op a .negativeZero
  | .complex x, b => Linear.arithmetic op (.complex x) b
  | a, .complex y => Linear.arithmetic op a (.complex y)
  | .dataset d, .dataset e => match op with
    | .sub => .fails "graph subtraction requires two single default graphs"
    | _ => same op (d.same e)
  | .dataset d, .graph g => match op with
    | .sub => .fails "graph subtraction requires two single default graphs"
    | _ => same op (d.same ⟨g, []⟩)
  | .graph g, .dataset d => match op with
    | .sub => .fails "select an existing graph and a single default graph delta"
    | _ => same op (d.same ⟨g, []⟩)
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

/-- The runtime checks depth and the UTF-8 label length when constructing a
compound relationship. A direct edge and a cancelled reversal need no check. -/
def Rdf.Relationship.bounded (r : Rdf.Relationship) : Reply :=
  if r.depth ≤ 80 ∧ r.label.utf8ByteSize ≤ 65536 then .value (.relationship r)
  else .fails "relationship exceeds the composition limit"

def Rdf.Relationship.transpose : Rdf.Relationship → Reply
  | .reverse r => .value (.relationship r)
  | r => Rdf.Relationship.bounded (.reverse r)

theorem Rdf.Relationship.cancel_reverse (r : Rdf.Relationship) :
    Rdf.Relationship.transpose (.reverse r) = .value (.relationship r) := rfl

/-- An operator on values other than `&`, `|` and `implies`. -/
def binary (op : Op) (a b : Value) : Reply := match op with
  | .dot => match a, b with
    | .matrix m, v => Linear.multiply (.matrix m) v
    | .relationship x, .relationship y => Rdf.Relationship.bounded (.chain x y)
    | _, _ => Labels.times a b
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
  | a@(.contract _), b | a@(.iri _), b => GraphType.joined op a b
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
  | .dataset _, .graph _ | .graph _, .dataset _ | .dataset _, .dataset _ =>
    match op with
    | .or => .fails "graph union requires two single default graphs"
    | _ => .ask
  | .graph g, .graph h => match op with
    | .or => .value (.graph (g.union h))
    | _ => .ask
  | .bool _, b | b, _ => bif b.inert then .fails "expected a Boolean" else .ask

def negated : Value → Reply
  | .int n => .value (.int (-n))
  | .complex z => .value (.complex z.neg)
  | .frac n d => .value (.frac (-n) d)
  | v => bif v.inert then .fails "expected a number" else Dense.negated v

def useRelationship (r : Rdf.Relationship) : List Value → Reply
  | [.view v] => Shapes.traverse v r
  | args => r.follow args

def member (name : String) : Value → Reply
  | .record fields => match field fields name with
    | some v => .value v
    | none => .fails s!"no field {name}"
  | .access p => Shapes.accessStep p name none
  | .view v => Shapes.step v name none
  | .weights w => Dense.member w name
  | v => .need "a record" v.inert

/-- One step along a predicate from the nodes of a path, or a field of a record. -/
def stepped (name iri : String) : Value → Reply
  | .access p => Shapes.accessStep p name (if p.view.shape.isSome then none else some iri)
  | .view v => Shapes.step v name (if v.shape.isSome then none else some iri)
  | .path g p =>
    let bag := p.bag.flatMap fun s =>
      g.filterMap fun t => bif decide (t.s = s) && t.p == iri then some t.o else none
    .value (.path g ⟨p.start, p.predicates ++ [iri], bag⟩)
  | v => member name v

/-! ### Stable ordered keys -/

/-- Stable RDF keys exclude blank nodes and quoted triples containing blank labels. -/
def stableKey : Rdf.Term → Bool
  | .blank _ => false
  | .quoted s p o => ((Rdf.Term.quoted s p o).text.splitOn "_:").length == 1
  | _ => true

/-- Enumerate distinct public keys in RDF order. A singleton key is a
scalar. An empty or composite key is a list, including in a graph. -/
def orderedKeys (keys : List Rdf.Key) : Option (List Value) := do
  guard (keys.all fun key => key.all stableKey)
  return keys.map fun
    | [t] => rowValue t
    | ts => .list (ts.map rowValue)

def orderedItems : Value → Option (List Value)
  | .list vs => some vs
  | .rows r => orderedKeys r.keys
  | .graph g =>
    orderedKeys (Rdf.sorted (g.distinct.map fun t => [t.s, .iri t.p, t.o]))
  | _ => none

def orderedAt (v : Value) (i : Nat) : Reply :=
  match orderedItems v with
  | some vs => match vs[i]? with
    | some x => .value x
    | none => .fails "ordered index out of bounds"
  | none => .ask

def orderedPrefix (v : Value) (count : Option Nat) : Reply :=
  match orderedItems v with
  | some vs =>
    let size := min vs.length (count.getD vs.length)
    if size ≤ 1048576 then .value (.list (vs.take size)) else .ask
  | none => .ask

/-- Put `x` before the first item that is not below it. Sorting by these insertions
keeps the order of equal items, and the kernel can run it. -/
def insertBy {α : Type} (le : α → α → Bool) (x : α) : List α → List α
  | [] => [x]
  | y :: rest => bif le x y then x :: y :: rest else y :: insertBy le x rest

def sortBy {α : Type} (le : α → α → Bool) (items : List α) : List α :=
  items.foldr (insertBy le) []

def Rdf.ClosedPath.ordered (p : Rdf.ClosedPath) : List Rdf.Term :=
  sortBy Rdf.Term.before p.keys

def at_ : Value → Value → Reply
  | .materialized m, .iri s => .value (Shapes.bindView m s)
  | .snapshot g .all, .iri s => .value (.path g ⟨s, [], [.iri s]⟩)
  | .graph g, .iri s => .value (.path g ⟨s, [], [.iri s]⟩)
  | .mapped v vs, .iri id =>
    let keys := v.path.ordered
    match vs[keys.idxOf (.iri id)]? with
    | some x => .value x
    | none => .ask
  | .bytes bs, .int (.ofNat i) => match bs[i]? with
    | some b => .value (.int b)
    | none => .fails "byte index out of bounds"
  | .bytes bs, key => Packed.gather (.bytes bs) key 0
  | .tensor t, .list xs => Packed.gather (.tensor t) (.list xs) 0
  | .tensor t, .tensor route => Packed.gather (.tensor t) (.tensor route) 0
  | .list items, .list xs => Packed.gather (.list items) (.list xs) 0
  | .list items, .tensor route => Packed.gather (.list items) (.tensor route) 0
  | .rows r, .int (.ofNat i) => orderedAt (.rows r) i
  | .graph g, .int (.ofNat i) => orderedAt (.graph g) i
  | .list items, .int (.ofNat i) | .tuple items, .int (.ofNat i) => match items[i]? with
    | some v => .value v
    | none => .fails "out of bounds"
  | .list _, k | .tuple _, k => .need "a whole number" k.inert
  | v, k => bif (match v with | .iri _ => false | v => v.simple) && k.inert
    then .fails "expected a list" else Labels.select v [k]

/-- A successful list gather selects exactly one entry per index, in order.
Repeated positions are preserved. -/
theorem at_list_indices {xs keys ys : List Value} {ids : List Nat}
    (positions : Dense.positions keys = .inr ids)
    (answer : at_ (.list xs) (.list keys) = .value (.list ys)) :
    ys.length = ids.length ∧ ∀ j : Nat, ys[j]? = ids[j]?.bind (xs[·]?) := by
  replace answer := Packed.gather_list_answer (xs := xs) (keys := keys) answer
  unfold Dense.choose at answer
  rw [positions] at answer
  simp only at answer
  cases bad : ids.any (fun i => decide (i ≥ xs.length)) <;> simp [bad] at answer
  cases big : decide (ids.length > 4096) || !xs.all Value.simple <;> simp only [big] at answer
  · simp at answer
    subst ys
    simp only [List.any_eq_false, decide_eq_true_eq, Nat.not_le] at bad
    clear positions big
    induction ids with
    | nil => simp
    | cons i ids ih =>
      obtain ⟨hi, rest⟩ := List.forall_mem_cons.mp bad
      obtain ⟨len, eq⟩ := ih rest
      rw [List.filterMap_cons, List.getElem?_eq_getElem hi]
      exact ⟨congrArg Nat.succ len, fun | 0 => by simp [hi] | j + 1 => eq j⟩
  · simp at answer

/-- Bracket selection uses the same bounded route as the two-argument
gather builtin. The limit is on keys, independently of output cells. -/
theorem at_tensor_indices (t : Tensor) (ids : List Value) (bound : ids.length ≤ 4096) :
    at_ (.tensor t) (.list ids) =
      Dense.function "urn:ebo:std:tensor#gather" [.tensor t, .list ids] :=
  Packed.gather_tensor_rows t ids bound

theorem at_list_vector {xs ys : List Value} {dt : Tensor.Dtype} {keys : List Int}
    {ids : List Nat} (positions : Dense.positions (keys.map Value.int) = .inr ids)
    (answer : at_ (.list xs) (.tensor ⟨dt, [keys.length], .whole keys⟩) = .value (.list ys)) :
    ys.length = ids.length ∧ ∀ j : Nat, ys[j]? = ids[j]?.bind (xs[·]?) := by
  change Packed.gather (.list xs) (.tensor ⟨dt, [keys.length], .whole keys⟩) 0 = _ at answer
  rw [Packed.gather_vector] at answer
  exact at_list_indices (xs := xs) positions answer

/-- The types that this file defines. -/
def typeOf : Expr → Option (Value → Bool)
  | .std "urn:ebo:std:types#Bytes" => some fun | .bytes _ => true | _ => false
  | .std "urn:ebo:std:types#Int" => some fun | .int _ => true | _ => false
  | .std "urn:ebo:std:types#Bool" => some fun | .bool _ => true | _ => false
  | .std "urn:ebo:std:types#String" => some fun | .str _ => true | _ => false
  | .std "urn:ebo:std:types#IRI" | .std "urn:ebo:std:types#Iri" =>
    some fun | .iri _ | .term (.iri _) => true | _ => false
  | .std "urn:ebo:std:types#Rational" => some fun | .int _ | .frac .. => true | _ => false
  | .std "urn:ebo:std:types#Term" => some fun
    | .term _ | .int _ | .str _ | .bool _ | .iri _ => true
    | _ => false
  | .std "urn:ebo:std:types#Graph" => some fun | .graph _ | .dataset _ => true | _ => false
  | .std "urn:ebo:std:types#Snapshot" => some fun
    | .snapshot .. | .selected .. | .materialized _ | .canonical _ => true
    | _ => false
  | .std "urn:ebo:std:types#Pattern" => some fun | .pattern _ | .promised .. => true | _ => false
  | .std "urn:ebo:std:types#Rows" => some fun | .rows _ | .pendingRows .. => true | _ => false
  | .std "urn:ebo:std:types#List" => some fun | .list _ => true | _ => false
  | .std "urn:ebo:std:types#LookupTable" => some fun | .table _ => true | _ => false
  | .std "urn:ebo:std:types#Tensor" => some fun | .tensor _ => true | _ => false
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
    | .std "urn:ebo:std:types#Type" => match v with
      | .contract _ => some true
      | _ => none
    | .std s => match typeOf (.std s) with
      | some test => bif test v then some true
          else bif v.inert || v.logical then some false else none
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
  | .bytes bs => Packed.ofBytes t shape bs
  | .tensor x => Dense.asShape t shape (.tensor x)
  | .list items => Dense.asShape t shape (.list items)
  | v => bif v.simple then .fails "wrong type" else .ask

def tensorType (t : Tensor.Dtype) (keys : List Value) (v : Value) : Reply :=
  match lengths keys with
  | some shape => shaped t shape v
  | none => Labels.contract t keys v

/-! ### Graphs and patterns -/

/-- The RDF term that a captured value stands for. -/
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
      .value (.pattern (.body ⟨columns, columns.map names.idxOf, names.length, as, names⟩))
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

/-- The list and pattern forms of a rule share the same safety checks. -/
def checkedRule (body : List (Part × Part × Part)) (head : Part × Part × Part) : Reply :=
  let parts := body.flatMap Clause.parts
  bif body.isEmpty || decide (body.length > 32) then .fails "a rule requires 1..=32 premises"
  else bif !((Clause.parts head).all (fun p => !p.isVar || parts.contains p)) then
    .fails "unbound head variable"
  else bif parts.any (fun
    | .var s => !(s.startsWith "?") || decide (s.utf8ByteSize < 2)
    | .name _ => false) then .fails "invalid variable name"
  else .value (.clause ⟨body, head⟩)

def rule (body : List Value) (head : Value) : Reply := match templates body with
  | .inl r => r
  | .inr body => match template head with
    | .inl r => r
    | .inr head => checkedRule body head

def rulePart (vars : List String) : Rdf.Port → Option Part
  | .var i => (vars[i]?).map Part.var
  | .const (.iri n) => some (.name n)
  | .const _ => none

/-- Only a single positive pattern gives a rule. Private variables can
join its premises but cannot be captured in its head. -/
def patternRule (plan : Rdf.Plan) (head : Value) (hinted : Bool := false) : Reply :=
  match template head with
  | .inl r => r
  | .inr t =>
    -- Clause.from_pattern checks all three head positions before converting the body.
    let hidden := (Clause.parts t).find? fun
      | .var name => !(plan.columns.contains name)
      | .name _ => false
    match hidden with
    | some (.var name) => .fails ("the head cannot capture private variable " ++ name)
    | _ => match plan with
      | .body p =>
        bif hinted then .fails "rule bodies require explicit type atoms, not output hints"
        else
          -- Only the head is restricted to columns. Every atom uses the full slot table.
          let parts := p.atoms.mapM fun a => do
            let s ← rulePart p.slotNames a.s
            let o ← rulePart p.slotNames a.o
            return (s, Part.name a.p, o)
          match parts with
          | some body => checkedRule body t
          | none => .fails "rule patterns support named IRIs only"
      | _ => .fails "expected a single positive pattern"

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

/-- Apply the profile to the assertions. Tracking changes the implementation
of updates, but membership can be computed afresh after every revision. -/
def materialize (g : Rdf.Graph) (name : String) (c : Rdf.Coverage) (tracked : Bool) : Reply :=
  let source := g.distinct
  let finish := fun facts => Reply.value (.materialized ⟨source, facts, name, c, tracked⟩)
  bif name == "infer:none" then
    bif tracked then finish source else .value (.snapshot source c)
  else match profile name with
  | none => .ask
  | some rules => match Infer.closure rules 4097 source 0 with
    | .inr facts => finish facts
    | .inl r => r

def infer (g : Rdf.Graph) (name : String) : Reply :=
  materialize g name (.only []) false

def withCoverage (g : Rdf.Graph) (name : String) (tracked : Bool) : Value → Reply
  | .bool b => materialize g name (bif b then .all else .only []) tracked
  | .list ps => match covered ps with
    | some names => materialize g name (.only names) tracked
    | none => .ask
  | _ => .ask

def revise (v : Rdf.Materialized) (add : Bool) (delta : Rdf.Graph) : Reply :=
  let updated := bif add then v.asserted.union delta.distinct else v.asserted.minus delta
  materialize updated v.profile v.coverage v.incremental

theorem revise_remove (v : Rdf.Materialized) (delta : Rdf.Graph) :
    revise v false delta =
      materialize (v.asserted.minus delta) v.profile v.coverage v.incremental := rfl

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

/-- Concatenate homogeneous lists, text, byte buffers, shards or dense tensors. -/
def concat : List Value → Reply
  | .shard pairs :: rest => Scored.join pairs rest
  | .tensor t :: rest => Packed.concatTensors t rest
  | .bytes bs :: rest => Packed.concatBytes bs rest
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

/-- A single global renaming also governs quoted triples. -/
def isomorphic (g h : Rdf.Graph) : Reply :=
  Rdf.Dataset.compareBlanks ⟨g, []⟩ ⟨h, []⟩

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

/-! ### Persistent maps and row records -/

def keyTerm (k : Value) : Option Rdf.Term := do
  let t ← k.asTerm
  guard (stableKey t)
  return t

/-- Use the order of RDF terms even for strings, whose closing quote matters.
Retain the source value so that entries can return the original representation. -/
def putInto (t : Rdf.Term) (k v : Value) :
    List (Value × Value) → List (Value × Value)
  | [] => [(k, v)]
  | (j, w) :: rest =>
    match keyTerm j with
    | some u =>
      if t = u then (k, v) :: rest
      else bif t.before u then (k, v) :: (j, w) :: rest
      else (j, w) :: putInto t k v rest
    | none => (j, w) :: putInto t k v rest

def withKey (k : Value) (use : Rdf.Term → Value) : Reply :=
  match keyTerm k with
  | some t => .value (use t)
  | none => .ask

def found : Option Value → Value
  | some v => .record [("tag", .str "Some"), ("value", v)]
  | none => .record [("tag", .str "None")]

def entry (k v : Value) : Value := .record [("key", k), ("value", v)]

def rowRecords (r : Rdf.Rows) : Reply :=
  let names : List String := r.columns.map fun c => ⟨c.data.dropWhile (· == '?')⟩
  let keys := r.keys
  bif !(keys.all fun key => key.all stableKey) || names.eraseDups.length != names.length then .ask
  else .value (.list (keys.map fun key =>
    .record [("fields", .record (names.zip (key.map rowValue))),
      ("witnesses", .int (r.bag.filter fun j => decide (j = key)).length)]))

/-- Decode exact XSD numbers only after testing the lexical form. An exponent
is not legal here. The runtime leaves oversized RDF numbers as terms. -/
private def pathNumber (text : String) (decimal : Bool) : Option (Int × Nat) := do
  let (neg, cs) := match text.data with
    | '-' :: ds => (true, ds)
    | '+' :: ds => (false, ds)
    | ds => (false, ds)
  guard (cs.length + (if neg then 1 else 0) ≤ 5000)
  guard (cs.all fun c => c.isDigit || (decimal && c == '.'))
  let (n, d) ← Dense.decimal ⟨cs⟩
  guard (n.natAbs < 2 ^ 16384 ∧ d < 2 ^ 16384)
  return (if neg then -n else n, d)

/-- Decode only supported endpoints. RDF keys keep their original spellings. -/
def plainTerm : Rdf.Term → Option Value
  | .iri s => some (.iri s)
  | .literal (.typed text datatype) =>
    if datatype = Rdf.xsd "string" then some (.str text)
    else if datatype = Rdf.xsd "boolean" then
      if text = "true" ∨ text = "1" then some (.bool true)
      else if text = "false" ∨ text = "0" then some (.bool false)
      else none
    else if datatype = Rdf.xsd "integer" then
      (pathNumber text false).map fun q => .int q.1
    else if datatype = Rdf.xsd "decimal" then
      (pathNumber text true).map fun q => .decimal q.1 q.2
    else none
  | _ => none

theorem Rdf.ClosedPath.keys_nodup (p : Rdf.ClosedPath) : p.keys.Nodup :=
  (dedup_witnesses p.bag [] .nil).1

theorem Rdf.ClosedPath.mem_keys (p : Rdf.ClosedPath) (t : Rdf.Term) :
    t ∈ p.keys ↔ t ∈ p.bag := by
  simp [Rdf.ClosedPath.keys, List.eraseDups, (dedup_witnesses p.bag [] .nil).2]

/-- Certify the observation only if all reported values have a known decoding. -/
def Rdf.ClosedPath.readable (p : Rdf.ClosedPath) : Bool :=
  p.keys.all fun t => (plainTerm t).isSome

/-- Cardinality is decided on RDF keys before converting terms to scalars. -/
def single (p : Rdf.ClosedPath) : Reply := match p.keys with
  | [n] => match plainTerm n with
    | some v => .value v
    | none => .ask
  | _ => if p.readable then .value (.obligation ⟨p, .unique⟩) else .ask

/-- Neither absence nor ambiguity aborts a closed-graph lookup. -/
theorem single_invalid (p : Rdf.ClosedPath) (bad : p.keys.length ≠ 1)
    (readable : p.readable = true) :
    single p = .value (.obligation ⟨p, .unique⟩) := by
  unfold single
  split
  · rename_i _ eq
    simp [eq] at bad
  · simp [readable]

theorem single_resolved (p : Rdf.ClosedPath) (t : Rdf.Term) (v : Value)
    (one : p.keys = [t]) (scalar : plainTerm t = some v) : single p = .value v := by
  simp [single, one, scalar]

private theorem scalar_not_obligation (t : Rdf.Term) (o : Obligation) :
    plainTerm t ≠ some (.obligation o) := by
  unfold plainTerm
  repeat' split
  all_goals simp

/-- A closed lookup proves an obligation exactly for readable paths with
cardinality different from one. It retains the original path and operation. -/
theorem single_obligation_iff (p : Rdf.ClosedPath) (o : Obligation) :
    single p = .value (.obligation o) ↔ p.keys.length ≠ 1 ∧ p.readable = true ∧ o = ⟨p, .unique⟩ := by
  constructor
  · intro result
    unfold single at result
    split at result
    · rename_i t eq
      split at result
      · rename_i v scalar
        cases result
        exact (scalar_not_obligation t o scalar).elim
      · contradiction
    · rename_i other
      split at result
      case isFalse => contradiction
      rename_i readable
      cases result
      refine ⟨?_, readable, rfl⟩
      intro one
      obtain ⟨t, ht⟩ := List.length_eq_one_iff.mp one
      exact other t ht
  · rintro ⟨bad, readable, rfl⟩
    exact single_invalid p bad readable

/-- Ordinary observation preserves an outstanding obligation. The default of
`otherwise` is evaluated only for a closed path with no witnesses. -/
def defaultPath (iri : String) : List Expr → Option (Expr × Expr)
  | [p, other] => bif iri == "urn:ebo:std:rdf#otherwise" then some (p, other) else none
  | _ => none

/-- A closed request preserves the field bounds on invalid cardinality.
An open request keeps the reasons why uniqueness remains undetermined. -/
def accessSingle (p : AccessPath) : Reply :=
  if p.request.isSome then .value (.access p)
  else if p.complete && !p.invalid && p.view.path.keys.length == 1 then single p.view.path
  else
    let n := p.view.path.keys.length
    let invalid := p.invalid || decide (1 < n) || (p.complete && n == 0)
    .value (.access { p with request := some .unique, invalid := invalid })

def viewSingle (v : ShapedPath) : Reply :=
  accessSingle ⟨v, "infer:none", .all, none, [], false, none⟩

def accessExists (p : AccessPath) : Reply :=
  if p.request.isSome then .value (.access p)
  else if p.invalid then .value (.access { p with request := some .exists_ })
  else if p.present || p.complete then .value (.bool p.present)
  else .value (.access { p with request := some .exists_ })

def accessCount (p : AccessPath) : Reply :=
  if p.complete && !p.invalid then .value (.int p.view.path.keys.length)
  else .value (.access { p with request := some .count })

def accessDefault (p : AccessPath) : Reply :=
  if p.request.isSome then .value (.access p)
  else if p.complete && !p.invalid then accessSingle p
  else .value (.access { p with request := some .fallback })

def useDefault (p : AccessPath) : Bool :=
  p.request.isNone && p.complete && !p.invalid && p.view.path.bag.isEmpty

theorem unnamed_exists (p : AccessPath) (fresh : p.request = none) (ok : p.invalid = false)
    (e : p.evidence ≠ []) : accessExists p = .value (.bool true) := by
  cases he : p.evidence with
  | nil => exact (e he).elim
  | cons => simp [accessExists, AccessPath.present, fresh, ok, he]

theorem incomplete_otherwise (p : AccessPath) (fresh : p.request = none)
    (open_ : p.complete = false) :
    useDefault p = false ∧
    accessDefault p = .value (.access { p with request := some .fallback }) := by
  simp [useDefault, accessDefault, fresh, open_]

theorem singleton_open_unique (p : AccessPath) (fresh : p.request = none)
    (open_ : p.complete = false) (one : p.view.path.keys.length = 1) :
    accessSingle p = .value (.access { p with request := some .unique }) := by
  simp [accessSingle, fresh, open_, one]

theorem empty_open_unique (p : AccessPath) (fresh : p.request = none)
    (open_ : p.complete = false) (empty : p.view.path.bag = []) :
    accessSingle p = .value (.access { p with request := some .unique }) := by
  have noKeys : p.view.path.keys = [] := by
    rw [Rdf.ClosedPath.keys, empty] <;> rfl
  simp [accessSingle, fresh, open_, noKeys]


def observeDefault (h : Host) (v : Value) (fallback : Unit → Outcome) : Outcome :=
  match v with
  | .path _ p => if p.bag.isEmpty then fallback ()
    else (single p).outcome h "urn:ebo:std:rdf#unique" [v]
  | .view p => if p.path.bag.isEmpty then fallback ()
    else (viewSingle p).outcome h "urn:ebo:std:rdf#unique" [v]
  | .projected _ items => if items.isEmpty then fallback ()
    else (Shapes.oneRecord items).outcome h "urn:ebo:std:rdf#unique" [v]
  | .access p => if useDefault p then fallback ()
    else (accessDefault p).outcome h "urn:ebo:std:rdf#otherwise" [v]
  | .obligation o => .ok (.obligation o)
  | _ => .failed "otherwise expects a graph-bound path"

/-- Neither missing coverage nor an unnamed witness can justify a default. -/
theorem no_open_fallback (h : Host) (p : AccessPath) (fallback : Unit → Outcome)
    (fresh : p.request = none) (open_ : p.complete = false) :
    observeDefault h (.access p) fallback =
      .ok (.access { p with request := some .fallback }) := by
  simp [observeDefault, useDefault, accessDefault, fresh, open_, Reply.outcome]

/-- A full graph patch stores both endpoints. Compact patch applications
are handled separately when the source expressions are available. -/
def fullDelta (a b : Rdf.Graph) : Value :=
  .record [("after", .graph b), ("before", .graph a), ("inserted", .graph (b.minus a)),
    ("removed", .graph (a.minus b))]

def endpoints (fields : List (String × Value)) : Option (Rdf.Graph × Rdf.Graph) := do
  guard (fields.lookup "base").isNone
  let .graph a ← fields.lookup "before" | none
  let .graph b ← fields.lookup "after" | none
  return (a, b)

def applyFullDelta (g : Rdf.Graph) (fields : List (String × Value)) : Reply :=
  match endpoints fields with
  | some (a, b) => bif g.same a then .value (.graph b) else .fails "stale graph base"
  | none => .ask

/-- Preserve the order of survivors and then append the inserted triples. -/
def Rdf.Graph.replay (base source target : Rdf.Graph) : Rdf.Graph :=
  (base.minus (source.minus target)).union (target.minus source)

theorem Rdf.Graph.replay_same {base source target : Rdf.Graph}
    (h : base.Same source) : (base.replay source target).Same target := by
  intro t
  simp only [Rdf.Graph.replay, Rdf.Graph.mem_union, Rdf.Graph.mem_minus, h t]
  by_cases inSource : t ∈ source <;> by_cases inTarget : t ∈ target <;>
    simp [inSource, inTarget]

/-- The digest inputs are sorted lists of the displayed triples. For
ground graphs, equality of the sets suffices in both comparisons. Infer
nothing about the digests of distinct graphs. -/
def replayCompact (base source target : Rdf.Graph) : Reply :=
  if !(base ++ source ++ target).all (fun t => noBlank t.s && noBlank t.o) then .ask
  else if base.same source then
    let result := base.replay source target
    if result.same target then .value (.graph result) else .ask
  else .ask

theorem replayCompact_target {base source target actual : Rdf.Graph}
    (ok : replayCompact base source target = .value (.graph actual)) :
    base.Same source ∧ actual.Same target := by
  unfold replayCompact at ok
  split at ok
  · contradiction
  split at ok
  · rename_i eq
    have h := Rdf.Graph.same_iff.mp eq
    dsimp only at ok
    split at ok
    · cases ok
      exact ⟨h, Rdf.Graph.replay_same h⟩
    · contradiction
  · contradiction

/-- Intersections are natural joins with equal schemas. Their witnesses
retain multiplicity even when a common key occurs only once in the output. -/
def intersectRows (rows : Rdf.Rows) : List Value → Reply
  | [] => .value (.rows rows)
  | .rows next :: rest =>
    bif namesDiffer rows.columns next.columns then .fails "intersection requires matching schemas"
    else intersectRows (rows.join next) rest
  | _ => .ask

/-- Every promised output of every assignment must be established in the
selected graph. This does not filter rows or collapse private witnesses. -/
def Rdf.Rows.provesClasses (r : Rdf.Rows) (g : Rdf.Graph)
    (hs : List (String × GraphType)) : Bool :=
  r.bag.all fun key => hs.all fun (name, ty) =>
    match Rdf.cell r.columns key name with
    | some term => ty.accepts g term
    | none => false

theorem Rdf.Rows.contractEvidence {r : Rdf.Rows} {g : Rdf.Graph}
    {hs : List (String × GraphType)} (ok : r.provesClasses g hs = true)
    {key : Rdf.Key} (row : key ∈ r.bag) {name : String} {ty : GraphType}
    (hint : (name, ty) ∈ hs) {term : Rdf.Term} (found : Rdf.cell r.columns key name = some term) :
    ty.accepts g term = true := by
  unfold Rdf.Rows.provesClasses at ok
  have evidence := List.all_eq_true.mp (List.all_eq_true.mp ok key row) (name, ty) hint
  simpa [found] using evidence

theorem Rdf.Rows.classEvidence {r : Rdf.Rows} {g : Rdf.Graph} {hs : List (String × GraphType)}
    (ok : r.provesClasses g hs = true) {key : Rdf.Key} (row : key ∈ r.bag)
    {name cls : String} (hint : (name, .atom (.nominal cls)) ∈ hs) {term : Rdf.Term}
    (found : Rdf.cell r.columns key name = some term) :
    Rdf.Triple.mk term "http://www.w3.org/1999/02/22-rdf-syntax-ns#type" (.iri cls) ∈ g :=
  GraphType.classEvidence (Rdf.Rows.contractEvidence ok row hint found)

/-- A single unestablished nominal promise has unknown status for an IRI
outside OWL. In an OWL view, disjointness can refute it instead. -/
def pendingClass (g : Rdf.Graph) (r : Rdf.Rows) (hs : List (String × GraphType))
    (sites : List (String × Nat)) : Option (List ClassIssue) := do
  let [(column, .atom (.nominal cls))] := hs | none
  let site ← sites.lookup column
  guard (g.length < 1048576)
  let terms ← r.bag.mapM fun key => do
    let .iri subject ← Rdf.cell r.columns key column | none
    return subject
  let absent := terms.eraseDups.filter fun subject =>
    !(GraphAtom.established g (.iri subject) (.nominal cls))
  guard (!absent.isEmpty)
  return (sortBy (fun a b => decide (a ≤ b)) absent).map fun s => ⟨column, s, cls, site⟩

def promisedRows (g : Rdf.Graph) (c : Rdf.Coverage) (p : Rdf.Plan)
    (hs : List (String × GraphType)) (sites : List (String × Nat)) (owl : Bool) : Reply :=
  let r := p.rows g
  if !p.settled c then .ask
  else if r.provesClasses g hs then .value (.rows r)
  else if owl then .ask
  else match pendingClass g r hs sites with
    | some issues => .value (.pendingRows r issues)
    | none => .ask

theorem pendingRows_all_witnesses {g : Rdf.Graph} {c : Rdf.Coverage} {p : Rdf.Plan}
    {hs : List (String × GraphType)} {sites : List (String × Nat)} {owl : Bool}
    {r : Rdf.Rows} {issues : List ClassIssue}
    (ok : promisedRows g c p hs sites owl = .value (.pendingRows r issues)) :
    r.bag = (p.rows g).bag := by
  simp only [promisedRows] at ok
  split at ok
  · cases ok
  split at ok
  · exact nomatch (Reply.value.inj ok)
  split at ok
  · cases ok
  split at ok
  · cases ok
    rfl
  · cases ok

/-! ### Enumerating triples and inspecting RDF terms

The order here is first assertion order, unlike `ordered`. An IRI becomes
an ordinary IRI value. Other endpoints stay RDF terms with their original
lexical spelling. The fields of a runtime record are sorted by name. -/

def tripleRecord (t : Rdf.Triple) : Value :=
  .record [("object", rowValue t.o), ("predicate", .iri t.p), ("subject", rowValue t.s)]

/-- A blank node itself has an identity in the model. Do not compare a
runtime label embedded inside the spelling of a quoted triple. -/
private def observableEndpoint : Rdf.Term → Bool
  | .quoted s _ o => noBlank s && noBlank o
  | _ => true

def tripleRecords (g : Rdf.Graph) : Reply :=
  bif g.all (fun t => observableEndpoint t.s && observableEndpoint t.o)
    then .value (.list (g.map tripleRecord)) else .ask

theorem tripleRecord_count (g : Rdf.Graph) :
    (g.map tripleRecord).length = g.length := by simp

private def termParts (kind text content : String) (datatype : Value)
    (language : String) (valid : Bool) : Reply :=
  .value (.record [("datatype", datatype), ("kind", .str kind), ("language", .str language),
    ("text", .str text), ("value", .str content), ("wellFormed", .bool valid)])

/-- Do not expose generated blank labels as stable text. An IRI has no
angle brackets in a Ground key, including when used as a triple predicate. -/
def termInfo (v : Value) : Reply :=
  match v.asTerm with
  | some (.iri s) => termParts "iri" s s nullValue "" true
  | some (.literal l) => match l with
    | .typed s d =>
      termParts "literal" l.text s (.iri d) "" (Rdf.Lexical.typed s d)
    | .tagged s lang dir =>
      let d := Inventory.langDatatype dir
      termParts "literal" l.text s (.iri d) lang true
  | some (.quoted s p o) =>
    let text := (Rdf.Term.quoted s p o).text
    bif noBlank s && noBlank o then termParts "triple" text text nullValue "" true else .ask
  | _ => .ask

theorem termInfo_blank (b : Rdf.Blank) : termInfo (.term (.blank b)) = .ask := rfl

def Value.asDataset : Value → Option Rdf.Dataset
  | .graph g => some ⟨g, []⟩
  | .dataset d => some d
  | _ => none

/-- A dataset merge keeps all named graphs, including empty declarations.
A default graph alone still supports graph arithmetic. -/
def mergeDatasets (vs : List Value) : Reply :=
  match vs.mapM Value.asDataset with
  | some (first :: rest) =>
    let d := rest.foldl Rdf.Dataset.merge first
    if d.named.isEmpty then .value (.graph d.default.distinct) else .value (.dataset d)
  | _ => .ask

def selectGraph (v : Value) (name : Option String) : Reply :=
  match v.asDataset with
  | none => .ask
  | some d => match name with
    | none => .value (.graph d.default.distinct)
    | some iri => match d.graph (.iri iri) with
      | some g => .value (.graph g.distinct)
      | none => .fails ("unknown graph <" ++ iri ++ ">")

theorem selectGraph_present {d : Rdf.Dataset} {name : String} {g : Rdf.Graph}
    (present : d.graph (.iri name) = some g) :
    selectGraph (.dataset d) (some name) = .value (.graph g.distinct) := by
  simp [selectGraph, Value.asDataset, present]

/-- Project a property from a set of subjects. Repeated endpoints have
one key even if reached from multiple subjects or overlapping graph blocks. -/
def propertyKeys (g : Rdf.Graph) (seeds : List Rdf.Term) (predicate : String) :
    List Rdf.Term :=
  ((g.filter fun t => decide (t.s ∈ seeds ∧ t.p = predicate)).map (·.o)).eraseDups

theorem propertyKeys_exact (g : Rdf.Graph) (seeds : List Rdf.Term) (p : String) :
    (propertyKeys g seeds p).Nodup ∧
      ∀ key, key ∈ propertyKeys g seeds p ↔
        ∃ t ∈ g, (t.s ∈ seeds ∧ t.p = p) ∧ t.o = key := by
  let rows := (g.filter fun t => decide (t.s ∈ seeds ∧ t.p = p)).map (·.o)
  have keys := dedup_witnesses rows [] .nil
  refine ⟨keys.1, fun key => ?_⟩
  change key ∈ List.eraseDups.loop rows [] ↔ _
  rw [keys.2]
  simp [rows, List.mem_map, List.mem_filter, and_assoc]

/-- The native sorted key order uses the runtime's blank spelling.
Leave such sets unresolved even when they would have a known count. -/
def groundSet (keys : List Rdf.Term) : Reply :=
  if keys.length ≤ 1024 ∧ keys.all noBlank = true then
    .value (.termSet (sortBy Rdf.Term.before keys.eraseDups))
  else .ask

def successors (source : Value) (seeds : List Rdf.Term) (predicate : String) : Reply :=
  match SimpleEntailment.selected source with
  | some g =>
    if g.length ≤ 4096 ∧ seeds.length ≤ 1024 then groundSet (propertyKeys g seeds predicate)
    else .ask
  | none => .ask

/-- The functions of `std::logic`. -/
def logic (iri : String) (args : List Value) : Reply :=
  match iri, args with
  | "urn:ebo:std:math#singleton", [v] => match v.asTerm with
    | some t => groundSet [t]
    | none => .ask
  | "urn:ebo:std:math#objects", [source, .iri s, .iri p] => successors source [.iri s] p
  | "urn:ebo:std:math#successors", [source, .termSet seeds, .iri p] =>
    successors source seeds p
  | "urn:ebo:std:math#union", [.termSet a, .termSet b] => groundSet (a ++ b)
  | "urn:ebo:std:rdf#conforms", [a, b] =>
    match SimpleEntailment.selected a, SimpleEntailment.selected b with
    | some data, some schema => Rdf.Cardinality.conforms data schema
    | _, _ => .ask
  | "urn:ebo:std:rdf#canonicalize", [.materialized m] =>
    if m.profile = "infer:owlRL" then .value (.canonical m)
    else .fails "canonicalize expects an owlRL snapshot"
  | "urn:ebo:std:rdf#canonicalize", [.canonical m] => .value (.canonical m)
  | "urn:ebo:std:rdf#canonicalize", [.snapshot ..]
  | "urn:ebo:std:rdf#canonicalize", [.selected ..] =>
    .fails "canonicalize expects an owlRL snapshot"
  | "urn:ebo:std:rdf#asserted", [.canonical m] => .value (.graph m.asserted)
  | "urn:ebo:std:rdf#match", [.canonical m, .pattern p] =>
    bif p.settled m.coverage then .value (.rows (p.rows m.canonicalFacts)) else .ask
  | "urn:ebo:std:rdf#verifyWatch", [.watch w] => WatchCalls.verify w
  | "urn:ebo:std:rdf#current", [.watch w] => .value (.rows w.rows)
  | "urn:ebo:std:collections#materializeCounts", [.watch w, .iri predicate] =>
    match w.materializeCounts predicate with
    | some g => .value (.graph g)
    | none => .ask
  | "urn:ebo:std:rdf#triples", [.graph g]
  | "urn:ebo:std:rdf#triples", [.snapshot g _]
  | "urn:ebo:std:rdf#triples", [.selected _ g] => tripleRecords g
  | "urn:ebo:std:rdf#triples", [.dataset d] =>
    bif d.named.isEmpty then tripleRecords d.default else .fails "select a default graph"
  | "urn:ebo:std:rdf#termComponents", [v] => Inventory.termComponents v
  | "urn:ebo:std:rdf#termInfo", [v] => termInfo v
  | "urn:ebo:std:rdf#snapshot(infer)", [.dataset d, .str name] => infer d.default name
  | "urn:ebo:std:rdf#snapshot(complete)", [.dataset d, c] =>
    withCoverage d.default "infer:none" false c
  | "urn:ebo:std:rdf#snapshot(complete,infer)", [.dataset d, c, .str name] =>
    withCoverage d.default name false c
  | "urn:ebo:std:rdf#snapshot(infer)", [.graph g, .str name] => infer g name
  | "urn:ebo:std:rdf#snapshot(complete,infer)", [.graph g, c, .str name] =>
    withCoverage g name false c
  | "urn:ebo:std:rdf#snapshot(complete,incremental,infer)", [.graph g, c, .bool track, .str name] =>
    withCoverage g name track c
  | "urn:ebo:std:rdf#snapshot(incremental,infer)", [.graph g, .bool track, .str name] =>
    materialize g name (.only []) track
  | "urn:ebo:std:rdf#snapshot(incremental)", [.graph g, .bool track] =>
    materialize g "infer:none" (.only []) track
  | "urn:ebo:std:rdf#snapshot(complete,incremental)", [.graph g, c, .bool track] =>
    withCoverage g "infer:none" track c
  | "urn:ebo:std:rdf#match", [src, .promised p hs sites]
  | "urn:ebo:std:rdf#checkTypes", [src, .promised p hs sites] =>
    match src with
    | .dataset d => promisedRows d.default.distinct (.only []) p hs sites false
    | .graph g | .selected _ g => promisedRows g (.only []) p hs sites false
    | .snapshot g c => promisedRows g c p hs sites false
    | .canonical v => promisedRows v.canonicalFacts v.coverage p hs sites true
    | .materialized v => promisedRows v.facts v.coverage p hs sites (v.profile == "infer:owlRL")
    | _ => .ask
  | "urn:ebo:std:rdf#match", [.materialized v, .pattern p] =>
    bif p.settled v.coverage then .value (.rows (p.rows v.facts)) else .ask
  | "urn:ebo:std:rdf#asserted", [.materialized v] => .value (.graph v.asserted)
  | "urn:ebo:std:rdf#add", [.materialized v, .graph delta] => revise v true delta
  | "urn:ebo:std:rdf#remove", [.materialized v, .graph delta] => revise v false delta
  | "urn:ebo:std:collections#first", [v] => orderedAt v 0
  | "urn:ebo:std:collections#ordered", [v] => orderedPrefix v none
  | "urn:ebo:std:collections#take", [v, .int (.ofNat n)] =>
    if n ≤ 9223372036854775807 then orderedPrefix v (some n) else .ask
  | "urn:ebo:std:collections#position", [.list items, key] => position items key
  | "urn:ebo:std:collections#uniqueKeys", [.list items] => uniqueKeys items
  | "urn:ebo:std:collections#sortOrder", [.list keys] => sortOrder keys
  | "urn:ebo:std:collections#groupByKey", [.list items, .str field] => byKey false items field
  | "urn:ebo:std:collections#indexByKey", [.list items, .str field] => byKey true items field
  | "urn:ebo:std:collections#concat", parts => concat parts
  | "urn:ebo:std:collections#at", [.list items, .int i] => itemAt items i
  | "urn:ebo:std:rdf#add", [.snapshot g c, .graph h] =>
    .value (.snapshot (g.distinct.union h.distinct) c)
  | "urn:ebo:std:rdf#remove", [.snapshot g c, .graph h] =>
    .value (.snapshot (g.distinct.minus h) c)
  | "urn:ebo:std:rdf#asserted", [.snapshot g _] => .value (.graph g.distinct)
  | "urn:ebo:std:rdf#isomorphic", [.dataset d, .dataset e] =>
    d.compareBlanks e
  | "urn:ebo:std:rdf#isomorphic", [.dataset d, .graph g]
  | "urn:ebo:std:rdf#isomorphic", [.graph g, .dataset d] => d.compareBlanks ⟨g, []⟩
  | "urn:ebo:std:rdf#isomorphic", [.graph g, .graph h] => isomorphic g h
  | "urn:ebo:std:rdf#dataset", vs => mergeDatasets vs
  | "urn:ebo:std:rdf#selectGraph", [v] => selectGraph v none
  | "urn:ebo:std:rdf#selectGraph", [v, .iri name] => selectGraph v (some name)
  | "urn:ebo:std:rdf#view", [.shape s, .path g p] =>
    if p.predicates.isEmpty then .value (.view ⟨p, g, some s, 1, some 1, none⟩)
    else .value (.view ⟨p, g, some s, 0, none, none⟩)
  | "urn:ebo:std:rdf#view", [.shape s, .access p] =>
    if p.request.isNone then .value (.access { p with view := { p.view with shape := some s } })
    else .ask
  | "urn:ebo:std:rdf#view", [.shape s, .view v] => .value (.view { v with shape := some s })
  | "urn:ebo:std:rdf#unique", [.access p] => accessSingle p
  | "urn:ebo:std:rdf#known", [.access p] =>
    if p.request.isSome then .value (.access p)
    else match p.view.path.ordered.mapM plainTerm with
      | some items => .value (.list items)
      | none => .ask
  | "urn:ebo:std:rdf#complete", [.access p] =>
    if p.request.isSome then .value (.access p) else .value (.bool p.complete)
  | "urn:ebo:std:math#exists", [.access p] => accessExists p
  | "urn:ebo:std:rdf#unique", [.view v] => viewSingle v
  | "urn:ebo:std:rdf#unique", [.projected _ [item]] => .value item
  | "urn:ebo:std:rdf#known", [.projected _ items] => .value (.list items)
  | "urn:ebo:std:rdf#known", [.view v] => match v.path.ordered.mapM plainTerm with
    | some items => .value (.list items)
    | none => .ask
  | "urn:ebo:std:rdf#complete", [.view _]
  | "urn:ebo:std:rdf#complete", [.projected ..] => .value (.bool true)
  | "urn:ebo:std:math#exists", [.view v]
  | "urn:ebo:std:math#exists", [.projected v _] => .value (.bool (!v.path.bag.isEmpty))
  | "urn:ebo:std:rdf#unique", [.path _ p] => single p
  | "urn:ebo:std:rdf#known", [.path _ p] => match p.ordered.mapM plainTerm with
    | some vs => .value (.list vs)
    | none => .ask
  | "urn:ebo:std:rdf#complete", [.path ..] => .value (.bool true)
  | "urn:ebo:std:math#exists", [.path _ p] => .value (.bool (!p.bag.isEmpty))
  | "urn:ebo:std:rdf#unique", [.obligation o]
  | "urn:ebo:std:rdf#known", [.obligation o]
  | "urn:ebo:std:rdf#complete", [.obligation o]
  | "urn:ebo:std:math#exists", [.obligation o] => .value (.obligation o)
  | "urn:ebo:std:collections#graphDelta", [.graph a, .graph b] => .value (fullDelta a b)
  | "urn:ebo:std:collections#applyDelta", [.graph g, .record fs] => applyFullDelta g fs
  | "urn:ebo:std:collections#reverseDelta", [.record fs] => match endpoints fs with
    | some (a, b) => .value (fullDelta b a)
    | none => .ask
  | "urn:ebo:std:rdf#intersectAll", [.list (.rows r :: rest)] => intersectRows r rest
  | "urn:ebo:std:rdf#intersectAll", [.list []] => .fails "expected a nonempty list of rows"
  | "urn:ebo:std:collections#emptyMap", [] => .value (.map [])
  | "urn:ebo:std:collections#put", [.map es, k, v] =>
    withKey k fun t => .map (putInto t k v es)
  | "urn:ebo:std:collections#drop", [.map es, k] =>
    withKey k fun t => .map (es.filter fun e => decide (keyTerm e.1 ≠ some t))
  | "urn:ebo:std:collections#get", [.map es, k] =>
    withKey k fun t => found ((es.find? fun e => decide (keyTerm e.1 = some t)).map (·.2))
  | "urn:ebo:std:collections#get", [.record fields, .str name] =>
    .value (found (fields.lookup name))
  | "urn:ebo:std:collections#entries", [.map es] =>
    .value (.list (es.map fun e => entry e.1 e.2))
  | "urn:ebo:std:collections#entries", [.record fields] =>
    let sorted := sortBy (fun a b => decide (a.1 ≤ b.1)) fields
    .value (.list (sorted.map fun f => entry (.str f.1) f.2))
  | "urn:ebo:std:collections#rowRecords", [.rows r] => rowRecords r
  | "urn:ebo:std:math#signbit", [v] => Decimal.signbit v
  | "urn:ebo:std:math#max", [.list items] => extreme true items
  | "urn:ebo:std:math#max", [a, b] => extreme true [a, b]
  | "urn:ebo:std:math#min", [.list items] => extreme false items
  | "urn:ebo:std:math#min", [a, b] => extreme false [a, b]
  | "urn:ebo:std:math#floor", [v] => floor v
  | "urn:ebo:std:json#null", [] => .value nullValue
  | "urn:ebo:std:json#parseJson", [.str text] => ReadJson.parse text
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
  | "urn:ebo:std:logic#rule", [.pattern p, head] => patternRule p head
  | "urn:ebo:std:logic#rule", [.promised p hs _, head] => patternRule p head (!hs.isEmpty)
  | "urn:ebo:std:logic#rule", [.list body, head] => rule body head
  | "urn:ebo:std:logic#theory", [.list items] => theory items
  | "urn:ebo:std:logic#derive", [.snapshot g _, .theory rs] =>
    derive g rs 1000000
  | "urn:ebo:std:logic#derive(budget)", [.snapshot g _, .theory rs, .int budget] =>
    derive g rs budget
  | "urn:ebo:std:logic#conclusions", [.derivation g] =>
    .value (.graph g)
  | _, _ => .ask

/-- Selection never falls back to another graph. The empty graph is present
when declared, even though it contributes no graph/triple pairs. -/
def selectNamed (d : Rdf.Dataset) (name : String) : Reply :=
  match d.graph (.iri name) with
  | some g => .value (.selected name g.distinct)
  | none => .fails "missing graph"

theorem selectNamed_present (d : Rdf.Dataset) (name : String) (g : Rdf.Graph)
    (found : d.graph (.iri name) = some g) :
    selectNamed d name = .value (.selected name g.distinct) := by
  simp only [selectNamed, found]

theorem selectNamed_missing (d : Rdf.Dataset) (name : String)
    (absent : d.graph (.iri name) = none) :
    selectNamed d name = .fails "missing graph" := by
  simp only [selectNamed, absent]

private def protocolRow : Value → Option Protocol.Row
  | .list [.int (.ofNat x), .int (.ofNat y), .bool answer] => some (x, y, answer)
  | _ => none

private def protocolCheck (iri : String) (args : List Value) : Reply :=
  match iri, args with
  | "urn:ebo:std:discovery#checkRetry", [.bool pending, .bool receipt] =>
    .value (.analysis (.retry (Protocol.checkRetry pending receipt)))
  | "urn:ebo:std:discovery#checkCut", [.list worlds] =>
    match worlds.mapM protocolRow with
    | none => .ask
    | some rows => match Protocol.checkCut rows with
      | .ok cut => .value (.analysis (.cut cut))
      | .error why => .fails why
  | _, _ => .ask

/-- Earlier definitions have priority. A failure or value stops dispatch.
Only an operation outside the current definition passes to the next. -/
private def resolveBuiltin (iri : String) (args : List Value) :
    List (String → List Value → Reply) → Reply
  | [] => .ask
  | f :: rest => match f iri args with
    | .ask => resolveBuiltin iri args rest
    | reply => reply

/-- The standard functions of graphs, patterns and rows, and then those of tensors. The name lists the
named arguments, which follow the others. -/
def relational (iri : String) (args : List Value) : Reply :=
  match iri, args with
  | "urn:ebo:std:relations#edge", [.iri p] => .value (.relationship (.edge p))
  | "urn:ebo:std:tensor#transpose", [.relationship r] => r.transpose
  | "urn:ebo:std:relations#transitive", [.relationship r] => Rdf.Relationship.bounded (.reach false r)
  | "urn:ebo:std:relations#closure", [.relationship r] => Rdf.Relationship.bounded (.reach true r)
  | "urn:ebo:std:rdf#snapshot", [.dataset d] => .value (.snapshot d.default.distinct (.only []))
  | "urn:ebo:std:rdf#snapshot(named)", [.dataset d, .iri name] => selectNamed d name
  | "urn:ebo:std:rdf#match", [.dataset d, .pattern p] =>
    bif p.settled (.only []) then .value (.rows (p.rows d.default.distinct)) else .ask
  | "urn:ebo:std:rdf#match", [.dataset d, .relationship r] => r.matching d.default.distinct
  | "urn:ebo:std:rdf#match", [.selected _ g, .pattern p] =>
    bif p.settled (.only []) then .value (.rows (p.rows g)) else .ask
  | "urn:ebo:std:rdf#match", [.selected _ g, .relationship r] => r.matching g
  | "urn:ebo:std:rdf#asserted", [.selected _ g] => .value (.graph g)
  | "urn:ebo:std:rdf#add", [.selected name g, .graph delta] =>
    .value (.selected name (g.union delta.distinct))
  | "urn:ebo:std:rdf#remove", [.selected name g, .graph delta] =>
    .value (.selected name (g.minus delta.distinct))
  | "urn:ebo:std:rdf#snapshot", [.graph g] => .value (.snapshot g (.only []))
  | "urn:ebo:std:rdf#snapshot(complete)", [.graph g, .bool b] =>
    .value (.snapshot g (bif b then .all else .only []))
  | "urn:ebo:std:rdf#snapshot(complete)", [.graph g, .list ps] => match covered ps with
    | some ps => .value (.snapshot g (.only ps))
    | none => .ask
  | "urn:ebo:std:rdf#match", [.graph g, .relationship r]
  | "urn:ebo:std:rdf#match", [.snapshot g _, .relationship r] => r.matching g
  | "urn:ebo:std:rdf#match", [.materialized v, .relationship r] => r.matching v.facts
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
  | iri, args => resolveBuiltin iri args
    [logic, protocolCheck, Differentials.function, Scored.function, Packed.function, ColumnOps.function, StoredColumns.function,
     TextColumns.function, TextQueries.function, Tables.function, Portable.function,
     TextRuns.function, Xml.function, Attention.function, Linear.function, Labels.function]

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
    "urn:ebo:std:math#singleton", "urn:ebo:std:math#union",
    "urn:ebo:std:math#objects", "urn:ebo:std:math#successors",
    "urn:ebo:std:math#forall",
    "urn:ebo:std:discovery#checkCut", "urn:ebo:std:discovery#checkRetry",
    "urn:ebo:std:rdf#verifyWatch",
    "urn:ebo:std:rdf#current", "urn:ebo:std:collections#materializeCounts",
    "urn:ebo:std:rdf#view", "urn:ebo:std:rdf#dataset", "urn:ebo:std:rdf#selectGraph",
    "urn:ebo:std:rdf#conforms", "urn:ebo:std:rdf#canonicalize",
    "urn:ebo:std:rdf#checkTypes",
    "urn:ebo:std:rdf#triples", "urn:ebo:std:rdf#termInfo", "urn:ebo:std:rdf#termComponents",
    "urn:ebo:std:rdf#snapshot(named)",
    "urn:ebo:std:collections#iterate", "urn:ebo:std:rdf#snapshot",
    "urn:ebo:std:relations#edge", "urn:ebo:std:relations#transitive", "urn:ebo:std:relations#closure",
    "urn:ebo:std:rdf#snapshot(complete,infer)", "urn:ebo:std:rdf#snapshot(incremental)",
    "urn:ebo:std:rdf#snapshot(complete,incremental,infer)",
    "urn:ebo:std:rdf#snapshot(complete,incremental)", "urn:ebo:std:rdf#snapshot(incremental,infer)",
    "urn:ebo:std:rdf#snapshot(complete)", "urn:ebo:std:rdf#match", "urn:ebo:std:rdf#project",
    "urn:ebo:std:rdf#atLeast(by,distinct)", "urn:ebo:std:logic#rule",
    "urn:ebo:std:logic#theory", "urn:ebo:std:logic#derive", "urn:ebo:std:logic#derive(budget)",
    "urn:ebo:std:logic#conclusions", "urn:ebo:std:collections#position",
    "urn:ebo:std:text#format", "urn:ebo:std:rdf#snapshot(infer)",
    "urn:ebo:std:collections#uniqueKeys", "urn:ebo:std:collections#sortOrder",
    "urn:ebo:std:collections#ordered", "urn:ebo:std:collections#first", "urn:ebo:std:collections#take",
    "urn:ebo:std:collections#groupByKey", "urn:ebo:std:collections#indexByKey",
    "urn:ebo:std:collections#concat", "urn:ebo:std:collections#at",
    "urn:ebo:std:rdf#add", "urn:ebo:std:rdf#remove", "urn:ebo:std:rdf#asserted",
    "urn:ebo:std:rdf#isomorphic",
    "urn:ebo:std:rdf#unique", "urn:ebo:std:rdf#otherwise",
    "urn:ebo:std:rdf#known", "urn:ebo:std:rdf#complete", "urn:ebo:std:math#exists",
    "urn:ebo:std:prelude#variant", "urn:ebo:std:prelude#caseOf",
    "urn:ebo:std:prelude#refine", "urn:ebo:std:prelude#checkRefinement",
    "urn:ebo:std:collections#graphDelta", "urn:ebo:std:collections#applyDelta",
    "urn:ebo:std:collections#reverseDelta", "urn:ebo:std:rdf#intersectAll",
    "urn:ebo:std:collections#emptyMap", "urn:ebo:std:collections#put",
    "urn:ebo:std:collections#drop", "urn:ebo:std:collections#get",
    "urn:ebo:std:collections#entries", "urn:ebo:std:collections#rowRecords",
    "urn:ebo:std:math#signbit",
    "urn:ebo:std:math#max", "urn:ebo:std:math#min", "urn:ebo:std:math#floor",
    "urn:ebo:std:json#null", "urn:ebo:std:json#parseJson", "urn:ebo:std:json#toJson", "urn:ebo:std:json#jsonKind", "urn:ebo:std:json#isNull",
    "urn:ebo:std:text#lines", "urn:ebo:std:csv#parseCsv", "urn:ebo:std:csv#toCsv", "urn:ebo:std:math#gcd", "urn:ebo:std:math#lcm", "urn:ebo:std:text#codepoints",
    "urn:ebo:std:text#trim", "urn:ebo:std:text#upper", "urn:ebo:std:text#lower", "urn:ebo:std:text#words", "urn:ebo:std:text#split", "urn:ebo:std:text#join", "urn:ebo:std:text#replace", "urn:ebo:std:text#parseInt"] ++ Packed.names ++ ColumnOps.names
    ++ StoredColumns.names ++ TextColumns.names ++ TextQueries.names ++ Tables.names
    ++ Portable.names ++ TextRuns.names ++ Xml.names ++ Attention.names
    ++ Differentials.names ++ Scored.names ++ Linear.names ++ Dense.names ++ Labels.names

/-- `sum` of a list adds its items to 0 from left to right. -/
def total : List Value → Value → Reply
  | [], sum => .value sum
  | .tensor _ :: _, _ => .ask
  | x :: rest, sum => match binary .add sum x with
    | .value sum => bif sum.scalarFits then total rest sum else .ask
    | r => r

/-- A map over graph keys carries its original axis through further maps. -/
def mappingItems : Value → Option (List Value × (List Value → Value))
  | .list vs => some (vs, Value.list)
  | .mapped v vs => some (vs, Value.mapped v)
  | .view v => do
    let xs ← v.path.ordered.mapM (Shapes.restrict v)
    return (xs.map Value.view, Value.mapped v)
  | _ => none

/-- A finite universal quantifier is ordered. In particular a failing
predicate on a later element is irrelevant after a counterexample. -/
def finiteForall (h : Host) (predicate : Value → Outcome) : List Value → Outcome
  | [] => .ok (.bool true)
  | x :: xs => (predicate x).bind fun v => match v with
    | .bool true => finiteForall h predicate xs
    | .bool false => .ok (.bool false)
    | v => (Reply.need "a finite predicate must return Bool" v.inert).outcome h
        "finite predicate" [v]

theorem finiteForall_stop (h : Host) (predicate : Value → Outcome)
    {x : Value} (rest : List Value) (counterexample : predicate x = .ok (.bool false)) :
    finiteForall h predicate (x :: rest) = .ok (.bool false) := by
  rw [finiteForall, counterexample]
  rfl

theorem finiteForall_true (h : Host) (predicate : Value → Outcome) (xs : List Value)
    (valid : ∀ x ∈ xs, predicate x = .ok (.bool true)) :
    finiteForall h predicate xs = .ok (.bool true) := by
  induction xs with
  | nil => rfl
  | cons x xs ih =>
    obtain ⟨first, rest⟩ := List.forall_mem_cons.mp valid
    rw [finiteForall, first]
    exact ih rest

/-- Standard functions. `f` calls a function value. -/
def standard (h : Host) (f : Value → List Value → Outcome) (iri : String)
    (args : List Value) : Outcome :=
  match iri, args with
  | "urn:ebo:std:math#forall", [.list items, g@(.function [_] _ _)] =>
    finiteForall h (fun x => f g [x]) items
  | "urn:ebo:std:math#mean", [.list items] => Reply.outcome h iri args (Scored.average items)
  | "urn:ebo:std:math#mean", [.mapped _ items] => Reply.outcome h iri args (Scored.average items)
  | "urn:ebo:std:nn#expectation", [.uniform items, g@(.function [_] _ _)] =>
    -- Each invocation receives one entire outcome, including a closure.
    -- Repeated calls inside its body therefore reuse the same draw.
    if items.length ≤ 64 then
      all (fun v => f g [v]) items fun results =>
        Reply.outcome h iri args (Scored.average results)
    else h.call iri args
  | "urn:ebo:std:math#sum", [.list items] => Reply.outcome h iri args (total items (.int 0))
  | "urn:ebo:std:math#sum", [.mapped _ items] => Reply.outcome h iri args (total items (.int 0))
  | "urn:ebo:std:collections#count", [v] => Reply.outcome h iri args <| match v with
    | .list items => .value (.int items.length)
    | .termSet ks => .value (.int ks.length)
    | .rows r => .value (.int r.keys.length)
    | .view v | .projected v _ => .value (.int v.path.keys.length)
    | .path _ p => .value (.int p.keys.length)
    | .access p => accessCount p
    | .obligation o => .value (.obligation { o with operation := .count })
    | .dataset d => .value (.int d.tripleCount)
    | .graph g => .value (.int g.length)
    | .tensor ⟨_, d :: _, _⟩ => .value (.int d)
    | v => .need "a list" v.inert
  | "urn:ebo:std:collections#map", [g, v] => match mappingItems v with
    | some (items, finish) => all (fun v => f g [v]) items fun vs => .ok (finish vs)
    | none => Reply.outcome h iri args (.need "a list" v.simple)
  | "urn:ebo:std:collections#iterate", [v, n, g] => match n, g with
    | .int (.ofNat steps), .function [_, _] _ _ => repeated (fun v i => f g [v, i]) steps steps v
    | .int _, .function .. => .failed "iterate needs a count and a function of two arguments"
    | n, g => Reply.outcome h iri args (.need "a count and a function" (n.inert && g.inert))
  | iri, args => Reply.outcome h iri args (relational iri args)

/-- Counting changes the request while retaining the evidence for invalidity. -/
theorem count_obligation (h : Host) (f : Value → List Value → Outcome) (o : Obligation) :
    standard h f "urn:ebo:std:collections#count" [.obligation o] =
      .ok (.obligation { o with operation := .count }) := by rfl

/-- No observer clears the invalid request or forces a fallback. -/
theorem observe_obligation (h : Host) (o : Obligation) (fallback : Unit → Outcome) :
    observeDefault h (.obligation o) fallback = .ok (.obligation o) ∧
    logic "urn:ebo:std:rdf#unique" [.obligation o] = .value (.obligation o) ∧
    logic "urn:ebo:std:rdf#known" [.obligation o] = .value (.obligation o) ∧
    logic "urn:ebo:std:rdf#complete" [.obligation o] = .value (.obligation o) ∧
    logic "urn:ebo:std:math#exists" [.obligation o] = .value (.obligation o) :=
  ⟨rfl, rfl, rfl, rfl, rfl⟩

/-- Call a value. `ev` evaluates with one step less. -/
def apply (h : Host) (ev : Env → Expr → Outcome) (f : Value) (args : List Value) : Outcome :=
  match f with
  | .function params body env =>
    bif params.length == args.length then ev (.values (params.zip args) :: env) body
    else .failed "wrong number of arguments"
  | .derivative op fn => Reply.outcome h "call" (f :: args) (Differentials.run op fn args)
  | .relationship r => Reply.outcome h "call" (f :: args) (useRelationship r args)
  | f => Reply.outcome h "call" (f :: args) (.need "a function"
    (match f with | .list _ => true | f => f.simple))

/-- Whether an environment is that of a file or of blocks in it, and not of a
call. Such code runs once. -/
def Env.once : Env → Bool
  | [] => true
  | .watchTargets _ :: rest => once rest
  | .defs _ :: rest => once rest
  | .values _ :: _ => false

def Rdf.Term.closed : Rdf.Term → Bool
  | .blank _ => false
  | .quoted s _ o => s.closed && o.closed
  | _ => true

/-- The declaration supplies keys in axis order. It never sorts them. -/
def matrixAxes (m : Exact.Matrix) (rows cols : Value) : Reply :=
  match rows, cols with
  | .list rs, .list cs =>
    match rs.mapM Value.asTerm, cs.mapM Value.asTerm with
    | some r, some c =>
      let fits := fun (keys old : List Rdf.Term) (n : Nat) =>
        keys.length == n && keys.eraseDups.length == n && (old.isEmpty || decide (keys = old))
      if m.isReal && fits r m.rowKeys m.rows.length && fits c m.columnKeys m.width then
        .value (.matrix { m with rowKeys := r, columnKeys := c })
      else .fails "matrix type or key mismatch"
    | _, _ => .ask
  | _, _ => .ask

def labelMatrix (v rows cols : Value) (other : Outcome) : Outcome :=
  match v with
  | .matrix m => match matrixAxes m rows cols with
    | .value w => .ok w
    | .fails why => .failed why
    | .ask => other
  | _ => other

/-- A scoped contract may return the original value only after an
established check. Unproven and rejected values need the host. -/
def establishes (env : Env) (type : Expr) (v view : Value) : Bool :=
  let selected := SimpleEntailment.selected view
  match selected, v.asTerm, graphAnnotation 12 env type with
  | some g, some t, some ty => ty.accepts g t
  | _, _, _ => false

/-- The value that a declared type accepts, which is a new tensor for a list
with a tensor type. `ev` evaluates the type, and `other` is for what this file
cannot tell. -/
def declared (ev : Env → Expr → Outcome) (env : Env) (type : Expr) (v : Value)
    (other : Outcome) : Outcome :=
  let tensor (s : String) (keys : List Value) : Outcome :=
    match Dense.dtype s with
    | some t => match tensorType t keys v with
      | .value w => .ok w
      | .fails why => .failed why
      | .ask => other
    | none => other
  let whole : Outcome := (ev env type).bind fun t => match hasType 64 t v with
    | some true => .ok v
    | some false => .failed "wrong type"
    | none => other
  match type with
  | .call (.std "urn:ebo:std:collections#at") [source, target] =>
    (ev env source).bind fun view =>
      bif establishes env target v view then .ok v else other
  | .call (.std "urn:ebo:std:types#Matrix") [.std "urn:ebo:std:types#Rational", rs, cs] =>
    (ev env rs).bind fun rows => (ev env cs).bind fun cols => labelMatrix v rows cols other
  | .index (.std s) key => bif (Dense.dtype s).isSome then
      (ev env key).bind fun k => tensor s [k]
    else whole
  | .items (.std s) keys => bif (Dense.dtype s).isSome then all (ev env) keys (tensor s)
    else whole
  | _ => whole

/-! ### Tagged unions and refinements -/

/-- Check a payload that needs no coercion. Nested Self uses the original
schema, including inside product fields. The outer payload has depth zero. -/
def sumPayload (schema : List (String × Value)) : Nat → Value → Value → Option Bool
  | 0, _, _ => none
  | d + 1, desc, v => match desc, v with
    | .str "Self", .record item => do
      let .str tag ← item.lookup "tag" | return false
      let some t := schema.lookup tag | return false
      let some child := item.lookup "value" | return false
      sumPayload schema d t child
    | .record types, .record fields =>
      every (types.map fun (name, t) => match fields.lookup name with
        | some child => sumPayload schema d t child
        | none => some false)
    | .std s, v => hasType 1 (.std s) v
    | _, _ => none

def validVariant (schema : List (String × Value)) (tag : String) (v : Value) : Option Bool :=
  match schema.lookup tag with
  | none => some false
  | some t => sumPayload schema 65 t v

/-- Only the selected handler runs. The runtime checks the payload before it
evaluates the handler record. A refinement check reruns its predicate. -/
inductive Contract where
  | construct | dispatch | establish | recheck

def contractCall (iri : String) : List Expr → Option (Contract × Expr × Expr × Expr)
  | [a, b, c] => match iri with
    | "urn:ebo:std:prelude#variant" => some (.construct, a, b, c)
    | "urn:ebo:std:prelude#caseOf" => some (.dispatch, a, b, c)
    | "urn:ebo:std:prelude#refine" => some (.establish, a, b, c)
    | "urn:ebo:std:prelude#checkRefinement" => some (.recheck, a, b, c)
    | _ => none
  | _ => none

def Contract.accepts : Contract → Value → Bool
  | .construct, .record _ | .dispatch, .record _
  | .establish, .iri _ | .recheck, .iri _ => true
  | _, _ => false

inductive Pending where
  | build (schema : List (String × Value)) (tag : String)
  | handle (keys : List String) (tag : String) (payload : Value)
  | predicate (law : String) (test : Value) (checking : Bool)

def Contract.prepare : Contract → Value → Value → Option Pending
  | .construct, .record schema, .str tag => some (.build schema tag)
  | .dispatch, .record schema, .record item => do
    let .str tag ← item.lookup "tag" | none
    let v ← item.lookup "value"
    guard (validVariant schema tag v == some true)
    return .handle (schema.map Prod.fst) tag v
  | .establish, .iri law, test => some (.predicate law test false)
  | .recheck, .iri law, test => some (.predicate law test true)
  | _, _, _ => none

def subjectOf (law : String) (checking : Bool) (v : Value) : Option Value :=
  bif checking then match v with
    | .record receipt => do
      let .iri evidence ← receipt.lookup "law" | none
      guard (evidence == law)
      receipt.lookup "value"
    | _ => none
  else some v

def refinement (law : String) (checking : Bool) (v : Value) : Value → Outcome
  | .bool true => bif checking then .ok v
      else .ok (.record [("law", .iri law), ("value", v)])
  | .bool false => .failed "refinement refuted"
  | _ => .unknown "refinement predicate"

def Pending.finish (invoke : Value → List Value → Outcome) : Pending → Value → Outcome
  | .build schema tag, v => match validVariant schema tag v with
    | some true => .ok (.record [("tag", .str tag), ("value", v)])
    | some false => .failed "invalid variant"
    | none => .unknown "variant payload"
  | .handle keys tag payload, .record handlers =>
    if namesDiffer keys (handlers.map Prod.fst) then .failed "handlers do not match the schema"
    else match handlers.lookup tag with
      | some f => invoke f [payload]
      | none => .failed "missing handler"
  | .handle .., _ => .unknown "handler record"
  | .predicate law test checking, v => match subjectOf law checking v with
    | some x => (invoke test [x]).bind (refinement law checking x)
    | none => .unknown "refinement evidence"

def evalContract (ev : Expr → Outcome) (invoke : Value → List Value → Outcome)
    (op : Contract) (a b c : Expr) : Outcome :=
  (ev a).bind fun x =>
    bif op.accepts x then (ev b).bind fun y =>
      match op.prepare x y with
      | some action => (ev c).bind (action.finish invoke)
      | none => .unknown "contract arguments"
    else .unknown "contract identity"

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

/-- A raw subject selection has a source-site label that a reflected syntax
tree does not contain. These immediate observers consume the set of keys and
never expose the labelled traversal itself. -/
def subjectObservation (iri : String) : List Expr → Option (Expr × Expr)
  | [.call (.std "urn:ebo:std:relations#subjects") [source, selector]] =>
    if ["urn:ebo:std:rdf#known", "urn:ebo:std:rdf#complete", "urn:ebo:std:math#exists",
        "urn:ebo:std:collections#count", "urn:ebo:std:rdf#unique"].contains iri
    then some (source, selector) else none
  | _ => none

/-- Restrict the domain to IRIs. A unary pattern contributes one subject per
key, regardless of the number of assignments witnessing that key. -/
def subjectKeys (g : Rdf.Graph) (c : Rdf.Coverage) : Value → Option (List String)
  | .list vs => do
    let keys ← vs.mapM fun v => match v with
      | .iri s => some s
      | _ => none
    guard (keys.eraseDups.length = keys.length)
    return sortBy (fun a b => decide (a ≤ b)) keys
  | .pattern p => do
    guard (p.columns.length = 1 ∧ p.settled c = true)
    (p.rows g).keys.mapM fun row => match row with
      | [.iri s] => some s
      | _ => none
  | .iri cls => do
    let edges := g.filter fun t =>
      t.p == "http://www.w3.org/1999/02/22-rdf-syntax-ns#type" && decide (t.o = .iri cls)
    let keys ← edges.mapM fun t => match t.s with
      | .iri s => some s
      | _ => none
    return sortBy (fun a b => decide (a ≤ b)) keys.eraseDups
  | _ => none

/-- A unary body can have several private assignments for one key.
Keep all of them for later path composition. Class and explicit selectors
give one witness per subject. -/
def subjectBag (g : Rdf.Graph) (selector : Value) : Option (List Rdf.Term) := do
  let rows (p : Rdf.Plan) : Option (List Rdf.Term) := do
    guard (p.columns.length = 1)
    (p.rows g).bag.mapM fun
      | [.iri s] => some (Rdf.Term.iri s)
      | _ => none
  match selector with
  | .pattern (.body p) => rows (.body p)
  | .promised (.body p) hs _ =>
    guard ((p.rows g).provesClasses g hs)
    rows (.body p)
  | .list _ | .iri _ => return (← subjectKeys g .all selector).map Rdf.Term.iri
  | _ => none

def subjects (site : Nat) : List Value → Reply
  | [.graph g, selector] | [.snapshot g .all, selector] =>
    match subjectBag g selector with
    | some bag =>
      let path : Rdf.ClosedPath := ⟨s!"subjects@{site}", [], bag⟩
      .value (.view ⟨path, g, none, 0, none, some site⟩)
    | none => .ask
  | _ => .ask

def observeSubjects (iri : String) (source selector : Value) : Reply :=
  let keys := match source with
    | .graph g => subjectKeys g (.only []) selector
    | .snapshot g .all => subjectKeys g .all selector
    | .materialized v => match v.coverage with
      | .all => subjectKeys v.facts .all selector
      | _ => none
    | _ => none
  match keys with
  | none => .ask
  | some ks => match iri, ks with
    | "urn:ebo:std:rdf#known", _ => .value (.list (ks.map Value.iri))
    | "urn:ebo:std:rdf#complete", _ => .value (.bool true)
    | "urn:ebo:std:math#exists", _ => .value (.bool (!ks.isEmpty))
    | "urn:ebo:std:collections#count", _ => .value (.int ks.length)
    | "urn:ebo:std:rdf#unique", [s] => .value (.iri s)
    | _, _ => .ask

/-- The syntax tree retains the name and the colon of each field. Only flatten
record spreads. A tuple contributes positional arguments and needs a different rule. -/
def recordPart : Expr → Option Expr
  | .other "Spread" _ [e] => some e
  | .other "NamedArgument" text [e] => match text.splitOn " " with
    | [name, ":"] => some (.record [(name, e)])
    | _ => none
  | _ => none

def recordFields : List Value → Option (List (String × Value))
  | [] => some []
  | .record fs :: rest => (recordFields rest).map (fs ++ ·)
  | _ => none

def mergeRecords (parts : List Value) : Reply :=
  match recordFields parts with
  | some fs =>
    bif (fs.map Prod.fst).eraseDups.length == fs.length then
      .value (.record (sortBy (fun a b => decide (a.1 ≤ b.1)) fs))
    else .fails "duplicate record field"
  | none => .ask

def projectionName : Expr → Option String
  | .other "ProjectionItem" name [] =>
    if name ≠ "" ∧ (name.splitOn " ").length = 1 ∧ (name.splitOn ":").length = 1
    then some name else none
  | _ => none

def selectFields (names : List String) : List Value → Reply
  | [.record fs] =>
    bif names.all (fun n => (fs.lookup n).isSome) then
      .value (.record (fs.filter fun f => names.contains f.1))
    else .fails "missing record field"
  | _ => .ask

/-- One projection item keeps its output label, relative path and any
nested selection separate. -/
def pathItem : Expr → Option (String × List String × Option (List Expr))
  | .other "ProjectionItem" text parts => do
    let nested ← match parts with
      | [] => some none
      | [.other "ProjectionFields" _ fs] => some (some fs)
      | _ => none
    let words := (text.splitOn " ").filter (· != "::")
    let (name, key) ← match words with
      | [name] => some (name, name)
      | [name, ":", key] => some (name, key)
      | _ => none
    let names := (key.splitOn "::").filter (· != "")
    guard (!names.isEmpty)
    return (name, names, nested)
  | _ => none

/-- Shape field names take priority. A plain path requires a unique
default vocabulary in the calling module, as in a direct member read. -/
private def projectedStep (base : String) (p : ShapedPath) (key : String) :
    Option ShapedPath := do
  if p.shape.isSome then return ← Shapes.follow p key none
  guard (!base.isEmpty && !key.isEmpty)
  let .value (.view next) := Shapes.step p key (some (base ++ key)) | none
  return next

/-- Each subject gets an independent record. Restrict before walking the
fields so a multi-subject projection never takes a Cartesian product. -/
def projectView (base : String) : Nat → ShapedPath → List Expr → Option Value
  | 0, _, _ => none
  | fuel + 1, v, parts => do
    let items ← parts.mapM pathItem
    guard (items.length * v.path.keys.length ≤ 1048576)
    let keys := items.map Prod.fst
    guard (keys.eraseDups.length = keys.length)
    let rows ← v.path.ordered.mapM fun k => do
      let subject ← Shapes.restrict v k
      let fields ← items.mapM fun (name, steps, nested) => do
        let path ← steps.foldlM (projectedStep base) subject
        let value ← match nested with
          | none => some (Value.view path)
          | some fs => projectView base fuel path fs
        return (name, value)
      return Value.record (sortBy (fun a b => decide (a.1 ≤ b.1)) fields)
    return .projected v rows

def projection (base : String) (parts : List Expr) : List Value → Reply
  | [.view v] => match projectView base 32 v parts with
    | some result => .value result
    | none => .ask
  | vs => match parts.mapM projectionName with
    | some names => selectFields names vs
    | none => .ask

/-- A dynamic predicate or relationship is evaluated after its receiver.
A string denotes one member. Never interpret a string as a chain of selectors. -/
def computed : List Value → Reply
  | [v, .relationship r] => useRelationship r [v]
  | [.path g p, .iri predicate] => stepped "" predicate (.path g p)
  | [.access p, .iri predicate] => Shapes.accessStep p "" (some predicate)
  | [.view v, .iri predicate] => Shapes.step v "" (some predicate)
  | [.record fs, .str name] | [.record fs, .iri name] =>
    if name != "" && (name.splitOn "::").length == 1 then member name (.record fs)
    else .ask
  | [.view v, .str name] =>
    if name != "" && (name.splitOn "::").length == 1 then Shapes.step v name none else .ask
  | _ => .ask

/-- Only inline constructors and aliases in the same declaration frame
can be expanded. Reversing swaps the endpoints after evaluating both
arguments in their original order. -/
private def compactSource (ds : List (Nat × Expr)) : Nat → Expr → Option (Expr × Expr × Bool)
  | 0, _ => none
  | d + 1, .name id => (lookup ds id).bind (compactSource ds d)
  | _ + 1, .call (.std "urn:ebo:std:collections#compactDelta") [a, b] =>
    some (a, b, false)
  | d + 1, .call (.std "urn:ebo:std:collections#reverseDelta") [patch] => do
    let (a, b, reverse) ← compactSource ds d patch
    return (a, b, !reverse)
  | _ + 1, _ => none

def applyPatch (env : Env) (base patch : Expr) : List Expr × (List Value → Reply) :=
  let source := match env with
    | .defs ds :: _ => if env.once then compactSource ds 12 patch else none
    | _ => none
  match source with
  | some (a, b, reverse) =>
    ([base, a, b], fun
      | [.graph g, .graph start, .graph finish] =>
        if reverse then replayCompact g finish start else replayCompact g start finish
      | _ => .ask)
  | none =>
    ([base, patch], fun
      | [.graph g, .record fields] => applyFullDelta g fields
      | _ => .ask)

/-- Decode the supported structural forms before evaluating their operands. -/
def recordOperation (env : Env) (text : String) : String → List Expr → Option (List Expr × (List Value → Reply))
  | "Literal", [] => do
    let bs ← Packed.literal text
    return ([], fun _ => .value (.bytes bs))
  | "Computed", [receiver, key] | "Select", [receiver, key] =>
    some ([receiver, key], computed)
  | "ApplyPatch", [base, patch] => some (applyPatch env base patch)
  | "SimpleEntailment", [a, b] => some ([a, b], SimpleEntailment.evaluate)
  | "Capture", [arg] =>
    -- A captured logical variable is not a fresh pattern slot.
    some ([arg], fun
      | [.variable _] => .fails "capture requires an RDF term"
      | [v] => bif v.asTerm.isSome then .value v else .ask
      | _ => .ask)
  | "ReflectRules", [.int (.ofNat site), arg] =>
    if Env.once env then some ([arg], Reflection.reflect site) else none
  | "Subjects", [.int (.ofNat site), source, selector] =>
    some ([source, selector], subjects site)
  | "Binary", [a, b] => do
    if text = "^" then
      return ([a, b], fun
        | [x, y] => Decimal.power x y
        | _ => .ask)
    guard (text = "<:")
    let lhs ← GraphSignature.read 12 env a
    let rhs ← GraphSignature.read 12 env b
    guard (lhs.size ≤ 4096 ∧ rhs.size ≤ 4096)
    let answer ← lhs.subtype 12 rhs
    return ([], fun _ => .value (.bool answer))
  | "Structure", parts => do
    let ty ← GraphType.record parts
    return ([], fun _ => .value (.contract ty))
  | "Shape", parts => do
    let schema ← Shapes.read env parts
    return ([], fun _ => .value (.shape schema))
  | "Promised", body :: hints => do
    let entries ← hints.mapM fun
      | .tuple [.str name, ty, .int (.ofNat site)] => do
        return ((name, ← graphAnnotation 12 env ty), (name, site))
      | _ => none
    let hs := entries.map Prod.fst
    return ([body], fun
      | [.pattern p] => bif hs.all (fun h => p.columns.contains h.1)
          then .value (.promised p hs (entries.map Prod.snd)) else .ask
      | _ => .ask)
  | "Record", parts => do
    let es ← parts.mapM recordPart
    return (es, mergeRecords)
  | "Projection", .str base :: e :: parts => do
    guard ((parts.mapM pathItem).isSome)
    return ([e], projection base parts)
  | _, _ => none

/-- A spread is evaluated once, before evaluating the callee. A tuple is
positional. A record needs exactly the declared names, in any order. -/
def spreadArgs (params : List String) : Value → Option (List Value)
  | .tuple vs => if vs.length = params.length then some vs else none
  | .record fs => do
    guard (!namesDiffer params (fs.map Prod.fst))
    params.mapM fun name => fs.lookup name
  | _ => none

/-- The two-argument quantifier quotes its predicate. Only the unary path
observer can be evaluated here. -/
def eager (iri : String) (args : List Expr) : Bool :=
  -- The view is checked before evaluating the seeds, then the predicate.
  -- Restrict later inputs to literals unless the graph is closed already.
  (iri != "urn:ebo:std:math#objects" || match args with
    | [_, .iri _, .iri _] => true
    | _ => false) &&
  (iri != "urn:ebo:std:math#successors" || match args with
    | [.graph _, _, .iri _] | [.dataset _, _, .iri _] => true
    | _ => false) &&
  (iri != "urn:ebo:std:math#signbit" || args.length == 1) &&
  (iri != "urn:ebo:std:math#singleton" || args.length == 1) &&
  (iri != "urn:ebo:std:math#union" || args.length == 2) &&
  -- A non-lambda predicate is rejected before evaluating the domain.
  (iri != "urn:ebo:std:math#forall" || match args with
    | [_, .lam [_] _] => true
    | _ => false) &&
  -- Rust checks the name before loading the data. A literal IRI cannot
  -- itself fail or depend on a host, so only that case is eager here.
  (iri != "urn:ebo:std:rdf#snapshot(named)" ||
    (match args with | [_, .iri _] => true | _ => false)) &&
  -- data_arg validates each item before evaluating the next. All
  -- nonfinal arguments must already be known graph constructors.
  (iri != "urn:ebo:std:rdf#dataset" || (!args.isEmpty && args.dropLast.all fun
    | .graph _ | .dataset _ => true
    | _ => false)) &&
  (iri != "urn:ebo:std:rdf#selectGraph" || match args with
    | [_] | [_, .iri _] => true
    | _ => false) &&
  -- An unsupported vocabulary can reject before the policy is evaluated.
  (iri != "urn:ebo:std:tensor#categorical(unknown)" || match args with
    | [_, _, .iri _] | [_, _, .str "error"] => true
    | _ => false) &&
  Differentials.arity iri args.length &&
  -- Rust validates route length before evaluating the named size.
  (iri != "urn:ebo:std:nn#scatterAdd(size)" || match args with
    | [_, _, .int _] => true
    | _ => false) &&
  (iri != "urn:ebo:std:nn#shard" || args.length == 2) &&
  (iri != "urn:ebo:std:nn#topByScore" || args.length == 2) &&
  (iri != "urn:ebo:std:random#uniform" || args.length == 1) &&
  (iri != "urn:ebo:std:nn#expectation" || args.length == 2) &&
  (iri != "urn:ebo:std:discovery#checkCut" || args.length == 1) &&
  (iri != "urn:ebo:std:discovery#checkRetry" || args.length == 2) &&
  (iri != "urn:ebo:std:rdf#termComponents" || args.length == 1) &&
  (iri != "urn:ebo:std:rdf#conforms" || args.length == 2) &&
  (iri != "urn:ebo:std:rdf#checkTypes" || args.length == 2) &&
  defined.contains iri && (iri != "urn:ebo:std:math#exists" || args.length == 1)

def evalWith (h : Host) (ev : Env → Expr → Outcome) (env : Env) (e : Expr) : Outcome :=
  match e with
  | .int n => .ok (.int n)
  | .decimal s => (Dense.literal s).outcome h s!"the number {s}" []
  | .str s => .ok (.str s)
  | .bool b => .ok (.bool b)
  | .iri s => .ok (.iri s)
  | .std s => .ok (if s = "urn:ebo:implicit:imaginary" then .complex ⟨0, 1, 1⟩ else .std s)
  | .name id => match find env id with
    | some (.value v) => .ok v
    | some (.code e scope) =>
      bif strictCycle id e scope then .failed "strict initialization cycle" else ev scope e
    | none => h.eval env (.name id)
  | .member e name => match publicSelection env e name with
    | some (scope, body) => ev scope body
    | none => match watchSelection env e with
      | some (scope, arg) => (ev scope arg).bind fun v =>
        (WatchCalls.changeField name v).outcome h s!"watchChanges::{name}" [v]
      | none => (ev env e).bind fun v => (member name v).outcome h s!"::{name}" [v]
  | .step e name iri => match publicSelection env e name with
    | some (scope, body) => ev scope body
    | none => match watchSelection env e with
      | some (scope, arg) => (ev scope arg).bind fun v =>
        (WatchCalls.changeField name v).outcome h s!"watchChanges::{name}" [v]
      | none => (ev env e).bind fun v => (stepped name iri v).outcome h s!"::{name}" [v]
  | .spreadCall f params source => (ev env source).bind fun v =>
    match spreadArgs params v with
    | some vs => (ev env f).bind fun fn => apply h ev fn vs
    | none => .unknown "spread arguments"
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
        | none => match defaultPath iri args with
          | some (p, other) => (ev env p).bind fun v =>
            observeDefault h v (fun _ => ev env other)
          | none => match contractCall iri args with
            | some (op, a, b, c) => evalContract (ev env) (apply h ev) op a b c
            | none => match subjectObservation iri args with
              | some (source, selector) => (ev env source).bind fun g =>
                (ev env selector).bind fun s =>
                  (observeSubjects iri g s).outcome h "subject observation" [g, s]
              | none => match WatchCalls.site env iri args with
                | some (site, inputs) => all (ev env) inputs fun values =>
                  (WatchCalls.evaluate site values).outcome h iri values
                | none =>
                  bif eager iri args then all (ev env) args (standard h (apply h ev) iri)
                  else h.eval env (.call (.std iri) args)
    | f => all (ev env) args (apply h ev f)
  | .index e key => (ev env e).bind fun v => (ev env key).bind fun k =>
    (at_ v k).outcome h "index" [v, k]
  | .items e keys => (ev env e).bind fun v => all (ev env) keys fun ks =>
    (Labels.select v ks).outcome h "index" (v :: ks)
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
  | .exports defs names => h.eval env (.exports defs names)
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
  | .dataset d =>
    -- A call may create a fresh blank scope. No constant describes that.
    bif Env.once env || d.blankCount == 0 then .ok (.dataset d)
    else h.eval env (.dataset d)
  | .graph facts =>
    -- Each run of a graph literal makes new blank nodes.
    bif Env.once env || facts.all fun t => t.s.closed && t.o.closed then
      .ok (.graph (Rdf.Graph.distinct facts))
    else h.eval env (.graph facts)
  | .pattern columns body => all (ev env) body fun vs =>
    (lowered columns vs).outcome h "pattern" vs
  | .other kind text parts => match recordOperation env text kind parts with
    | some (es, operation) => all (ev env) es fun vs => (operation vs).outcome h kind vs
    | none => h.eval env (.other kind text parts)

/-- A forced cycle fails at every host, without invoking the recursive evaluator. -/
theorem strict_cycle_failure (h : Host) (ev : Env → Expr → Outcome) (env scope : Env)
    (id : Nat) (e : Expr) (binding : find env id = some (.code e scope))
    (cycle : strictCycle id e scope = true) :
    evalWith h ev env (.name id) = .failed "strict initialization cycle" := by
  simp [evalWith, binding, cycle]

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

def Program.env (p : Program) : Env :=
  WatchCalls.scope p.defs p.results p.statements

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

theorem le_finish {f g : Value → List Value → Outcome} (fg : ∀ v vs, (f v vs).le (g v vs))
    (action : Pending) (v : Value) :
    (action.finish f v).le (action.finish g v) := by
  unfold Pending.finish
  split
  · exact .refl _
  · split
    · exact .refl _
    · split
      · exact fg _ _
      · exact .refl _
  · exact .refl _
  · split
    · exact le_bind (fg _ _) fun _ => .refl _
    · exact .refl _

theorem le_contract {ev ev' : Expr → Outcome} (le : ∀ e, (ev e).le (ev' e))
    {f g : Value → List Value → Outcome} (fg : ∀ v vs, (f v vs).le (g v vs))
    (op : Contract) (a b c : Expr) :
    (evalContract ev f op a b c).le (evalContract ev' g op a b c) := by
  unfold evalContract
  refine le_bind (le a) fun x => ?_
  cases op.accepts x
  · exact .refl _
  · refine le_bind (le b) fun y => ?_
    cases op.prepare x y
    · exact .refl _
    · exact le_bind (le c) (le_finish fg _)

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

theorem le_finiteForall (h : Host) {p q : Value → Outcome}
    (le : ∀ x, (p x).le (q x)) : ∀ xs,
      (finiteForall .unknown p xs).le (finiteForall h q xs)
  | [] => .refl _
  | x :: xs => le_bind (le x) fun v => by
    split
    · exact le_finiteForall h le xs
    · exact .refl _
    · exact le_reply _ _ _ _

theorem le_standard (h : Host) {f g : Value → List Value → Outcome}
    (fg : ∀ v vs, (f v vs).le (g v vs)) (iri : String) (args : List Value) :
    (standard .unknown f iri args).le (standard h g iri args) := by
  unfold standard
  split
  · exact le_finiteForall h (fun _ => fg _ _) _
  · exact le_reply _ _ _ _
  · exact le_reply _ _ _ _
  · split
    · exact le_all (fun _ => fg _ _) _ fun _ => le_reply _ _ _ _
    · exact le_unknown _ _
  · exact le_reply _ _ _ _
  · exact le_reply _ _ _ _
  · exact le_reply _ _ _ _
  · split
    · exact le_all (fun _ => fg _ _) _ fun _ => .refl _
    · exact le_reply _ _ _ _
  · split
    · exact le_repeated (fun _ _ => fg _ _) _ _ _
    · exact .refl _
    · exact le_reply _ _ _ _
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
      (match Dense.dtype s with
        | some t => match tensorType t keys v with
          | .value w => Outcome.ok w
          | .fails why => .failed why
          | .ask => a
        | none => a).le
      (match Dense.dtype s with
        | some t => match tensorType t keys v with
          | .value w => Outcome.ok w
          | .fails why => .failed why
          | .ask => b
        | none => b) := by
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
  have labels : ∀ rows cols, (labelMatrix v rows cols a).le (labelMatrix v rows cols b) := by
    intro rows cols
    unfold labelMatrix
    split
    · split
      · exact .refl _
      · exact .refl _
      · exact other
    · exact other
  unfold declared
  dsimp only
  split
  · rename_i source target
    refine le_bind (le env source) fun view => ?_
    cases establishes env target v view
    · exact other
    · exact .refl _
  · exact le_bind (le _ _) fun _ => le_bind (le _ _) fun _ => labels _ _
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
      | code e scope =>
        change (bif strictCycle id e scope then Outcome.failed "strict initialization cycle"
          else ev scope e).le
          (bif strictCycle id e scope then Outcome.failed "strict initialization cycle"
            else ev' scope e)
        cases cycle : strictCycle id e scope
        · simpa only [cycle, cond_false] using le scope e
        · simp only [cycle, cond_true]
          exact .refl _
  case member | step =>
    split
    · exact le _ _
    · split <;> exact le_bind (le _ _) fun _ => le_reply _ _ _ _
  case neg => exact le_bind (le _ _) fun _ => le_reply _ _ _ _
  case spreadCall f params source =>
    refine le_bind (le _ _) fun v => ?_
    cases spreadArgs params v
    · exact .refl _
    · exact le_bind (le _ _) fun _ => le_apply h le _ _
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
          cases defaultPath _ _ with
          | some parts =>
            refine le_bind (le _ _) fun v => ?_
            unfold observeDefault
            split
            · split
              · exact le _ _
              · exact le_reply _ _ _ _
            · split
              · exact le _ _
              · exact le_reply _ _ _ _
            · split
              · exact le _ _
              · exact le_reply _ _ _ _
            · split
              · exact le _ _
              · exact le_reply _ _ _ _
            · exact .refl _
            · exact .refl _
          | none =>
            cases contractCall _ _ with
            | some parts => exact le_contract (le _) (le_apply h le) _ _ _ _
            | none =>
              cases subjectObservation _ _ with
              | some parts =>
                exact le_bind (le _ _) fun _ => le_bind (le _ _) fun _ => le_reply _ _ _ _
              | none =>
                cases WatchCalls.site _ _ _ with
                | some parts => exact le_all (le _) _ fun _ => le_reply _ _ _ _
                | none =>
                  cases eager _ _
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
  case exports => exact le_unknown _ _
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
  case dataset d =>
    cases (Env.once env || d.blankCount == 0)
    · exact le_unknown _ _
    · exact .refl _
  case graph facts =>
    cases (Env.once env || facts.all fun t => t.s.closed && t.o.closed)
    · exact le_unknown _ _
    · exact .refl _
  case pattern => exact le_all (le _) _ fun _ => le_reply _ _ _ _
  case other kind text parts =>
    cases recordOperation env text kind parts with
    | some plan => exact le_all (le _) _ fun _ => le_reply _ _ _ _
    | none => exact le_unknown _ _
  all_goals exact .refl _

theorem le_eval (h : Host) : ∀ (n m : Nat) (_ : n ≤ m) (env : Env) (e : Expr),
    (eval .unknown n env e).le (eval h m env e)
  | 0, _, _, _, _ => le_limit _
  | n + 1, m + 1, nm, env, e =>
    le_evalWith h (le_eval h n m (Nat.le_of_succ_le_succ nm)) env e

/-! ### Screening candidates for the runtime comparison

The open-program identities quantify over all mathematical integers. A
size guard in `integers` would break those identities at arbitrary inputs.
Instead, the example reporter screens each demanded scalar result before
offering a candidate. A rejection has no theorem. The original expression
is still reduced independently by the kernel in `Program.answer_final`. -/
def Outcome.screen : Outcome → Outcome
  | .ok v => bif v.scalarFits then .ok v else .unknown "exact scalar outside runtime budget"
  | other => other

theorem Outcome.screen_le (o : Outcome) : o.screen.le o := by
  cases o with
  | ok v =>
    simp only [Outcome.screen]
    cases v.scalarFits
    · exact le_unknown _ _
    · exact .refl _
  | failed _ => exact .refl _
  | unknown _ => exact .refl _
  | limit => exact .refl _

def candidateAt : Nat → Env → Expr → Outcome
  | 0, _, _ => .limit
  | n + 1, env, e => (evalWith .unknown (candidateAt n) env e).screen

theorem candidateAt_le : ∀ (n : Nat) (env : Env) (e : Expr),
    (candidateAt n env e).le (eval .unknown n env e)
  | 0, _, _ => .refl _
  | n + 1, env, e => by
    let raw := evalWith .unknown (candidateAt n) env e
    have step : raw.le (eval .unknown (n + 1) env e) :=
      le_evalWith .unknown (candidateAt_le n) env e
    change raw.screen.le _
    intro settled
    have eq : raw = raw.screen := raw.screen_le settled
    have ready : raw.settled = true := (congrArg Outcome.settled eq).trans settled
    exact (step ready).trans eq

def Program.candidate (p : Program) (limit i : Nat) : Outcome :=
  match p.results[i]? with
  | some (_, e) => candidateAt limit p.env e
  | none => .failed "no such result"

theorem Program.candidate_le (p : Program) (n i : Nat) :
    (p.candidate n i).le (p.answer .unknown n i) := by
  unfold Program.candidate Program.answer
  cases p.results[i]? with
  | none => exact .refl _
  | some r =>
    obtain ⟨_, e⟩ := r
    exact candidateAt_le n p.env e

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
def Expr.loaded (files : List (String × Rdf.Dataset)) : Expr → Expr
  | .spreadCall f ps source => .spreadCall (f.loaded files) ps (source.loaded files)
  | .call f args => match f, args with
    | .std "urn:ebo:std:rdf#load", [.str path] => match files.lookup path with
      | some d => if d.named.isEmpty then .graph d.default else .dataset d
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
  | .exports ds names => .exports (Expr.loadedDefs files ds) names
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

def Expr.loadedList (files : List (String × Rdf.Dataset)) : List Expr → List Expr
  | [] => []
  | e :: rest => e.loaded files :: Expr.loadedList files rest

def Expr.loadedDefs (files : List (String × Rdf.Dataset)) : List (Nat × Expr) → List (Nat × Expr)
  | [] => []
  | (i, e) :: rest => (i, e.loaded files) :: Expr.loadedDefs files rest

def Expr.loadedFields (files : List (String × Rdf.Dataset)) :
    List (String × Expr) → List (String × Expr)
  | [] => []
  | (n, e) :: rest => (n, e.loaded files) :: Expr.loadedFields files rest
end

def Program.loadedDatasets (p : Program) (files : List (String × Rdf.Dataset)) : Program :=
  { defs := Expr.loadedDefs files p.defs
    results := Expr.loadedFields files p.results
    statements := Expr.loadedList files p.statements }

/-- Compatibility for certificates assuming only single default graphs. -/
def Program.loaded (p : Program) (files : List (String × Rdf.Graph)) : Program :=
  p.loadedDatasets (files.map fun (path, g) => (path, ⟨g, []⟩))

end Ebo
