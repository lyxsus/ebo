/-
Programs and values. `Ebo/Dense.lean` and `Ebo/Program.lean` say what the
operations on them do.
-/
import Ebo.Watch
import Ebo.Match
import Ebo.Exact
import Ebo.Protocol
import Ebo.FiniteLayout

namespace Ebo

inductive Op where
  | add | sub | mul | div | dot | eq | ne | lt | le | gt | ge | and | or | implies
  deriving DecidableEq, Repr

/-- One node of a program. Names are the numbers of the nodes that declare
them, so no two declarations share a name. -/
inductive Expr where
  | int (n : Int)
  /-- A decimal number with its own spelling, such as `0.10` or `1e-3`. -/
  | decimal (text : String)
  | str (s : String)
  | bool (b : Bool)
  | iri (s : String)
  /-- A definition, a parameter or a loop variable. -/
  | name (id : Nat)
  /-- A name of the standard library. -/
  | std (iri : String)
  | member (e : Expr) (field : String)
  /-- `e::name` in a file with a default vocabulary: a field of a record, or one
  step along the predicate `iri` from the nodes of a path. -/
  | step (e : Expr) (name iri : String)
  /-- One spread argument to a definition whose parameter names are known. -/
  | spreadCall (f : Expr) (params : List String) (source : Expr)
  | call (f : Expr) (args : List Expr)
  | index (e key : Expr)
  /-- `e[a, b, …]` with two or more keys. -/
  | items (e : Expr) (keys : List Expr)
  | not (e : Expr)
  | neg (e : Expr)
  | bin (op : Op) (a b : Expr)
  | ite (c a b : Expr)
  | lam (params : List Nat) (body : Expr)
  /-- Definitions that are computed when something reads them. -/
  | block (defs : List (Nat × Expr)) (body : Expr)
  /-- A block with public definitions and no final expression. Its member
  bindings stay lazy. A bare module instance has no portable identity. -/
  | exports (defs : List (Nat × Expr)) (names : List (String × Nat))
  | list (items : List Expr)
  | tuple (items : List Expr)
  | record (fields : List (String × Expr))
  /-- `body` gives a list for each item, and the lists are joined. -/
  | each (id : Nat) (items body : Expr)
  /-- A value with a declared type. -/
  | typed (e type : Expr)
  /-- Check the type of a parameter, then go on. -/
  | check (id : Nat) (type next : Expr)
  /-- A variable such as `?x`, where a function takes the name of a column. -/
  | variable (name : String)
  /-- An RDF term in a graph or a pattern. -/
  | term (t : Rdf.Term)
  /-- Only introduced by substituting an explicitly supplied local RDF input. -/
  | dataset (data : Rdf.Dataset)
  /-- `graph { … }`. It has no variables and no captured values. -/
  | graph (facts : List Rdf.Triple)
  /-- `pattern(…) { … }`. Each atom is a tuple of a subject, a predicate and an
  object. `$name` is the expression that the name stands for. -/
  | pattern (columns : List String) (atoms : List Expr)
  /-- Any other syntax, with its own words and its parts. -/
  | other (kind text : String) (parts : List Expr)
  deriving Repr, Inhabited

/-- A part of a triple in a rule: an IRI or a variable such as `?x`. -/
inductive Part where
  | name (iri : String)
  | var (name : String)
  deriving DecidableEq, Repr

/-- A rule. Each variable of the head must be in the body. -/
structure Clause where
  body : List (Part × Part × Part)
  head : Part × Part × Part
  deriving DecidableEq, Repr

/-- Finite traversal of a closed default graph, without inference. Every walk
contributes its endpoint once. Several walks can reach the same RDF term. -/
structure Rdf.ClosedPath where
  start : String
  predicates : List String
  bag : List Rdf.Term

def Rdf.ClosedPath.label (p : Rdf.ClosedPath) : String :=
  String.intercalate "::" (p.start :: p.predicates)

def Rdf.ClosedPath.keys (p : Rdf.ClosedPath) : List Rdf.Term := p.bag.eraseDups

/-- Type references stay lazy, so a recursive shape has a finite meaning. -/
structure ShapeField where
  name : String
  predicate : String
  lo : Nat
  hi : Option Nat
  expected : Expr
  derived : Option Expr

