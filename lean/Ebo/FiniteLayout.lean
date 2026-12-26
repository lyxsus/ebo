import Ebo.Tensor

/-! Finite tables of natural coordinates, after checking the original RDF
domains and normalizing the source to one output tuple per input. The final
input coordinate varies fastest. Compare representation/packing.rs and the
independent decoder in ebo-skill/src/layout.rs. -/

namespace Ebo.FiniteLayout

structure Block where
  axes : List Nat
  fields : List Nat
  widths : List Nat
  payload : List Nat
  deriving DecidableEq, Repr

structure Layout where
  inputCardinalities : List Nat
  outputCardinalities : List Nat
  dependsOn : List (List Nat)
  records : List Block
  deriving DecidableEq, Repr

/-- A singleton axis needs no bits. -/
def width (n : Nat) : Nat := if n ≤ 1 then 0 else Nat.log2 (n - 1) + 1

private def bytesFor (bits : Nat) : Nat := (bits + 7) / 8

private def selectAxes (axes xs : List Nat) : List Nat :=
  xs.zipIdx.filterMap fun p => if axes.contains p.2 then some p.1 else none

def Block.bytes (b : Block) : Nat := b.payload.length

def Layout.cases (l : Layout) : Nat := Tensor.size l.inputCardinalities

def Layout.widths (l : Layout) : List Nat := l.outputCardinalities.map width

def Layout.alignedJointBytes (l : Layout) : Nat := l.cases * (l.widths.map bytesFor).sum

def Layout.packedJointBytes (l : Layout) : Nat := bytesFor (l.cases * l.widths.sum)

def Layout.separateProjectedBytes (l : Layout) : Nat :=
  ((l.dependsOn.zip l.widths).map fun p =>
    bytesFor (Tensor.size (selectAxes p.1 l.inputCardinalities) * p.2)).sum

def Layout.bytes (l : Layout) : List Nat := l.records.flatMap (·.payload)

def Layout.recordBytes (l : Layout) : Nat := (l.records.map Block.bytes).sum

/-- The search counts candidates across all nonempty subsets. With two
outputs, there is one for each singleton and two for the full set. -/
def Layout.partitionChoices (l : Layout) : Nat :=
  if l.outputCardinalities.length = 1 then 1 else 4

def Layout.allPartitions (_ : Layout) : Bool := true

private def dimensions (inputs outputs : List Nat) : Bool :=
  decide (1 ≤ inputs.length ∧ inputs.length ≤ 17 ∧
    1 ≤ outputs.length ∧ outputs.length ≤ 2) &&
  (inputs ++ outputs).all (fun n => decide (1 ≤ n ∧ n ≤ 65536)) &&
  decide (Tensor.size inputs ≤ 256)

private def reference (inputs outputs : List Nat) (cells : List (List Nat)) : Bool :=
  dimensions inputs outputs && cells.length == Tensor.size inputs &&
    cells.all (fun row => (Tensor.offset outputs row).isSome)

/-! ### Decoder -/

/-- Independently characterize the smallest bit width holding a domain. -/
private def fitsWidth (n w : Nat) : Bool :=
  decide (w ≤ 16) && decide (n ≤ 2 ^ w) &&
    (w == 0 || decide (2 ^ (w - 1) < n))

private def word (payload : List Nat) : Nat :=
  payload.foldr (fun b acc => b + 256 * acc) 0

private def checkedBlock (inputs outputs : List Nat) (b : Block) : Option Unit := do
  guard (b.axes = (List.range inputs.length).filter (fun i => b.axes.contains i))
  guard (!b.fields.isEmpty && b.fields.length == b.widths.length)
  let ranges ← b.fields.mapM fun i => outputs[i]?
  guard ((ranges.zip b.widths).all fun p => fitsWidth p.1 p.2)
  let bits := Tensor.size (selectAxes b.axes inputs) * b.widths.sum
  guard (b.payload.length = bytesFor bits)
  guard (b.payload.all fun byte => decide (byte < 256))
  guard (word b.payload < 2 ^ bits)

private def wellFormed (l : Layout) : Bool :=
  let fields := l.records.flatMap (·.fields)
  let n := l.outputCardinalities.length
  dimensions l.inputCardinalities l.outputCardinalities &&
    decide (l.records.length ≤ n) && fields.length == n &&
    (List.range n).all (fun i => fields.contains i) &&
    l.records.all (fun b => (checkedBlock l.inputCardinalities l.outputCardinalities b).isSome)

private def readFields : List Nat → Nat → List Nat
  | [], _ => []
  | w :: ws, bits =>
    let base := 2 ^ w
    bits % base :: readFields ws (bits / base)

