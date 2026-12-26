import Ebo.Value

namespace Ebo.Linear
open Exact

def scalar : Value → Option Scalar
  | .int n => some (.real n)
  | .frac n d => some ⟨n, 0, d⟩
  | .complex z => some z
  | _ => none

def asValue (z : Scalar) : Value :=
  if z.im = 0 then ratio z.re z.den else .complex z

def result : Option Scalar → Reply
  | some z => if z.small then .value (asValue z) else .ask
  | none => .ask

def arithmetic (op : Op) (a b : Value) : Reply :=
  match scalar a, scalar b with
  | some x, some y => match op with
    | .add => result (some (x.plus y))
    | .sub => result (some (x.plus y.neg))
    | .mul => result (some (x.times y))
    | .div =>
      let norm := y.times y.conjugate
      if !norm.small then .ask
      else if norm.re = 0 then .fails "division by zero"
      else if !(x.times y.conjugate).small then .ask
      else result (y.reciprocal.map (x.times ·))
    | _ => .ask
  | _, _ => .ask

def matrix (items : List Value) : Reply :=
  let rows := items.mapM fun
    | .list xs => xs.mapM scalar
    | _ => none
  match rows with
  | none => .ask
  | some rs =>
    let width := (rs.headD []).length
    if width = 0 ∨ rs.any (fun r => r.length != width) then
      .fails "matrix requires nonempty rows of equal length"
    else if rs.length * width > 65536 then .ask
    else .value (.matrix ⟨rs, width, [], []⟩)

def multiply : Value → Value → Reply
  | .matrix a, .vector b =>
    if a.rows.isEmpty && b.any (fun v => v.im != 0) then .fails "expected a nonempty matrix"
    else if a.width ≠ b.length then .fails "matrix and vector dimensions differ"
    else match a.applyTo b with
      | some xs => .value (.vector xs)
      | none => .ask
  | .matrix a, .matrix b =>
    if a.rows.isEmpty || b.rows.isEmpty then .fails "expected a nonempty matrix"
    else if a.width ≠ b.rows.length ∨ a.columnKeys ≠ b.rowKeys then .fails "matrix product axis mismatch"
    else match a.product b with
      | some m => .value (.matrix m)
      | none => .ask
  | _, _ => .ask

def names := ["urn:ebo:std:math#matrix", "urn:ebo:std:math#vec", "urn:ebo:std:math#dropRows",
    "urn:ebo:std:tensor#inner", "urn:ebo:std:tensor#adjoint", "urn:ebo:std:tensor#inverse",
    "urn:ebo:std:tensor#pullback", "urn:ebo:std:tensor#transpose"]

def function (iri : String) (args : List Value) : Reply :=
  match iri, args with
  | "urn:ebo:std:math#matrix", [.list items] => matrix items
  | "urn:ebo:std:math#vec", [.list items] => match items.mapM scalar with
    | some xs => .value (.vector xs)
    | none => .ask
  | "urn:ebo:std:math#dropRows", [.matrix m, .int (.ofNat n)] =>
    if !m.isReal then .ask
    else if n > m.rows.length then .fails "dropRows exceeds the number of rows"
    else .value (.matrix { m with rows := m.rows.drop n, rowKeys := m.rowKeys.drop n })
  | "urn:ebo:std:tensor#inner", [.vector a, .vector b] =>
    if a.length ≠ b.length then .fails "inner product length mismatch"
    else result (inner a b)
  | "urn:ebo:std:tensor#transpose", [.matrix m] =>
    if m.rows.isEmpty then .ask else .value (.matrix (m.transpose false))
  | "urn:ebo:std:tensor#adjoint", [.matrix m] =>
    if m.rows.isEmpty then .ask else .value (.matrix (m.transpose true))
  | "urn:ebo:std:tensor#pullback", [.matrix m, .vector v] =>
    if m.rows.isEmpty then .ask else multiply (.matrix (m.transpose true)) (.vector v)
  | "urn:ebo:std:tensor#inverse", [.matrix m] => match m.inverse with
    | some inv => .value (.matrix inv)
    | none => .ask
  | _, _ => .ask
end Ebo.Linear
