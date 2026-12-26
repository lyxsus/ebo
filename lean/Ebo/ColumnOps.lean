/- The Int64 part of ebo-runtime/src/program/columns.rs. Bounds here limit
kernel evaluation. A larger instance, a floating column or a packed store
is left to the host. -/
import Ebo.Dense

namespace Ebo.ColumnOps

private def limit : Nat := 256
private def fits (x : Int) : Bool := (Tensor.Dtype.int 64).holds x

private def ints : Value → Option (List Int)
  | .tensor ⟨.int 64, [n], .whole xs⟩ => do
    guard (n ≤ limit)
    guard ((xs.take (n + 1)).length = n)
    guard (xs.all fits)
    return xs
  | _ => none

private def vector (xs : List Int) : Value :=
  .tensor ⟨.int 64, [xs.length], .whole xs⟩

private def checked (xs : List Int) : Reply :=
  bif xs.all fits then .value (vector xs) else .fails "integer column overflow"

private def scalar : Value → Option Int
  | .int n => bif fits n then some n else none
  | .bool b => some (bif b then 1 else 0)
  | _ => none

private inductive Side where
  | constant (x : Int)
  | column (xs : List Int)

private def side (v : Value) : Option Side :=
  match scalar v with
  | some x => some (.constant x)
  | none => (ints v).map Side.column

private def extent : Side → Option Nat
  | .constant _ => none
  | .column xs => some xs.length

/-- Only equalRange repeats a one-cell column. All three operations repeat
scalars, including when the shared length is zero. -/
private def fill (n : Nat) (singletons : Bool) : Side → Option (List Int)
  | .constant x => some (List.replicate n x)
  | .column xs =>
    if xs.length = n then some xs
    else match xs with
      | [x] => bif singletons then some (List.replicate n x) else none
      | _ => none

private def bit (b : Bool) : Int := bif b then 1 else 0

private def operation : String → Option (Int → Int → Int)
  | "==" => some fun x y => bit (x == y)
  | "!=" => some fun x y => bit (x != y)
  | "<"  => some fun x y => bit (decide (x < y))
  | "<=" => some fun x y => bit (decide (x ≤ y))
  | ">"  => some fun x y => bit (decide (x > y))
  | ">=" => some fun x y => bit (decide (x ≥ y))
  | "+" => some (· + ·)
  | "-" => some (· - ·)
  | "*" => some (· * ·)
  | "min" => some min
  | "max" => some max
  | _ => none

private def mismatch : Reply := .fails "columns differ in length"

private def combine (op : String) (left right : Value) : Option Reply := do
  let f ← operation op
  let a ← side left
  let b ← side right
  let n :: _ := [a, b].filterMap extent | return .fails "expected at least one column"
  let some xs := fill n false a | return mismatch
  let some ys := fill n false b | return mismatch
  return checked (List.zipWith f xs ys)

private def choose (mask left right : Value) : Option Reply := do
  let bits ← ints mask
  let a ← side left
  let b ← side right
  let some xs := fill bits.length false a | return mismatch
  let some ys := fill bits.length false b | return mismatch
  let cells := List.zipWith (fun (m : Int) (p : Int × Int) => bif m == 0 then p.2 else p.1)
    bits (xs.zip ys)
  return .value (vector cells)

/-! ## Stable ordering by the first column, then the second, and so on -/

private def rowLE : List Int → List Int → Bool
  | [], _ => true
  | _, [] => false
  | x :: xs, y :: ys => bif x == y then rowLE xs ys else decide (x < y)

/-- Inserting from right to left puts an earlier row before equal later rows. -/
private def insertRow (row : List Int × Nat) : List (List Int × Nat) → List (List Int × Nat)
  | [] => [row]
  | other :: rest => bif rowLE row.1 other.1 then row :: other :: rest
    else other :: insertRow row rest

private def sortIndex (columns : List Value) : Option Reply := do
  guard ((columns.take 17).length ≤ 16)
  let cols ← columns.mapM ints
  let first :: rest := cols | return .fails "expected at least one column"
  let n := first.length
  if rest.any (fun xs => xs.length != n) then return mismatch
  guard (n * n * cols.length ≤ 32768)
  let rows := cols.foldr (fun xs acc => List.zipWith (fun x row => x :: row) xs acc)
    (List.replicate n ([] : List Int))
  let ordered := rows.zipIdx.foldr insertRow []
  return .value (vector (ordered.map fun row => Int.ofNat row.2))

/-! ## Half-open windows and positions -/

private def part (xs : List Int) (bounds : Int × Int) : Option (List Int) := do
  let (a, b) := bounds
  guard (0 ≤ a ∧ a ≤ b ∧ b.toNat ≤ xs.length)
  return (xs.drop a.toNat).take (b - a).toNat

private def ascendingFrom (x : Int) : List Int → Bool
  | [] => true
  | y :: ys => decide (x ≤ y) && ascendingFrom y ys

private def ascending : List Int → Bool
  | [] => true
  | x :: xs => ascendingFrom x xs

