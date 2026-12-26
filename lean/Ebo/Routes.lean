/-
Finite index schedules. A row may repeat or omit positions. The backward
trace of every output must agree with sequential forward selection.
-/
import Ebo.Dense

namespace Ebo.Routes

private def entry (i : Int) : Option Nat := do
  guard (0 ≤ i ∧ i < 65536)
  return i.toNat

private def vector : Value → Option (List Nat)
  | .list xs => do
    guard (xs.length ≤ 256)
    xs.mapM fun v => match v with
      | .int i => entry i
      | _ => none
  | .tensor ⟨dt, [n], .whole xs⟩ => do
    guard (n = xs.length ∧ n ≤ 256)
    guard (Dense.validIntegers dt xs)
    xs.mapM entry
  | _ => none

private def matrix : Value → Option (List (List Nat))
  | .list rows => do
    guard (rows.length ≤ 64)
    rows.mapM vector
  | .tensor ⟨dt, [rows, n], .whole xs⟩ => do
    guard (rows ≤ 64 ∧ n ≤ 64 ∧ xs.length = rows * n)
    guard (Dense.validIntegers dt xs)
    return Dense.split n rows (← xs.mapM entry)
  | _ => none

/-- Follow a single destination back to its original source. -/
def traceBack (rows : List (List Nat)) (order : List Nat) (j : Nat) : Option Nat :=
  order.reverse.foldlM (fun i op => do
    let row ← rows[op]?
    row[i]?) j

/-- Independently gather all positions from left to right. -/
def sequential (rows : List (List Nat)) (order : List Nat) (n : Nat) : Option (List Nat) :=
  order.foldlM (fun prev op => do
    let row ← rows[op]?
    row.mapM (fun i => prev[i]?)) (List.range n)

def checked (guess reference : Option (List Nat)) : Option (List Nat) :=
  if guess = reference then guess else none

theorem checked_iff {guess reference : Option (List Nat)} {ids : List Nat} :
    checked guess reference = some ids ↔ guess = some ids ∧ reference = some ids := by
  by_cases eq : guess = reference
  · simp [checked, eq]
  · simp only [checked, if_neg eq]
    constructor
    · intro h
      contradiction
    · rintro ⟨h, k⟩
      exact (eq (h.trans k.symm)).elim

def compose (rows : List (List Nat)) (order : List Nat) (n : Nat) : Option (List Nat) :=
  checked ((List.range n).mapM (traceBack rows order)) (sequential rows order n)

theorem compose_spec {rows : List (List Nat)} {order ids : List Nat} {n : Nat}
    (ok : compose rows order n = some ids) :
    (List.range n).mapM (traceBack rows order) = some ids ∧
      sequential rows order n = some ids :=
  checked_iff.mp ok

def discover (bank actions : Value) : Reply :=
  match matrix bank, vector actions with
  | some [], some _ => .fails "empty gather bank"
  | some (first :: rest), some order =>
    let n := first.length
    let rows := first :: rest
    if n > 64 ∨ order.length * n > 4096 then .ask
    else if n = 0 ∨ rows.any (fun row => row.length != n || row.any (fun i => decide (i ≥ n))) ∨
        order.any (fun i => decide (i ≥ rows.length)) then
      .fails "incompatible gather widths, index, schedule or budget"
    else match compose rows order n with
      | none => .ask
      | some ids =>
        let dt := Tensor.Dtype.uint ((n - 1).log2 + 1)
        .value (.tensor ⟨dt, [n], .whole (ids.map Int.ofNat)⟩)
  | _, _ => .ask

end Ebo.Routes
