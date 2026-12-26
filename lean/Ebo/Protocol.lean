/-
Finite protocol checks from ebo-runtime/src/discovery/protocol.rs.
The results describe the supplied worlds or delivery histories.
Neither check communicates with a receiver or performs a write.
-/
import Std

namespace Ebo.Protocol

abbrev Row := Nat × Nat × Bool

structure Cut where
  rows : List Row
  canDropLeft : Bool
  canDropRight : Bool
  distinguishingRows : Option (Nat × Nat)
  deriving DecidableEq, Repr, Inhabited

def Cut.canDropBoth (c : Cut) : Bool := c.distinguishingRows.isNone

def Cut.status (c : Cut) : String :=
  bif c.canDropBoth then "verified" else "refuted"

def Cut.fallback (c : Cut) : String :=
  bif c.canDropLeft then "retain right"
  else bif c.canDropRight then "retain left" else "retain both"

/-- Distinct answers must remain distinguishable on the retained component.
Even after finding a witness, later pairs may rule out another projection. -/
private def comparePair (later earlier : Row × Nat) (c : Cut) : Cut :=
  let ((x, y, z), i) := later
  let ((a, b, answer), j) := earlier
  bif z == answer then c else
    { c with
      canDropLeft := c.canDropLeft && y != b
      canDropRight := c.canDropRight && x != a
      distinguishingRows := match c.distinguishingRows with
        | none => some (j, i)
        | witness => witness }

/-- Compare in increasing order of the later row, then of the earlier row.
Input pairs must be unique even when their answers agree. The evaluator
supplies only nonnegative integers, which must also fit Rust's i64 values. -/
def checkCut (rows : List Row) : Except String Cut :=
  bif rows.any (fun r => decide (r.1 ≥ 2 ^ 63 ∨ r.2.1 ≥ 2 ^ 63)) then
    .error "expected a nonnegative integer"
  else bif rows.isEmpty || decide (rows.length > 256) then
    .error "expected 1..256 feasible triples"
  else bif (rows.map (fun r => (r.1, r.2.1))).eraseDups.length != rows.length then
    .error "duplicate feasible input pair"
  else
    let numbered := rows.zipIdx
    let start : Cut := ⟨rows, true, true, none⟩
    .ok (numbered.foldl (fun c later =>
      (numbered.take later.2).foldl (fun acc earlier => comparePair later earlier acc) c) start)

structure History where
  pending : Bool
  afterRetryAndDrain : Nat
  deriving DecidableEq, Repr, Inhabited

structure Retry where
  atomicIntentReceipt : Bool
  histories : List History
  deriving DecidableEq, Repr, Inhabited

def Retry.safe (r : Retry) : Bool :=
  r.histories.all fun h => h.afterRetryAndDrain == 1

def Retry.status (r : Retry) : String :=
  bif r.safe then "verified" else "refuted"

private def deliver (receipt : Bool) : Nat → Bool → Nat → Nat
  | 0, _, value => value
  | n + 1, committed, value =>
    bif receipt && committed then deliver receipt n committed value
    else deliver receipt n true (value + 1)

/-- An absent status is compatible with a dropped request and, when
permitted, a delayed original. The retry itself is always delivered. -/
def checkRetry (pendingPossible receipt : Bool) : Retry :=
  let choices := bif pendingPossible then [false, true] else [false]
  ⟨receipt, choices.map fun delayed =>
    ⟨delayed, deliver receipt (bif delayed then 2 else 1) false 0⟩⟩

/-- Every unsafe retry includes the exact two-increment witness. Such a
history occurs precisely when a delayed original can reach the receiver
and there is no atomic receipt to suppress duplicate delivery. -/
theorem retry_witness (pendingPossible receipt : Bool) :
    let r := checkRetry pendingPossible receipt
    (r.safe = false ↔ (⟨true, 2⟩ : History) ∈ r.histories) ∧
      ((⟨true, 2⟩ : History) ∈ r.histories ↔ pendingPossible = true ∧ receipt = false) := by
  cases pendingPossible <;> cases receipt <;> decide

inductive Report where
  | cut (c : Cut)
  | retry (r : Retry)
  deriving DecidableEq, Repr, Inhabited

end Ebo.Protocol