structure PathSchema where
  fields : List ShapeField
  defs : List (Nat × Expr)

/-- Only closed, valid paths without access restrictions reach this form.
The current field bounds and the witness bag are independent. -/
structure ShapedPath where
  path : Rdf.ClosedPath
  graph : Rdf.Graph
  shape : Option PathSchema
  lo : Nat
  hi : Option Nat
  /-- A source-site label is a syntax index. File coordinates belong only to presentation. -/
  site : Option Nat

/-- The observation requested of an already invalid path. -/
inductive PathOperation where
  | unique | count

/-- A request for a single endpoint could not be satisfied. The original path
retains the witnesses and the cause even if a later operation asks for a count. -/
structure Obligation where
  path : Rdf.ClosedPath
  operation : PathOperation

/-- For inferred or tracked snapshots, keep the input separate from the
closure. Removing one supporting assertion can retract many conclusions. -/
structure Rdf.Materialized where
  asserted : Rdf.Graph
  facts : Rdf.Graph
  profile : String
  coverage : Rdf.Coverage
  incremental : Bool

/-- An unnamed OWL witness retains all three premises. -/
structure ExistenceEvidence where
  membership : Rdf.Triple
  onProperty : Rdf.Triple
  someValuesFrom : Rdf.Triple

inductive PathRequest where
  | unique | count | fallback | exists_

/-- An observation can be incomplete and still have positive evidence.
Cardinality invalidity is separate from completeness. -/
structure AccessPath where
  view : ShapedPath
  profile : String
  coverage : Rdf.Coverage
  missing : Option String
  evidence : List ExistenceEvidence
  invalid : Bool
  request : Option PathRequest

def AccessPath.complete (p : AccessPath) : Bool := p.missing.isNone && p.evidence.isEmpty

def AccessPath.present (p : AccessPath) : Bool :=
  !p.view.path.bag.isEmpty || !p.evidence.isEmpty

/-- A positive relationship built from untyped predicates. Both axes remain
unconstrained. This is the expression itself, before applying it to a graph. -/
inductive Rdf.Relationship where
  | edge (predicate : String)
  | reverse (input : Rdf.Relationship)
  | chain (lhs rhs : Rdf.Relationship)
  | reach (reflexive : Bool) (input : Rdf.Relationship)
  deriving Repr

namespace Rdf.Relationship

def label : Relationship → String
  | .edge p => p
  | .reverse r => "transpose(" ++ label r ++ ")"
  | .chain a b => "(" ++ label a ++ " @ " ++ label b ++ ")"
  | .reach reflexive r => (if reflexive then "closure(" else "transitive(") ++ label r ++ ")"

def depth : Relationship → Nat
  | .edge _ => 1
  | .reverse r | .reach _ r => depth r + 1
  | .chain a b => max (depth a) (depth b) + 1

def predicates : Relationship → List String
  | .edge p => [p]
  | .reverse r | .reach _ r => predicates r
  | .chain a b => predicates a ++ predicates b

end Rdf.Relationship

/-- Fully labelled vectors and matrices with local IRI coordinates.
Cells in data follow axes. The physical order determines storageSlot. -/
structure LabelTensor where
  data : Tensor
  axes : List (List String)
  physical : List (List String)

/-- Supported endpoints of a graph-scoped annotation. -/
inductive GraphAtom where
  | nominal (iri : String)
  | primitive (name : String)
  deriving DecidableEq

structure GraphField where
  predicate : String
  expected : GraphAtom
  required : Bool
  many : Bool
  deriving DecidableEq

/-- A record constrains all values of each field in the selected graph. -/
inductive GraphType where
  | atom (a : GraphAtom)
  | fields (fs : List GraphField)
  | both (a b : GraphType)
  | either (a b : GraphType)
  deriving DecidableEq

structure ClassIssue where
  column : String
  subject : String
  cls : String
  site : Nat
  deriving DecidableEq

/-- Store the original coordinate type as well as its RDF identity.
Looking up an IRI must not return its string spelling. -/
inductive TableCoordinate where
  | int (n : Int)
  | iri (id : String)
  | str (s : String)
  | bool (b : Bool)
  deriving DecidableEq, Repr

