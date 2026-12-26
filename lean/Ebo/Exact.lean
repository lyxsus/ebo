/-
Exact linear algebra. The two integer components share a positive denominator.
No conversion to a floating point approximation occurs at an intermediate step.
-/
import Ebo.Match

namespace Ebo.Exact

structure Scalar where
  re : Int
  im : Int
  den : Nat
  deriving Repr, DecidableEq, Inhabited

namespace Scalar

def real (n : Int) : Scalar := ⟨n, 0, 1⟩

def normalize (a b : Int) (d : Nat) : Scalar :=
  let g := Nat.gcd (Nat.gcd a.natAbs b.natAbs) d
  ⟨a / g, b / g, d / g⟩

def conjugate (x : Scalar) : Scalar := { x with im := -x.im }

theorem conjugate_twice (x : Scalar) : x.conjugate.conjugate = x := by
  cases x
  simp [conjugate]

def neg (x : Scalar) : Scalar := ⟨-x.re, -x.im, x.den⟩

def plus (x y : Scalar) : Scalar :=
  normalize (x.re * y.den + y.re * x.den) (x.im * y.den + y.im * x.den) (x.den * y.den)

def times (x y : Scalar) : Scalar :=
  normalize (x.re * y.re - x.im * y.im) (x.im * y.re + x.re * y.im) (x.den * y.den)

def reciprocal (x : Scalar) : Option Scalar := do
  let d := x.re.natAbs ^ 2 + x.im.natAbs ^ 2
  guard (d ≠ 0)
  return normalize (x.re * x.den) (-x.im * x.den) d

/-- Stay inside the exact runtime's number budget. The common denominator
makes this check conservative when components reduce independently. -/
def small (x : Scalar) : Bool :=
  decide (0 < x.den ∧ x.den < 2 ^ 16384 ∧ x.re.natAbs < 2 ^ 16384 ∧ x.im.natAbs < 2 ^ 16384)

def asText (n : Int) (d : Nat) : String :=
  let g := Nat.gcd n.natAbs d
  if d = g then toString (n / g) else s!"{n / g}/{d / g}"

def text (x : Scalar) : String :=
  let re := asText x.re x.den
  let coef := asText x.im.natAbs x.den
  let im := if coef = "1" then "i" else coef ++ "i"
  if x.im = 0 then re
  else if x.re = 0 then (if x.im < 0 then "-" else "") ++ im
  else re ++ (if x.im < 0 then "-" else "+") ++ im
end Scalar

abbrev Vector := List Scalar

structure Matrix where
  rows : List Vector
  width : Nat
  rowKeys : List Rdf.Term := []
  columnKeys : List Rdf.Term := []
  deriving Repr, DecidableEq

def dot (a b : Vector) : Option Scalar := do
  guard (a.length = b.length)
  (a.zip b).foldlM (init := Scalar.real 0) fun acc (x, y) => do
    let z := x.times y
    let next := acc.plus z
    guard (z.small && next.small)
    return next

def inner (a b : Vector) := dot (a.map Scalar.conjugate) b

namespace Matrix

def isReal (m : Matrix) : Bool := m.rows.all fun row => row.all (·.im == 0)

def transpose (m : Matrix) (adjoint : Bool) : Matrix :=
  let cols := (List.range m.width).map fun j => m.rows.map fun r =>
    let v := r[j]?.getD (Scalar.real 0)
    if adjoint then v.conjugate else v
  ⟨cols, m.rows.length, m.columnKeys, m.rowKeys⟩

def applyTo (m : Matrix) (v : Vector) : Option Vector := do
  guard (m.width = v.length)
  m.rows.mapM (dot · v)

def product (a b : Matrix) : Option Matrix := do
  guard (a.width = b.rows.length ∧ a.columnKeys = b.rowKeys)
  guard (a.rows.length * b.width ≤ 65536 ∧ a.rows.length * a.width * b.width ≤ 4194304)
  let columns := (b.transpose false).rows
  let rows ← a.rows.mapM fun r => columns.mapM (dot r)
  return ⟨rows, b.width, a.rowKeys, b.columnKeys⟩

def unitRows (n : Nat) : List Vector :=
  (List.range n).map fun i => (List.range n).map fun j => Scalar.real (if i = j then 1 else 0)

/-- Pivot on the coefficient side only. Keep the same row operations on
the augmented identity. Reject any step outside the exact number budget. -/
def pivot (rows : List Vector) (j : Nat) : Option (List Vector) := do
  let candidates := rows.drop j
  let k ← candidates.findIdx? fun row => (row[j]?).any fun v => v.re != 0 || v.im != 0
  let p ← rows[j + k]?
  let old ← rows[j]?
  let scale ← (← p[j]?).reciprocal
  let basis := p.map (Scalar.times scale)
  guard (basis.all Scalar.small)
  (rows.set (j + k) old).zipIdx.mapM fun (r, i) => do
    if i = j then return basis
    let factor ← r[j]?
    let out := (r.zip basis).map fun (x, y) => x.plus (factor.times y).neg
    guard (out.all Scalar.small)
    return out

/-- The runtime requires both products to be the identity. Failure to
construct a candidate alone does not establish singularity. -/
def inverse (a : Matrix) : Option Matrix := do
  let n := a.width
  guard (0 < n ∧ n ≤ 16 ∧ a.rows.length = n)
  let unit := unitRows n
  let aug := (a.rows.zip unit).map fun (r, idRow) => r ++ idRow
  let rows ← (List.range n).foldlM pivot aug
  let b : Matrix := ⟨rows.map (·.drop n), n, a.columnKeys, a.rowKeys⟩
  let l ← a.product b
  let r ← b.product a
  guard (l.rows = unit ∧ r.rows = unit)
  return b
end Matrix
end Ebo.Exact
