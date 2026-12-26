/-
Finite Float32 observations using the default CPU product order. The
vendor, fast-math and GPU kernels are outside this definition. Unmodeled
intermediate arithmetic never supplies a value.
-/
import Ebo.Dense

namespace Ebo.Attention
open Tensor
open Float (Num)

private def cells (t : Tensor) : Option (List Num) := do
  guard (t.shape.length ≤ 128 ∧ 0 < size t.shape ∧ size t.shape ≤ 4096)
  let .real p xs := t.cells | none
  guard (t.dtype = .float p ∧ xs.length = size t.shape)
  xs.mapM (Float.Num.to Float.binary32)

/-- Units of the least positive subnormal preserve the order of finite
values. The two signs of zero compare equal. -/
def argmax (t : Tensor) : Option Reply := do
  let xs ← cells t
  let [_] := t.shape | return .fails "argmax expects a finite vector"
  let x :: rest := xs.map (Float.Num.units Float.binary32) | none
  let (i, _) := IntegerTensor.firstMax x rest
  return .value (.int i)

/-- The current queries cover the last rows of the key history.
Reapply the same mask offset at each batch and head boundary. -/
def kept (rows cols i : Nat) : Nat := cols - rows + i % rows + 1

theorem kept_bounds (rows cols i : Nat) (positive : 0 < rows) (le : rows ≤ cols) :
    1 ≤ kept rows cols i ∧ kept rows cols i ≤ cols := by
  have := Nat.mod_lt i positive
  unfold kept
  omega

private def attend (q k v : Tensor) : Option Reply := do
  let qs ← cells q
  let ks ← cells k
  let vs ← cells v
  let d :: rows :: batch := q.shape.reverse | return .fails "attention needs a feature axis"
  let width :: cols :: front := k.shape.reverse | return .fails "attention needs a feature axis"
  if batch.isEmpty || batch != front || d != width || decide (rows > cols) || k.shape != v.shape then
    return .fails "expected matching [..., heads, tokens, features] tensors"
  guard (size batch * rows * cols * d ≤ 4096)
  let scale ← Dense.rsqrt (Tensor.ofWhole d)
  let (swapped, transposed) ← Tensor.transpose batch.length (batch.length + 1) k.shape ks
  let arithmetic := floating Float.binary32
  let raw ← matmul arithmetic q.shape swapped qs transposed
  let scores ← raw.mapM (fun x => Math32.mul x scale)
  let groups := Dense.split cols (size batch * rows) scores
  let weights ← groups.zipIdx.mapM fun (row, i) => Dense.maskedRow (kept rows cols i) row
  let shape := batch.reverse ++ [rows, cols]
  let out ← matmul arithmetic shape v.shape weights.flatten vs
  guard (out.length = size q.shape)
  return .value (.tensor ⟨.float .float32, q.shape, .real .float32 out⟩)

/-- At width two the exponent is zero. For the single position zero
sin and cos are +0 and 1. Keep both products to preserve signs of zero. -/
private def zeroPair : List Num → Option (List Num)
  | [a, b] => do
    let ac ← Math32.mul a Math32.one
    let bs ← Math32.mul b Math32.zero
    let bc ← Math32.mul b Math32.one
    let asine ← Math32.mul a Math32.zero
    return [← Math32.sub ac bs, ← Math32.add bc asine]
  | _ => none

private def zeroRotation (t : Tensor) (base : Value) : Option Reply := do
  let 2 :: 1 :: _ := t.shape.reverse | none
  let .int (.ofNat b) := base | none
  guard (0 < b ∧ b ≤ 16777216)
  let xs ← cells t
  let rows ← (Dense.split 2 (xs.length / 2) xs).mapM zeroPair
  return .value (.tensor ⟨.float .float32, t.shape, .real .float32 rows.flatten⟩)

def names := ["urn:ebo:std:nn#causalAttention", "urn:ebo:std:nn#rope"]

def function (iri : String) (args : List Value) : Reply := match iri, args with
  | "urn:ebo:std:nn#argmax", [.tensor t] => (argmax t).getD .ask
  | "urn:ebo:std:nn#causalAttention", [.tensor q, .tensor k, .tensor v] =>
    (attend q k v).getD .ask
  | "urn:ebo:std:nn#rope", [.tensor t, base, .int 0] => (zeroRotation t base).getD .ask
  | _, _ => .ask

end Ebo.Attention
