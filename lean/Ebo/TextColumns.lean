/-
Small text columns from ebo-runtime/src/program/{texts,columns,packed}.rs.
Only ASCII, fewer than 16 rows per packed store, and bounded heap and index.
With these bounds no prefix can meet SHARED and each posting gap fits one byte.
Records supplied by other expressions must reproduce all their named tensors.
-/
import Ebo.Packed
import Ebo.Order

namespace Ebo.TextColumns

def mark : String := String.mk [Char.ofNat 1]

def ints : Value → Option (List Int)
  | .tensor ⟨.int 64, [n], .whole xs⟩ => do
    guard (n ≤ 64 ∧ (xs.take (n + 1)).length = n)
    guard (xs.all (Tensor.Dtype.int 64).holds)
    return xs
  | _ => none

def ids (xs : List Int) : Value :=
  .tensor ⟨.int 64, [xs.length], .whole xs⟩

def get (xs : List String) (i : Int) : Option String :=
  if i < 0 then none else xs[i.toNat]?

private def ascii (s : String) : Bool :=
  decide (s.utf8ByteSize ≤ 128) && s.toList.all (fun c => decide (c.toNat < 128))

private def bytes (s : String) : List Nat := s.toList.map Char.toNat

private def small (xs : List String) : Bool :=
  decide ((xs.take 16).length ≤ 15) && xs.all ascii &&
    decide ((xs.map String.utf8ByteSize).sum ≤ 256)

private def parts (s : String) : Option (String × String) :=
  match s.splitOn mark with
  | kind :: next :: rest => some (kind, String.intercalate mark (next :: rest))
  | _ => none

private def tagged (s : String) : String × String :=
  match (s.splitOn mark).reverse with
  | tag :: next :: rest => (String.intercalate mark (next :: rest).reverse, tag)
  | _ => (s, "")

/-- Text content and optional language tag for string literals. -/
def literal (key : String) : Option (String × String) :=
  match parts key with
  | some ("S", s) => some (s, "")
  | some ("L", s) => some (tagged s)
  | _ => none

/-- Sort on the visible text, breaking ties by language or datatype. -/
def readable (key : String) : String × String :=
  match parts key with
  | none => (key, "")
  | some ("L", s) => tagged s
  | some ("T", s) => match parts s with
    | some (dt, value) => (value, dt)
    | none => (s, "")
  | some (_, s) => (s, "")

private abbrev Fields := List (String × Tensor)

private def unsigned (width : Nat) (xs : List Nat) : Tensor :=
  ⟨.uint width, [xs.length], .whole (xs.map Int.ofNat)⟩

/-- These keys have at most three bytes. Short.pack uses whole bytes. -/
private def short (xs : List Nat) : Tensor :=
  let high := xs.foldl max 0
  unsigned (if high < 256 then 8 else if high < 65536 then 16 else 32) xs

private def offsets (at_ : Nat) : List (List Nat) → List Nat
  | [] => [at_]
  | block :: rest => at_ :: offsets (at_ + block.length) rest

private def body (xs : List String) : Fields :=
  let entries := xs.map fun s => 0 :: 0 :: bytes s
  [("heap", unsigned 8 entries.flatten), ("prefixes", unsigned 8 [0, 0, 0, 0]),
   ("starts", short (offsets 0 entries))]

private def record (fields : Fields) : Value :=
  let ordered := sortBy (fun a b => decide (a.1 ≤ b.1)) fields
  .record (ordered.map fun f => (f.1, .tensor f.2))

def pack (xs : List String) : Option Value :=
  bif small xs then some (record (body xs)) else none

private def increasing : List String → Bool
  | a :: b :: rest => decide (a < b) && increasing (b :: rest)
  | _ => true

/-- Ties retain their original row order. A store already strictly ascending
does not carry order and place columns. -/
private def permutation (xs : List String) : List Nat :=
  let sorted := sortBy (fun a b =>
    bif a.1 == b.1 then decide (a.2 ≤ b.2) else decide (a.1 < b.1)) xs.zipIdx
  sorted.map (·.2)

private def grams : List Nat → List Nat
  | a :: b :: c :: rest => (a * 65536 + b * 256 + c) :: grams (b :: c :: rest)
  | _ => []

private def gaps (last : Nat) : List Nat → List Nat
  | [] => []
  | i :: rest => (i - last) :: gaps i rest

private def indexFields (xs : List String) : Fields :=
  let extra : Fields := bif increasing xs then [] else
    let order := permutation xs
    [("order", unsigned 8 order), ("place", short ((List.range xs.length).map order.idxOf))]
  let windows := xs.map fun x => match literal x with
    | none => []
    | some (s, _) => grams (bytes s)
  let keys := sortBy (fun a b => decide (a ≤ b)) windows.flatten.eraseDups
  let postings := keys.map fun key =>
    let rows := windows.zipIdx.filter fun r => r.1.contains key
    gaps 0 (rows.map (·.2))
  extra ++ [("grams", short keys), ("ends", short (offsets 0 postings)),
            ("postings", unsigned 8 postings.flatten)]

private def indexed (xs : List String) : Option Value := do
  guard (small xs)
  return record (body xs ++ indexFields xs)

/-! ## Reconstruct a bounded store, then check its complete encoding. -/

private structure Store where
  rows : List String
  indexed : Bool
  order : List Nat