inductive TableSource where
  | rows (columns : List String) (keys witnesses : Nat)
  | tensor (rows : Nat)
  | tuples (rows : Nat)
  deriving DecidableEq, Repr

structure LookupTable where
  inputs : List (List Rdf.Term)
  outputs : List (List TableCoordinate)
  layout : FiniteLayout.Layout
  source : TableSource
  deriving DecidableEq, Repr

mutual
inductive Value where
  | int (n : Int)
  /-- A fraction in lowest terms, with a denominator above 1. -/
  | frac (n : Int) (d : Nat)
  /-- A decimal number `n / d` in lowest terms, where `d` may be 1. Ebo keeps it
  apart from other numbers. -/
  | decimal (n : Int) (d : Nat)
  /-- A decimal zero whose sign survives conversion to binary floating point. -/
  | negativeZero
  /-- A floating point number of a precision. -/
  | float (p : Tensor.Precision) (x : Float.Num)
  | complex (z : Exact.Scalar)
  | vector (entries : Exact.Vector)
  | matrix (m : Exact.Matrix)
  | tensor (t : Tensor)
  | labeled (t : LabelTensor)
  /-- Exact successor sets in Ground order, separate from ordinary lists. -/
  | termSet (keys : List Rdf.Term)
  | axis (keys : List String)
  | bytes (data : List Nat)
  /-- A derivative operator keeps the complete closure until application. -/
  | derivative (operation : String) (fn : Value)
  | shard (pairs : List (Exact.Scalar × Exact.Scalar))
  /-- Each position is a separate equally likely choice. -/
  | uniform (outcomes : List Value)
  /-- An analysis is opaque to an Ebo program even though the CLI renders it. -/
  | analysis (report : Protocol.Report)
  | table (data : LookupTable)
  | keyed (keys : List String) (values : List Int)
  /-- What `causalMask` makes of a square score tensor: the cells above the diagonal of
  each matrix are minus infinity, which tensors here cannot hold. -/
  | masked (scores : Tensor)
  /-- What `quantize` gives. -/
  | weights (w : Weights)
  | str (s : String)
  | bool (b : Bool)
  | iri (s : String)
  | list (items : List Value)
  | tuple (items : List Value)
  | record (fields : List (String × Value))
  | function (params : List Nat) (body : Expr) (env : List Frame)
  | std (iri : String)
  | variable (name : String)
  | term (t : Rdf.Term)
  | graph (g : Rdf.Graph)
  /-- An RDF dataset retaining every named graph, including empty ones. -/
  | dataset (data : Rdf.Dataset)
  /-- A snapshot of one named graph with no inference or closure claims. -/
  | selected (iri : String) (g : Rdf.Graph)
  /-- The default graph of a snapshot without inference, and what it covers. -/
  | snapshot (g : Rdf.Graph) (coverage : Rdf.Coverage)
  | pattern (p : Rdf.Plan)
  | contract (ty : GraphType)
  | promised (p : Rdf.Plan) (hints : List (String × GraphType)) (sites : List (String × Nat))
  /-- Inspection mode retains the unfiltered rows and the unmet class promises.
  Do not treat them as ordinary rows in the downstream algebra. -/
  | pendingRows (rows : Rdf.Rows) (issues : List ClassIssue)
  | rows (r : Rdf.Rows)
  | watch (w : Rdf.PositiveWatch)
  /-- The extensional contents of an inferred or tracked default snapshot. -/
  | materialized (view : Rdf.Materialized)
  /-- An explicit canonical projection. Hidden facts stay in the original closure. -/
  | canonical (view : Rdf.Materialized)
  | clause (c : Clause)
  /-- Rules in their order. -/
  | theory (rules : List Clause)
  /-- The facts that rules conclude from a snapshot, the given ones first. -/
  | derivation (facts : Rdf.Graph)
  /-- Entries in RDF key order. -/
  | map (entries : List (Value × Value))
  /-- The nodes that a path reaches in a graph. -/
  | path (g : Rdf.Graph) (traversal : Rdf.ClosedPath)
  | shape (schema : PathSchema)
  | access (p : AccessPath)
  | view (v : ShapedPath)
  | mapped (v : ShapedPath) (items : List Value)
  | projected (v : ShapedPath) (items : List Value)
  | obligation (request : Obligation)
  | relationship (r : Rdf.Relationship)
  /-- A value that only the host knows. -/
  | foreign (id : Nat)