private def readBlock (inputs key : List Nat) (b : Block) : Option (List (Nat × Nat)) := do
  let row ← Tensor.offset (selectAxes b.axes inputs) (selectAxes b.axes key)
  let bits := word b.payload / 2 ^ (row * b.widths.sum)
  return b.fields.zip (readFields b.widths bits)

/-- Select the projected record in each block and restore the original
output order. Unused high padding bits must be zero. -/
def Layout.decode (l : Layout) (key : List Nat) : Option (List Nat) := do
  guard (wellFormed l)
  guard (Tensor.offset l.inputCardinalities key).isSome
  let blocks ← l.records.mapM (readBlock l.inputCardinalities key)
  let fields := blocks.flatten
  let values ← (List.range l.outputCardinalities.length).mapM fun i => fields.lookup i
  guard (Tensor.offset l.outputCardinalities values).isSome
  return values

def Layout.lookup (l : Layout) (key : List Nat) : Option (List Nat) := l.decode key

/-- The caller must normalize a candidate relation before interpreting
the result as a Boolean. Check all cells, even if a block omits every axis. -/
def Layout.verify (l : Layout) (cells : List (List Nat)) : Bool :=
  reference l.inputCardinalities l.outputCardinalities cells &&
    cells.zipIdx.all fun p =>
      decide (l.lookup (Tensor.place l.inputCardinalities p.2) = some p.1)

theorem verify_lookup {l : Layout} {cells : List (List Nat)}
    (checked : l.verify cells = true) {row : List Nat} {i : Nat}
    (cell : (row, i) ∈ cells.zipIdx) :
    l.lookup (Tensor.place l.inputCardinalities i) = some row := by
  simp only [Layout.verify, Bool.and_eq_true] at checked
  exact of_decide_eq_true (List.all_eq_true.mp checked.2 (row, i) cell)

/-! ### Producer -/

/-- Compare each coordinate with zero while all other coordinates are
fixed. The complete input product includes this reference cell. -/
private def dependencies (inputs : List Nat) (cells : List (List Nat))
    (field : Nat) : List Nat :=
  (List.range inputs.length).filter fun axis =>
    let stride := Tensor.size (inputs.drop (axis + 1))
    let n := inputs[axis]?.getD 0
    cells.zipIdx.any fun pair =>
      let delta := (pair.2 / stride % n) * stride
      let row := pair.1
      let baseline := cells[pair.2 - delta]?.bind fun other => other[field]?
      delta != 0 && row[field]? != baseline

/-- Keeping exactly the rows with zero omitted coordinates selects one
representative of each projected input in row-major order. -/
private def makeBlock (inputs widths : List Nat) (deps cells : List (List Nat))
    (fields : List Nat) : Option Block := do
  let used ← fields.mapM fun i => deps[i]?
  let axes := (List.range inputs.length).filter fun i => used.any (fun xs => xs.contains i)
  let sizes ← fields.mapM fun i => widths[i]?
  let rows := cells.zipIdx.filter fun p =>
    (Tensor.place inputs p.2).zipIdx.all fun k => axes.contains k.2 || k.1 == 0
  let records ← rows.mapM fun p => do
    let row := p.1
    let values ← fields.mapM fun i => row[i]?
    return values.zip sizes
  let packed := records.flatten.foldr (fun p acc => p.1 + 2 ^ p.2 * acc) 0
  let n := bytesFor (records.length * sizes.sum)
  let payload := (List.range n).map fun i => packed / 256 ^ i % 256
  return ⟨axes, fields, sizes, payload⟩

private def propose (inputs outputs : List Nat) (cells : List (List Nat)) : Option Layout := do
  guard (reference inputs outputs cells)
  let fields := List.range outputs.length
  let deps := fields.map (dependencies inputs cells)
  let block := makeBlock inputs (outputs.map width) deps cells
  let joint ← block fields
  let separate ← fields.mapM fun i => block [i]
  -- Minimize bytes, then the number of blocks.
  let records := if joint.bytes ≤ (separate.map Block.bytes).sum then [joint] else separate
  return ⟨inputs, outputs, deps, records⟩

def derive (inputs outputs : List Nat) (cells : List (List Nat)) : Option Layout :=
  match propose inputs outputs cells with
  | none => none
  | some l => if l.verify cells then some l else none

theorem derive_verified {inputs outputs : List Nat} {cells : List (List Nat)} {l : Layout}
    (h : derive inputs outputs cells = some l) : l.verify cells = true := by
  cases hp : propose inputs outputs cells with
  | none => simp [derive, hp] at h
  | some candidate =>
    cases hv : candidate.verify cells with
    | false => simp [derive, hp, hv] at h
    | true =>
      have same : candidate = l := by simpa [derive, hp, hv] using h
      exact same ▸ hv

end Ebo.FiniteLayout