private def rowText (heap : List Int) (bounds : Int × Int) : Option String := do
  let (a, b) := bounds
  guard (0 ≤ a ∧ a + 2 ≤ b ∧ b.toNat ≤ heap.length ∧ b - a ≤ 130)
  let lo :: hi :: rest := (heap.drop a.toNat).take (b - a).toNat | none
  guard (lo = 0 ∧ hi = 0)
  guard (rest.all fun i => decide (0 ≤ i ∧ i < 128))
  return String.mk (rest.map fun i => Char.ofNat i.toNat)

private def agrees (supplied : List (String × Value)) (expected : Fields) : Bool :=
  supplied.length == expected.length && expected.all fun (name, t) =>
    match supplied.lookup name with
    | some (.tensor u) => u == t
    | _ => false

private def readStore : Value → Option Store
  | .record fs => do
    guard ((fs.take 9).length ≤ 8)
    let .tensor ⟨.uint 8, [_], .whole heap⟩ ← fs.lookup "heap" | none
    let .tensor ⟨_, [_], .whole starts⟩ ← fs.lookup "starts" | none
    guard ((heap.take 287).length ≤ 286 ∧ (starts.take 17).length ≤ 16)
    let xs ← (starts.zip (starts.drop 1)).mapM (rowText heap)
    guard (small xs)
    let hasIndex := (fs.lookup "grams").isSome
    let expected := body xs ++ (bif hasIndex then indexFields xs else [])
    guard (agrees fs expected)
    let order := bif hasIndex then permutation xs else List.range xs.length
    return ⟨xs, hasIndex, order⟩
  | _ => none

private def readStores : Value → Option (List Store)
  | .list stores => do
    guard ((stores.take 9).length ≤ 8)
    stores.mapM readStore
  | _ => none

/-- Physical order across the stores. Indexed records have been checked
against the corresponding literals, including every posting and offset. -/
def texts (stores : Value) : Option (List String) := do
  let ss ← readStores stores
  return ss.flatMap (·.rows)

/-! ## Reading and ranking -/

/-- Follow Store.find's midpoints even in an unindexed, unsorted store.
Selecting the first equal row by a linear scan would change duplicate results. -/
private def searchRow (s : Store) (wanted : String) : Nat → Nat → Nat → Option Nat
  | 0, _, _ => none
  | fuel + 1, lo, hi => do
    guard (lo < hi)
    let mid := lo + (hi - lo) / 2
    let row ← s.order[mid]?
    let key ← s.rows[row]?
    if key < wanted then searchRow s wanted fuel (mid + 1) hi
    else if wanted < key then searchRow s wanted fuel lo mid
    else return row

private def findRow (wanted : String) (base : Nat) : List Store → Int
  | [] => -1
  | s :: rest =>
    match searchRow s wanted s.rows.length 0 s.rows.length with
    | some i => Int.ofNat (base + i)
    | none => findRow wanted (base + s.rows.length) rest

private structure Located where
  key : String
  store : Nat
  indexed : Bool
  place : Nat

private def locations (ss : List Store) : List Located :=
  ss.zipIdx.flatMap fun (s, k) =>
    s.rows.zipIdx.map fun (key, i) => ⟨key, k, s.indexed, s.order.idxOf i⟩

private def keyLE (a b : String × String) : Bool :=
  bif a.1 == b.1 then decide (a.2 ≤ b.2) else decide (a.1 < b.1)

private def ranks (ss : List Store) (rows : List Int) : Option (List Int) := do
  let allRows := locations ss
  let vals := rows.map fun i => if i < 0 then none else allRows[i.toNat]?
  let present := vals.filterMap id
  let first :: _ := present | return List.replicate rows.length (-1)
  -- Rust tests the first byte to select its fast path. Empty strings
  -- have no kind, so stay outside this subset.
  guard (present.all fun r => !r.key.isEmpty)
  let kind := first.key.toList.head?
  if first.indexed && kind != some 'T' &&
      present.all (fun r => r.store == first.store && r.key.toList.head? == kind) then
    return vals.map fun r => (r.map fun x => Int.ofNat x.place).getD (-1)
  -- An absent row contributes the empty key to the ordering, but gets -1.
  let keys := vals.map fun r => (r.map fun x => readable x.key).getD ("", "")
  let ordered := sortBy keyLE keys.eraseDups
  return vals.map fun
    | none => -1
    | some r => Int.ofNat (ordered.idxOf (readable r.key))

private def strings (vs : List Value) : Option (List String) := do
  guard ((vs.take 65).length ≤ 64)
  vs.mapM fun
    | .str s => bif ascii s then some s else none
    | _ => none

def names : List String :=
  ["urn:ebo:std:columns#packTexts", "urn:ebo:std:columns#textIndex",
   "urn:ebo:std:columns#textsAt", "urn:ebo:std:columns#findText",
   "urn:ebo:std:columns#rankTexts"]

private def applyText : String → List Value → Option Value
  | "urn:ebo:std:columns#packTexts", [.list vs] => do
    pack (← strings vs)
  | "urn:ebo:std:columns#textIndex", [stores] => do
    indexed (← texts stores)
  | "urn:ebo:std:columns#textsAt", [stores, rows] => do
    let xs ← texts stores
    let positions ← ints rows
    return .list (positions.map fun i => .str ((get xs i).getD ""))
  | "urn:ebo:std:columns#findText", [stores, .list vs] => do
    let ss ← readStores stores
    let wanted ← strings vs
    return ids (wanted.map fun s => findRow s 0 ss)
  | "urn:ebo:std:columns#rankTexts", [stores, rows] => do
    let ss ← readStores stores
    let positions ← ints rows
    return ids (← ranks ss positions)
  | _, _ => none

def function (iri : String) (args : List Value) : Reply :=
  match applyText iri args with
  | some v => .value v
  | none => .ask

end Ebo.TextColumns