/-- Names that become known together. -/
inductive Frame where
  | values (known : List (Nat × Value))
  /-- Named edits that only one top-level advance can consume. -/
  | watchTargets (ids : List Nat)
  /-- These definitions see each other and what is around them. -/
  | defs (known : List (Nat × Expr))
end

def Value.asTerm : Value → Option Rdf.Term
  | .iri s => some (.iri s)
  | .term t => some t
  | .int n => some (.literal (.typed (toString n) (Rdf.xsd "integer")))
  | .str s => some (.literal (.typed s (Rdf.xsd "string")))
  | .bool b => some (.literal (.typed (toString b) (Rdf.xsd "boolean")))
  | _ => none

instance : Inhabited Value := ⟨.int 0⟩

abbrev Env := List Frame

/-- What the definitions say about one operation. -/
inductive Reply where
  | value (v : Value)
  | fails (why : String)
  /-- Nothing. Ask the host. -/
  | ask

/-- An error, but only if `sure`. -/
def Reply.need (what : String) (sure : Bool) : Reply :=
  bif sure then .fails s!"expected {what}" else .ask

/-- A reduced numerator or denominator fits the runtime exact budget.
The fast branch avoids constructing the large bound at every small cell. -/
def exactPartFits (n : Nat) : Bool :=
  bif decide (n < 2 ^ 64) then true else decide (n < 2 ^ 16384)

/-- Screen scalar expression results. This says nothing about the
internal work of an opaque builtin or a nested container. -/
def Value.scalarFits : Value → Bool
  | .int n => exactPartFits n.natAbs
  | .frac n d | .decimal n d => exactPartFits n.natAbs && exactPartFits d && d != 0
  | _ => true

theorem exactPartFits_iff (n : Nat) :
    exactPartFits n = true ↔ n < 2 ^ 16384 := by
  by_cases h : n < 2 ^ 64
  · have bound : (2 : Nat) ^ 64 < 2 ^ 16384 :=
      Nat.pow_lt_pow_of_lt (by decide) (by decide)
    have limit : n < 2 ^ 16384 := Nat.lt_trans h bound
    simp [exactPartFits, h, limit]
  · simp [exactPartFits, h]

/-- The number `n / d` for `d` above 0. -/
def ratio (n : Int) (d : Nat) : Value :=
  let g := Nat.gcd n.natAbs d
  bif d / g == 1 then .int (n / g) else .frac (n / g) (d / g)

def quotient (n d : Int) : Value :=
  ratio (bif decide (d < 0) then -n else n) d.natAbs

/-- The numerator and denominator of a number. -/
def Value.number : Value → Option (Int × Int)
  | .int n => some (n, 1)
  | .frac n d => some (n, d)
  | _ => none

/-- Numbers, texts, Booleans and IRIs. No operation gives them a second meaning. -/
def Value.simple : Value → Bool
  | .int _ | .frac .. | .str _ | .bool _ | .iri _ => true
  | _ => false

/-- The simple values and those made of parts. -/
def Value.inert : Value → Bool
  | .list _ | .tuple _ | .record _ => true
  | v => v.simple

def order (op : Op) (a b : Int) : Reply := match op with
  | .eq => .value (.bool (decide (a = b)))
  | .ne => .value (.bool (decide (a ≠ b)))
  | .lt => .value (.bool (decide (a < b)))
  | .le => .value (.bool (decide (a ≤ b)))
  | .gt => .value (.bool (decide (a > b)))
  | .ge => .value (.bool (decide (a ≥ b)))
  | _ => .ask

/-- `==` and `!=` once the answer is known. Nothing else applies to values
that are not numbers. -/
def same (op : Op) (equal : Bool) : Reply := match op with
  | .eq => .value (.bool equal)
  | .ne => .value (.bool !equal)
  | _ => .fails "expected numbers"

end Ebo