/-- For an ascending window these counts are exactly the two partition
points. An unsorted window has no such guarantee, even when its neighbours
are sorted. Origins and results are absolute positions in the source. -/
private def equalRange (sorted wanted low high : Value) : Option Reply := do
  let xs ← ints sorted
  let w ← side wanted
  let a ← side low
  let b ← side high
  let n := (([w, a, b].filterMap extent).filter (· != 1)).headD 1
  let some keys := fill n true w | return mismatch
  let some starts := fill n true a | return mismatch
  let some stops := fill n true b | return mismatch
  guard (n * xs.length ≤ 32768)
  let some windows := (starts.zip stops).mapM (part xs)
    | return .fails "range outside the column"
  guard (windows.all ascending)
  let pairs := (keys.zip starts).zip windows
  let lows := pairs.map fun ((key, start), cells) =>
    start + Int.ofNat (cells.filter fun x => decide (x < key)).length
  let highs := pairs.map fun ((key, start), cells) =>
    start + Int.ofNat (cells.filter fun x => decide (x ≤ key)).length
  return .value (.record [("high", vector highs), ("low", vector lows)])

/-- Endpoints may be negative. Only the checked signed difference must be
nonnegative. Bound total expansion before creating any position lists. -/
private def expandRanges (low high : Value) : Option Reply := do
  let starts ← ints low
  let stops ← ints high
  if starts.length ≠ stops.length then return mismatch
  let widths := List.zipWith (fun a b => b - a) starts stops
  if widths.any (fun d => decide (d < 0) || !fits d) then
    return .fails "a range ends before it starts"
  let counts := widths.map Int.toNat
  guard (counts.sum ≤ limit)
  let parents := counts.zipIdx.flatMap fun (n, i) => List.replicate n (Int.ofNat i)
  let positions := (starts.zip counts).flatMap fun (a, n) =>
    (List.range n).map fun i => a + Int.ofNat i
  return .value (.record [("at", vector positions), ("parent", vector parents)])

/-! ## Signed 64-bit sums -/

/-- The entry at zero is the initial total. -/
def partials (a : Int) : List Int → List Int
  | [] => [a]
  | x :: xs => a :: partials (a + x) xs

theorem partials_at (a : Int) (xs : List Int) (i : Nat) (h : i ≤ xs.length) :
    (partials a xs)[i]? = some (a + (xs.take i).sum) := by
  induction xs generalizing a i with
  | nil =>
    have hi : i = 0 := by simpa using h
    subst i
    simp [partials]
  | cons x xs ih =>
    cases i with
    | zero => simp [partials]
    | succ i =>
      have bound : i ≤ xs.length := Nat.le_of_succ_le_succ h
      simpa [partials, Int.add_assoc] using ih (a + x) i bound

/-- Each window starts at zero. Checking every partial sum prevents a later
cancellation from hiding an earlier overflow. Inspect the windows in order
so the first invalid range or arithmetic failure determines the error. -/
private def sums (xs : List Int) : List (Int × Int) → List Int → Reply
  | [], done => .value (vector done.reverse)
  | bounds :: rest, done => match part xs bounds with
    | none => .fails "range outside the column"
    | some cells =>
      bif (partials 0 cells).all fits then sums xs rest (cells.sum :: done)
      else .fails "integer column overflow"

/-- A lone bound forms no window, including when it is outside the column. -/
private def rangeSums (values bounds : Value) : Option Reply := do
  let xs ← ints values
  let edges ← ints bounds
  guard (xs.length * edges.length ≤ 32768)
  return sums xs (edges.zip (edges.drop 1)) []

def names : List String :=
  ["urn:ebo:std:columns#series", "urn:ebo:std:columns#repeated",
   "urn:ebo:std:columns#combine", "urn:ebo:std:columns#choose",
   "urn:ebo:std:columns#whereTrue", "urn:ebo:std:columns#sortIndex",
   "urn:ebo:std:columns#equalRange", "urn:ebo:std:columns#expandRanges",
   "urn:ebo:std:columns#runningSum", "urn:ebo:std:columns#rangeSums"]

private def applyColumn : String → List Value → Option Reply
  | "urn:ebo:std:columns#series", [.int (.ofNat n)] => do
    guard (n ≤ limit)
    return .value (vector ((List.range n).map Int.ofNat))
  | "urn:ebo:std:columns#repeated", [v, .int (.ofNat n)] => do
    guard (n ≤ limit)
    let x ← scalar v
    return .value (vector (List.replicate n x))
  | "urn:ebo:std:columns#combine", [.str op, a, b] => combine op a b
  | "urn:ebo:std:columns#choose", [mask, a, b] => choose mask a b
  | "urn:ebo:std:columns#whereTrue", [mask] => do
    let cells ← ints mask
    let rows := cells.zipIdx.filter (fun row => row.1 != 0)
    return .value (vector (rows.map fun row => Int.ofNat row.2))
  | "urn:ebo:std:columns#sortIndex", [.list cols] => sortIndex cols
  | "urn:ebo:std:columns#equalRange", [xs, keys, lo, hi] => equalRange xs keys lo hi
  | "urn:ebo:std:columns#expandRanges", [lo, hi] => expandRanges lo hi
  | "urn:ebo:std:columns#runningSum", [v] => do
    let xs ← ints v
    return checked (partials 0 xs)
  | "urn:ebo:std:columns#rangeSums", [v, bounds] => rangeSums v bounds
  | _, _ => none

def function (iri : String) (args : List Value) : Reply :=
  (applyColumn iri args).getD .ask

end Ebo.ColumnOps
