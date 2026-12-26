/-
Finite lookup on declared RDF domains. The layout only sees coordinates.
Source keys, witnesses and the types of output values remain distinct.
-/
import Ebo.Dense

namespace Ebo.Tables

private abbrev Axis := List TableCoordinate
private abbrev Domains := List (List Rdf.Term)

private def coordinate : Value → Option TableCoordinate
  | .int n => some (.int n)
  | .iri s => some (.iri s)
  | .str s => some (.str s)
  | .bool b => some (.bool b)
  | _ => none

private def original : TableCoordinate → Value
  | .int n => .int n
  | .iri s => .iri s
  | .str s => .str s
  | .bool b => .bool b

private def terms (axes : List Axis) : Option Domains :=
  axes.mapM fun axis => axis.mapM fun cell => (original cell).asTerm

private def axis : Value → Option Axis
  | .int (.ofNat n) => do
    guard (0 < n ∧ n ≤ 256)
    return (List.range n).map fun i : Nat => .int (Int.ofNat i)
  | .list values => do
    guard (0 < values.length ∧ values.length ≤ 256)
    values.mapM coordinate
  | _ => none

private def axes (v : Value) (cap : Nat) : Option (List Axis) := do
  let .list dims := v | none
  guard (0 < dims.length ∧ dims.length ≤ cap)
  let result ← dims.mapM axis
  let domains ← terms result
  guard (domains.all fun d => decide d.Nodup)
  return result

private def codes (domains : Domains) (row : List Rdf.Term) : Option (List Nat) := do
  guard (domains.length = row.length)
  (domains.zip row).mapM fun (domain, x) => do
    let i := domain.idxOf x
    guard (i < domain.length)
    return i

private def sourceRows (source : Value) (arity : Nat) :
    Option (TableSource × List Rdf.Key) :=
  match source with
  | .rows rows => do
    guard (rows.columns.length = arity ∧ rows.bag.length ≤ 512)
    let keys := rows.keys
    return (.rows rows.columns keys.length rows.bag.length, keys)
  | .list items => do
    guard (items.length ≤ 512)
    let rows ← items.mapM fun v => do
      let .list xs := v | none
      guard (xs.length = arity)
      xs.mapM Value.asTerm
    return (.tuples items.length, rows)
  | .tensor ⟨dt, [n, cols], .whole values⟩ => do
    guard (cols = arity ∧ n ≤ 512 ∧ n * cols = values.length)
    guard (Dense.validIntegers dt values)
    let cells ← values.mapM fun i => do
      guard (0 ≤ i ∧ (Tensor.Dtype.int 64).holds i)
      (Value.int i).asTerm
    return (.tensor n, Dense.split cols n cells)
  | _ => none

/-- A repeated record must agree on every output. Check conflicts as
records arrive, before testing completeness of the whole input domain. -/
private def collect (encode : Rdf.Key → Option (Nat × List Nat)) :
    List Rdf.Key → List (Nat × List Nat) → Except String (List (Nat × List Nat))
  | [], records => .ok records
  | row :: rest, records => match encode row with
    | none => .error "coordinate outside declared axis"
    | some (i, ys) => match records.lookup i with
      | none => collect encode rest ((i, ys) :: records)
      | some old => if old = ys then collect encode rest records
        else .error "nonfunctional relation"

def complete (count : Nat) (records : List (Nat × List Nat)) :
    Except String (List (List Nat)) := do
  (List.range count).mapM fun i => do
    let some row := records.lookup i | throw "incomplete relation"
    return row

private def normalize (src : Value) (inputs outputs : Domains) :
    Option (Except String (TableSource × List (List Nat))) := do
  let dims := inputs.map List.length
  let count := Tensor.size dims
  guard (count ≤ 256)
  let (source, rows) ← sourceRows src (inputs.length + outputs.length)
  guard (count * rows.length ≤ 32768)
  let encode : Rdf.Key → Option (Nat × List Nat) := fun row => do
    let xs ← codes inputs (row.take inputs.length)
    let ys ← codes outputs (row.drop inputs.length)
    let i ← Tensor.offset dims xs
    return (i, ys)
  match collect encode rows [] with
  | .error why => return .error why
  | .ok records => return (complete count records).map fun cells => (source, cells)

private def discover (src domains ranges : Value) : Option Reply := do
  let xs ← axes domains 17
  let ys ← axes ranges 2
  let inputs ← terms xs
  let outputs ← terms ys
  let normalized ← normalize src inputs outputs
  match normalized with
  | .error why => return .fails why
  | .ok (source, cells) =>
    let layout ← FiniteLayout.derive (inputs.map List.length) (outputs.map List.length) cells
    return .value (.table ⟨inputs, ys, layout, source⟩)

private def lookup (t : LookupTable) (coords : List Value) : Option Reply := do
  if coords.length ≠ t.inputs.length then return .fails "lookup arity mismatch"
  let key ← coords.mapM Value.asTerm
  let some ids := codes t.inputs key | return .fails "coordinate outside declared axis"
  let result ← t.layout.lookup ids
  guard (result.length = t.outputs.length)
  let values ← (t.outputs.zip result).mapM fun (domain, i) => domain[i]?.map original
  return .value (.list values)

private def verify (t : LookupTable) (src : Value) : Option Reply := do
  let outputs ← terms t.outputs
  let normalized ← normalize src t.inputs outputs
  match normalized with
  | .error why => return .fails why
  | .ok (_, cells) => return .value (.bool (t.layout.verify cells))

def names : List String := ["urn:ebo:std:discovery#discoverTable", "urn:ebo:std:discovery#lookup",
  "urn:ebo:std:discovery#tableBytes", "urn:ebo:std:discovery#verifyTable"]

def function (iri : String) (args : List Value) : Reply := match iri, args with
  | "urn:ebo:std:discovery#discoverTable", [src, xs, ys] => (discover src xs ys).getD .ask
  | "urn:ebo:std:discovery#lookup", [.table t, .list key] => (lookup t key).getD .ask
  | "urn:ebo:std:discovery#verifyTable", [.table t, src] => (verify t src).getD .ask
  | "urn:ebo:std:discovery#tableBytes", [.table t] => .value (.bytes t.layout.bytes)
  | _, _ => .ask

end Ebo.Tables
