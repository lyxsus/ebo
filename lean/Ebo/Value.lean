/-
Programs and values. `Ebo/Dense.lean` and `Ebo/Program.lean` say what the
operations on them do.
-/
import Ebo.Match
import Ebo.Tensor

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

mutual
inductive Value where
  | int (n : Int)
  /-- A fraction in lowest terms, with a denominator above 1. -/
  | frac (n : Int) (d : Nat)
  /-- A decimal number `n / d` in lowest terms, where `d` may be 1. Ebo keeps it
  apart from other numbers. -/
  | decimal (n : Int) (d : Nat)
  /-- A floating point number of a precision. -/
  | float (p : Tensor.Precision) (x : Float.Num)
  | tensor (t : Tensor)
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
  /-- The default graph of a snapshot without inference, and what it covers. -/
  | snapshot (g : Rdf.Graph) (coverage : Rdf.Coverage)
  | pattern (p : Rdf.Plan)
  | rows (r : Rdf.Rows)
  /-- A snapshot with inference: the triples of the graph and all that the rules add. -/
  | inferred (facts : Rdf.Graph)
  | clause (c : Clause)
  /-- Rules in their order. -/
  | theory (rules : List Clause)
  /-- The facts that rules conclude from a snapshot, the given ones first. -/
  | derivation (facts : Rdf.Graph)
  /-- A map with its entries in the order of their keys. -/
  | map (entries : List (Value × Value))
  /-- The nodes that a path reaches in a graph. -/
  | path (g : Rdf.Graph) (nodes : List Rdf.Term)
  /-- A value that only the host knows, such as a table. -/
  | foreign (id : Nat)

/-- Names that become known together. -/
inductive Frame where
  | values (known : List (Nat × Value))
  /-- These definitions see each other and what is around them. -/
  | defs (known : List (Nat × Expr))
end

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
