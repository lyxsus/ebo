/- Bounded Int64 column storage from ebo-runtime/src/program/packed.rs.
The observable representation is a record containing actual typed vectors.
Readers only accept a packed record when its complete metadata and cells
agree with a fresh encoding of its decoded rows. -/
import Ebo.Packed
import Ebo.ColumnOps

namespace Ebo.StoredColumns

private def limit : Nat := 64
private def far : Nat := 2 ^ 32
private def word : Nat := 2 ^ 64
private def fits (x : Int) : Bool := (Tensor.Dtype.int 64).holds x

private def narrow (highest : Nat) : Tensor.Dtype :=
  if highest < 256 then .uint 8
  else if highest < 65536 then .uint 16
  else if highest < far then .uint 32
  else .int 64

private def width (highest : Nat) : Nat := Packed.bits (narrow highest) / 8

private def short : Tensor.Dtype → Bool
  | .uint 8 | .uint 16 | .uint 32 | .int 64 => true
  | _ => false

private def vector (t : Tensor.Dtype) (xs : List Int) : Value :=
  .tensor ⟨t, [xs.length], .whole xs⟩

private def integers := vector (.int 64)

private def readVector (cap : Nat) : Value → Option (Tensor.Dtype × List Int)
  | .tensor ⟨t, [n], .whole xs⟩ => do
    guard (short t)
    guard (n ≤ cap)
    guard ((xs.take (n + 1)).length = n)
    guard (xs.all t.holds)
    return (t, xs)
  | _ => none

private def ints (v : Value) : Option (List Int) := do
  let (t, xs) ← readVector limit v
  guard (t = .int 64)
  return xs

/-- A code vector gives either one code per row or a position for each
code and an end position. The dictionary is always stored as Int64. -/
structure Layout where
  count : Nat
  base : Int
  split : Int
  values : List Int
  starts : Bool
  dtype : Tensor.Dtype
  data : List Int
  deriving DecidableEq

/-- The runtime sorts record fields by name. -/
def Layout.record (p : Layout) : Value :=
  let data := vector p.dtype p.data
  bif p.starts then
    .record [("base", .int p.base), ("count", .int p.count), ("split", .int p.split),
      ("starts", data), ("values", integers p.values)]
  else
    .record [("base", .int p.base), ("cells", data), ("count", .int p.count),
      ("split", .int p.split), ("values", integers p.values)]

private def header (n : Nat) (base split : Int) (starts : Bool) (data values : Value) :
    Option Layout := do
  guard (n ≤ limit)
  let (dtype, codes) ← readVector 512 data
  let dictionary ← ints values
  return ⟨n, base, split, dictionary, starts, dtype, codes⟩

private def parse : Value → Option Layout
  | .record [("base", .int b), ("cells", data), ("count", .int (.ofNat n)),
      ("split", .int s), ("values", vs)] => header n b s false data vs
  | .record [("base", .int b), ("count", .int (.ofNat n)), ("split", .int s),
      ("starts", data), ("values", vs)] => header n b s true data vs
  | _ => none

private def offset (base x : Int) : Nat := (x - base).toNat

private def signed (x : Nat) : Int :=
  if x < 2 ^ 63 then Int.ofNat x else Int.ofNat x - Int.ofNat word

private def unsigned (x : Int) : Nat :=
  if x < 0 then (x + Int.ofNat word).toNat else x.toNat

private def decodeCode (p : Layout) (k : Nat) : Option Int := do
  -- The all-ones word collides with the runtime's missing-code sentinel.
  if p.split = -1 then guard (k < word - 1)
  if 0 ≤ p.split ∧ p.split.toNat ≤ k then
    return ← p.values[k - p.split.toNat]?
  let x := p.base + Int.ofNat k
  guard (fits x)
  return x

private def rowCodes (p : Layout) : Option (List Nat) := do
  if !p.starts then
    guard (p.data.length = p.count)
    return p.data.map unsigned
  guard (0 ≤ p.split ∧ p.data.length = p.split.toNat + p.values.length + 1)
  guard (p.data.head? = some 0 ∧ p.data.getLast? = some (Int.ofNat p.count))
  let spans := p.data.zip (p.data.drop 1)
  guard (spans.all fun (a, b) => decide (0 ≤ a ∧ a ≤ b ∧ b.toNat ≤ p.count))
  return spans.zipIdx.flatMap fun ((a, b), k) => List.replicate (b - a).toNat k

/-- Shape and code checks precede expansion, including the terminal position
of a starts vector. Noncanonical layouts are filtered separately by read. -/
def decode (p : Layout) : Option (List Int) := do
  guard (p.count ≤ limit ∧ (p.values.take (limit + 1)).length ≤ limit)
  guard ((p.data.take 513).length ≤ 512)
  guard (short p.dtype && p.data.all p.dtype.holds)
  guard (fits p.base && p.values.all fits)
  guard ((p.split = -1 ∧ p.values = [] ∧ p.starts = false) ∨
    (0 ≤ p.split ∧ p.split.toNat ≤ far))
  let codes ← rowCodes p
  guard (codes.length = p.count)
  codes.mapM (decodeCode p)

private def insertKey (x : Int) : List Int → List Int
  | [] => [x]
  | y :: ys =>
    if x < y then x :: y :: ys
    else if x = y then y :: ys
    else y :: insertKey x ys

private def ascendingFrom (x : Int) : List Int → Bool
  | [] => true
  | y :: ys => decide (x ≤ y) && ascendingFrom y ys

private inductive Choice where
  | raw
  | cells (split : Nat) (values : List Int)
  | starts (split : Nat) (values : List Int)

