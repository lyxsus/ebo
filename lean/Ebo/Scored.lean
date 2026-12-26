/-
Exact scored shards, positional routes and finite averages. Keep every
score paired with its payload. A stable sort never consults the payload.
-/
import Ebo.Linear

namespace Ebo.Scored
open Exact

abbrev Pair := Scalar × Scalar

private def rational : Value → Option Scalar
  | .int x => some (.real x)
  | .frac n d | .decimal n d => some (Scalar.normalize n 0 d)
  | .negativeZero => some (.real 0)
  | _ => none

private def make (scores values : List Value) : Reply :=
  if scores.length ≠ values.length ∨ scores.length > 256 then .ask
  else match scores.mapM rational, values.mapM rational with
    | some xs, some ys => .value (.shard (xs.zip ys))
    | _, _ => .ask

private def parts : Value → Option (List Pair)
  | .shard pairs => some pairs
  | _ => none

def join (first : List Pair) (rest : List Value) : Reply :=
  match rest.mapM parts with
  | none => .ask
  | some pieces =>
    let pairs := first ++ pieces.flatten
    if pairs.length ≤ 256 then .value (.shard pairs) else .ask

/-- The leftmost occurrence wins a tie. Insert earlier items into a
sorted suffix, ahead of any equal scores already there. -/
def insertPair (x : Pair) : List Pair → List Pair
  | [] => [x]
  | y :: ys =>
    if x.1.re * y.1.den ≥ y.1.re * x.1.den then x :: y :: ys
    else y :: insertPair x ys

def ranking (pairs : List Pair) : List Pair := pairs.foldr insertPair []

theorem insert_perm (x : Pair) (xs : List Pair) :
    (insertPair x xs).Perm (x :: xs) := by
  induction xs with
  | nil => exact .refl _
  | cons y ys ih =>
    rw [insertPair]
    split
    · exact .refl _
    · exact (List.Perm.cons y ih).trans (List.Perm.swap x y ys)

theorem ranking_perm (pairs : List Pair) : (ranking pairs).Perm pairs := by
  induction pairs with
  | nil => exact .refl _
  | cons x xs ih =>
    exact (insert_perm x (ranking xs)).trans (List.Perm.cons x ih)

theorem equal_scores (s a b : Scalar) (rest : List Pair) :
    insertPair (s, a) ((s, b) :: rest) = (s, a) :: (s, b) :: rest := by
  simp [insertPair]

private def addExact (sum x : Scalar) : Option Scalar := do
  guard (x.im = 0)
  let next := sum.plus x
  guard next.small
  return next

/-- Exact list reduction. Decimal arithmetic has different result types. -/
def average (items : List Value) : Reply :=
  if items.isEmpty then .fails "mean of an empty collection"
  else if items.length > 4096 then .ask
  else match items.mapM Linear.scalar with
    | none => .ask
    | some xs => match xs.foldlM addExact (Scalar.real 0) with
      | none => .ask
      | some z => Linear.result (some (Scalar.normalize z.re 0 (z.den * xs.length)))

/-- Aggregate by destination. Each pair contributes exactly once to its
target, including repeated indices. An unaddressed destination gets zero. -/
def incoming (dest : Nat) : List (Int × Nat) → Int
  | [] => 0
  | (n, i) :: rest => (if i = dest then n else 0) + incoming dest rest

theorem repeated_destination (dest : Nat) (a b : Int) (tail : List (Int × Nat)) :
    incoming dest ((a, dest) :: (b, dest) :: tail) = a + b + incoming dest tail := by
  simp [incoming, Int.add_assoc]

private def scatter (xs route : List Value) (size : Nat) : Reply :=
  if route.length > 256 ∨ size > 256 then .ask
  else
    let keys := route.mapM fun
      | .int (.ofNat i) => some i
      | _ => none
    let inputs := xs.mapM fun
      | .int n => if n.natAbs < 2 ^ 63 then some n else none
      | _ => none
    match keys, inputs with
    | some ids, some values =>
      if ids.length ≠ values.length then .fails "each incoming gradient requires one route index"
      else if ids.any (fun i => decide (i ≥ size)) then .fails "scatter index out of bounds"
      else
        let pairs := values.zip ids
        .value (.list ((List.range size).map fun i => .int (incoming i pairs)))
    | _, _ => .ask

def names : List String := ["urn:ebo:std:nn#shard", "urn:ebo:std:nn#topByScore",
  "urn:ebo:std:nn#scatterAdd(size)", "urn:ebo:std:random#uniform", "urn:ebo:std:nn#expectation"]

def function (iri : String) (args : List Value) : Reply := match iri, args with
  | "urn:ebo:std:nn#shard", [.list xs, .list ys] => make xs ys
  | "urn:ebo:std:nn#topByScore", [.shard pairs, .int (.ofNat k)] =>
    if k ≥ 2 ^ 64 then .ask
    else if k > pairs.length then .fails "requested more scores than available"
    else .value (.shard ((ranking pairs).take k))
  | "urn:ebo:std:tensor#values", [.shard pairs] =>
    .value (.list (pairs.map fun p => Linear.asValue p.2))
  | "urn:ebo:std:nn#scatterAdd(size)", [.list xs, .list route, .int (.ofNat size)] =>
    scatter xs route size
  | "urn:ebo:std:random#uniform", [.list xs] =>
    if 0 < xs.length ∧ xs.length ≤ 4096 then .value (.uniform xs) else .ask
  | _, _ => .ask

end Ebo.Scored
