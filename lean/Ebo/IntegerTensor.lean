/- Integer operations in ebo-runtime/src/program/integers.rs. Arithmetic writes
whole bytes and never wraps. Reading a packed vector does not require a write. -/
import Ebo.Value

namespace Ebo.IntegerTensor
open Tensor

def writable : Dtype → Bool
  | .int b | .uint b => decide (0 < b ∧ b ≤ 64 ∧ b % 8 = 0)
  | _ => false

/-- Check the intermediate width before storing any cell at the original width. -/
def made (t : Dtype) (s : Shape) (zs : List Int) : Reply :=
  if zs.length ≠ size s then .ask
  else if !zs.all (Dtype.int 128).holds then .fails "integer overflow"
  else if !writable t then .fails s!"no arithmetic on {t.name} tensors yet"
  else match zs.find? (fun z => !t.holds z) with
    | some z => .fails s!"{z} does not fit {t.name}"
    | none => .value (.tensor ⟨t, s, .whole zs⟩)

theorem made_iff (t : Dtype) (s : Shape) (zs : List Int) (v : Value) :
    made t s zs = .value v ↔
      zs.length = size s ∧ (∀ z ∈ zs, (Dtype.int 128).holds z) ∧ writable t ∧
      (∀ z ∈ zs, t.holds z) ∧ v = .tensor ⟨t, s, .whole zs⟩ := by
  have fit : zs.find? (fun z => !t.holds z) = none ↔ ∀ z ∈ zs, t.holds z := by
    simp [List.find?_eq_none]
  rw [← fit]
  clear fit
  unfold made
  simp only [← List.all_eq_true]
  repeat' split
  all_goals simp_all [-List.all_eq_true, -List.all_eq_false]
  exact eq_comm

def operation : Op → Option (Int → Int → Int)
  | .add => some (· + ·)
  | .sub => some (· - ·)
  | .mul => some (· * ·)
  | _ => none

/-- No broadcasting between integer tensors. Other operand pairs go to the host. -/
def pair (op : Op) (a b : Tensor) (xs ys : List Int) : Reply :=
  match operation op with
  | none => .ask
  | some f =>
    if a.dtype = b.dtype ∧ a.shape = b.shape ∧ xs.length = ys.length then
      made a.dtype a.shape (List.zipWith f xs ys)
    else .ask

/-- Only an i64 scalar enters the integer arithmetic path in Ebo. -/
def scaled (op : Op) (t : Tensor) (xs : List Int) (n : Int) (left : Bool) : Reply :=
  match operation op with
  | none => .ask
  | some f => if (Dtype.int 64).holds n then
      made t.dtype t.shape (xs.map fun x => bif left then f n x else f x n)
    else .ask

/-- The accumulator is i128. Only the final answer has to fit i64. -/
def total : Int → List Int → Option Int
  | a, [] => if (Dtype.int 64).holds a then some a else none
  | a, x :: xs => if (Dtype.int 128).holds (a + x) then total (a + x) xs else none

/-- Success is equivalent to the mathematical sum and both machine bounds.
In particular a later cancellation cannot hide an overflowing intermediate. -/
theorem total_iff (a z : Int) (xs : List Int) :
    total a xs = some z ↔ z = a + xs.sum ∧ (Dtype.int 64).holds z ∧
      ∀ i < xs.length, (Dtype.int 128).holds (a + (xs.take (i + 1)).sum) := by
  induction xs generalizing a with
  | nil =>
    simp only [total, List.sum_nil, Int.add_zero, List.length_nil]
    by_cases h : z = a
    · subst z
      split <;> simp_all
    · split <;> simp_all [Ne.symm h]
  | cons x xs ih =>
    rw [total, List.sum_cons, List.length_cons, Nat.forall_lt_succ_left]
    simp only [List.take_succ_cons, List.take_zero, List.sum_cons, List.sum_nil,
      Int.add_zero, ← Int.add_assoc]
    split <;> simp_all

/-- Compare against the best of the tail. On a tie the head wins. -/
def firstMax (x : Int) : List Int → Nat × Int
  | [] => (0, x)
  | y :: ys =>
    let (i, m) := firstMax y ys
    if x < m then (i + 1, m) else (0, x)

/-- The chosen entry occurs at the reported position. Every earlier entry is
strictly smaller and no later entry is greater. -/
theorem firstMax_spec (x : Int) (xs : List Int) :
    let (i, m) := firstMax x xs
    ∃ before after, x :: xs = before ++ m :: after ∧ before.length = i ∧
      (∀ y ∈ before, y < m) ∧ (∀ y ∈ after, y ≤ m) := by
  induction xs generalizing x with
  | nil => exact ⟨[], [], rfl, rfl, by simp, by simp⟩
  | cons y ys ih =>
    specialize ih y
    cases e : firstMax y ys with
    | mk i m =>
      rw [e] at ih
      obtain ⟨l, r, parts, len, lt, le⟩ := ih
      rw [firstMax, e]
      by_cases h : x < m
      · simp only [if_pos h]
        exact ⟨x :: l, r, by simp [parts], by simp [len], List.forall_mem_cons.mpr ⟨h, lt⟩, le⟩
      · simp only [if_neg h]
        refine ⟨[], y :: ys, rfl, rfl, by simp, ?_⟩
        rw [parts]
        intro t ht
        rcases List.mem_append.mp ht with hl | hr
        · have := lt t hl
          omega
        rcases List.mem_cons.mp hr with rfl | hr
        · omega
        have := le t hr
        omega

def argmax (s : Shape) (xs : List Int) : Reply := match s, xs with
  | [_], x :: rest => .value (.int (firstMax x rest).1)
  | _, _ => .fails "argmax expects a vector"

def transpose (t : Dtype) (s : Shape) (xs : List Int) : Reply := match s with
  | [_, _] => match Tensor.transpose 0 1 s xs with
    | some (out, ys) => made t out ys
    | none => .ask
  | _ => .fails "transpose expects a matrix"

end Ebo.IntegerTensor