/-- Compare byte counts in Rust's layout order. In a tie the later layout
wins. At this bound all distinct keys fit the small-dictionary search. -/
private def select (n near : Nat) (distant keys : List Int) (rising : Bool) : Choice :=
  let codes := near + distant.length
  let listed := 8 * distant.length
  let row := width n
  let consider (best : Nat × Choice) (cost : Nat) (layout : Choice) :=
    if cost ≤ best.1 then (cost, layout) else best
  let raw : Nat × Choice := (8 * n, .raw)
  let mixed := consider raw (width (codes - 1) * n + listed) (.cells near distant)
  let byKey := if codes > 256 then
      consider mixed (width (keys.length - 1) * n + 8 * keys.length) (.cells 0 keys)
    else mixed
  bif rising then
    let first := consider byKey (row * (codes + 1) + listed) (.starts near distant)
    (consider first ((row + 8) * keys.length + row) (.starts 0 keys)).2
  else byKey.2

private def code (base : Int) (split : Nat) (dictionary : List Int) (x : Int) : Nat :=
  let k := offset base x
  if k < split then k else split + dictionary.idxOf x

private def encode (xs : List Int) : Option Layout := do
  guard ((xs.take (limit + 1)).length ≤ limit)
  guard (xs.all fits)
  let first :: rest := xs | return ⟨0, 0, 0, [], true, .uint 8, [0]⟩
  let n := xs.length
  let keys := xs.foldr insertKey []
  let base := keys.headD first
  let distant := keys.filter fun x => decide (far ≤ offset base x)
  let close := (keys.map (offset base)).filter fun k => decide (k < far)
  let near := close.foldl max 0 + 1
  match select n near distant keys (ascendingFrom first rest) with
  | .raw =>
    return ⟨n, base, -1, [], false, .int 64, xs.map fun x => signed (offset base x)⟩
  | .cells split values =>
    let dt := narrow (split + values.length - 1)
    let data := xs.map fun x => Int.ofNat (code base split values x)
    return ⟨n, base, split, values, false, dt, data⟩
  | .starts split values =>
    let count := split + values.length + 1
    guard (count ≤ 512)
    let codes := xs.map (code base split values)
    let data := (List.range count).map fun k =>
      Int.ofNat (codes.filter fun c => decide (c < k)).length
    return ⟨n, base, split, values, true, narrow n, data⟩

/-- A successful packing must preserve its metadata as a record and recover
every row, including duplicates. -/
def pack (xs : List Int) : Option Layout :=
  match encode xs with
  | some p => if parse p.record = some p ∧ decode p = some xs then some p else none
  | none => none

theorem pack_exact {xs : List Int} {p : Layout} (h : pack xs = some p) :
    decode p = some xs := by
  unfold pack at h
  split at h
  · split at h
    · rename_i ok
      cases h
      exact ok.2
    · contradiction
  · contradiction

private def readRecord (v : Value) : Option (List Int) := do
  let p ← parse v
  let xs ← decode p
  guard (encode xs = some p)
  return xs

private def read (v : Value) : Option (List Int) := do
  match v with
  | .record _ => readRecord v
  | _ =>
    let (_, xs) ← readVector limit v
    -- Plain Int64(-1) also passes through the all-ones sentinel in Rust.
    guard (!(xs.contains (-1)))
    return xs

/-- Rust's cells layout removes adjacent repeats only. The starts layout
describes sorted runs, so the same rule works for both. -/
private def changes (previous : Option Int) : List Int → List Int
  | [] => []
  | x :: xs =>
    let tail := changes (some x) xs
    bif previous == some x then tail else x :: tail

private def fallback : Value → Option Int
  | .int x => bif fits x then some x else none
  | .bool b => some (bif b then 1 else 0)
  | _ => none

private def columnAt (parts : List Value) (rows other : Value) : Option Reply := do
  guard ((parts.take 9).length ≤ 8)
  let ids ← ints rows
  let missing ← fallback other
  let chunks ← parts.mapM read
  let xs := chunks.flatten
  let result := ids.map fun i =>
    if i < 0 then missing else xs[i.toNat]?.getD missing
  return .value (integers result)

private def call : String → List Value → Option Reply
  | "urn:ebo:std:columns#packColumn", [v] => do
    let xs ← ints v
    let p ← pack xs
    return .value p.record
  | "urn:ebo:std:columns#readColumn", [v, .int (.ofNat a), .int (.ofNat b)] => do
    let xs ← read v
    guard (a < word ∧ b < word)
    if b < a ∨ b > xs.length then return .fails "range outside the column"
    return .value (integers ((xs.drop a).take (b - a)))
  | "urn:ebo:std:columns#columnValues", [v] => do
    let xs ← read v
    return .value (integers (changes none xs))
  | "urn:ebo:std:columns#columnAt", [.list parts, rows, other] => columnAt parts rows other
  | "urn:ebo:std:columns#equalRange", [v, wanted, lo, hi] => do
    -- Canonical codes preserve signed order. Delegate window bounds, local
    -- ascending checks and singleton broadcasting to the plain-column model.
    let xs ← readRecord v
    return ColumnOps.function "urn:ebo:std:columns#equalRange" [integers xs, wanted, lo, hi]
  | _, _ => none

/-- The shared equalRange name is already registered by ColumnOps. -/
def names : List String :=
  ["urn:ebo:std:columns#packColumn", "urn:ebo:std:columns#readColumn",
   "urn:ebo:std:columns#columnAt", "urn:ebo:std:columns#columnValues"]

def function (iri : String) (args : List Value) : Reply :=
  (call iri args).getD .ask

end Ebo.StoredColumns
