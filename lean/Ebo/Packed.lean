/-
Bounded byte strings and packed integer tensor storage. The textual encodings
are independent of the little-endian order of fields in the tensor buffer.
-/
import Ebo.Routes

namespace Ebo.Packed

private def hexDigits := "0123456789abcdef".toList
private def alphabet := "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/".toList

def hex (bs : List Nat) : String :=
  String.mk <| bs.flatMap fun b =>
    [hexDigits[b / 16]?.getD '?', hexDigits[b % 16]?.getD '?']

private def nibble (c : Char) : Option Nat := do
  let n := c.toNat
  if 48 ≤ n ∧ n ≤ 57 then return n - 48
  if 65 ≤ n ∧ n ≤ 70 then return n - 55
  if 97 ≤ n ∧ n ≤ 102 then return n - 87
  none

private def pairs : List Char → Option (List Nat)
  | [] => some []
  | a :: b :: tail => do
    let x ← nibble a
    let y ← nibble b
    return (16 * x + y) :: (← pairs tail)
  | [_] => none

def fromHex (s : String) : Option (List Nat) := do
  guard (s.utf8ByteSize ≤ 1024)
  pairs s.toList

private def digit (n : Nat) : Char := alphabet[n % 64]?.getD '?'

private def encode : List Nat → List Char
  | [] => []
  | [a] => [digit (a / 4), digit (a * 16), '=', '=']
  | [a, b] => [digit (a / 4), digit (a * 16 + b / 16), digit (b * 4), '=']
  | a :: b :: c :: tail =>
    digit (a / 4) :: digit (a * 16 + b / 16) :: digit (b * 4 + c / 64) ::
      digit c :: encode tail

def base64 (bs : List Nat) : String := String.mk (encode bs)

private def decode : List Char → Option (List Nat)
  | [] => some []
  | a :: b :: c :: d :: tail => do
    let x := alphabet.idxOf a
    let y := alphabet.idxOf b
    guard (x < 64 ∧ y < 64)
    let first := 4 * x + y / 16
    if c == '=' then
      guard (tail.isEmpty && d == '=' && y % 16 == 0)
      return [first]
    let z := alphabet.idxOf c
    guard (z < 64)
    let second := y % 16 * 16 + z / 4
    if d == '=' then
      guard (tail.isEmpty && z % 4 == 0)
      return [first, second]
    let w := alphabet.idxOf d
    guard (w < 64)
    return first :: second :: (z % 4 * 64 + w) :: (← decode tail)
  | _ => none

def fromBase64 (s : String) : Option (List Nat) := do
  guard (s.utf8ByteSize ≤ 684)
  let bs ← decode s.toList
  guard (bs.length ≤ 512 ∧ base64 bs = s)
  return bs

/-- Escaped and continued strings require the language's JSON string reader. -/
def literal (s : String) : Option (List Nat) :=
  match s.splitOn "\"" with
  | ["hex", body, ""] => fromHex body
  | ["base64", body, ""] => fromBase64 body
  | _ => none

def bits : Tensor.Dtype → Nat
  | .int n | .uint n => n
  | .float .float32 => 32
  | .float .float64 => 64

private def signed : Tensor.Dtype → Bool
  | .int _ => true
  | _ => false

def size (dtype : Tensor.Dtype) (shape : Tensor.Shape) : Nat :=
  (bits dtype * Tensor.size shape + 7) / 8

private def small (shape : Tensor.Shape) : Bool :=
  decide (shape.length ≤ 32 ∧ Tensor.size (shape.map (max 1)) ≤ 4096)

private def word (base : Nat) (xs : List Nat) : Nat :=
  xs.foldr (fun x acc => x + base * acc) 0

/-- The minimum byte sequence for these cells. A partial last byte has
zeroes in the unused high positions. An index selects a complete field even
when it crosses a byte boundary. -/
def unpack (t : Tensor.Dtype) (shape : Tensor.Shape) (bs : List Nat) : Option Tensor := do
  guard (small shape && bs.all (fun b => decide (b < 256)))
  guard (bs.length ≤ 512 ∧ bs.length = size t shape)
  let n := Tensor.size shape
  let width := bits t
  guard (0 < width ∧ width ≤ 64)
  let raw := word 256 bs
  guard (raw < 2 ^ (width * n))
  let base : Nat := 2 ^ width
  let cells := (List.range n).map fun i =>
    let v := raw / 2 ^ (width * i) % base
    if signed t && decide (2 * v ≥ base) then (v : Int) - base else (v : Int)
  guard (cells.all t.holds)
  return ⟨t, shape, .whole cells⟩

def ofBytes (t : Tensor.Dtype) (shape : Tensor.Shape) (bs : List Nat) : Reply :=
  match t with
  | .float _ => .ask
  | _ => match unpack t shape bs with
    | some result => .value (.tensor result)
    | none => .ask

private def packed (t : Tensor) : Option (List Nat) := do
  let .whole cells := t.cells | none
  guard (0 < bits t.dtype ∧ bits t.dtype ≤ 64)
  guard (small t.shape && cells.all t.dtype.holds)
  let n := size t.dtype t.shape
  guard (n ≤ 512 ∧ cells.length = Tensor.size t.shape)
  let base : Nat := 2 ^ bits t.dtype
  let raw := word base (cells.map fun x => (x % (base : Int)).toNat)
  let bs := (List.range n).map fun i => raw / 256 ^ i % 256
  return bs

def pack (t : Tensor) : Option (List Nat) :=
  match packed t with
  | some bs => if unpack t.dtype t.shape bs = some t then some bs else none
  | none => none

theorem pack_exact {t : Tensor} {bs : List Nat} (h : pack t = some bs) :
    unpack t.dtype t.shape bs = some t := by
  unfold pack at h
  split at h
  · split at h
    · rename_i same
      cases h
      exact same
    · contradiction
  · contradiction

def asBytes (data : Option (List Nat)) : Reply :=
  match data with
  | some bytes => .value (.bytes bytes)
  | none => .ask

private def route : Value → Option (List Value)
  | .list xs => if xs.length ≤ 4096 then some xs else none
  | .tensor ⟨_, [n], .whole xs⟩ =>
    if n ≤ 4096 ∧ n = xs.length then some (xs.map Value.int) else none
  | _ => none

def gather (v key : Value) (axis : Nat) : Reply :=
  match route key with
  | none => .ask
  | some ids => match v with
    | .list items => if axis = 0 then Dense.choose items ids else .ask
    | .tensor t => Dense.gather t ids axis
    | .bytes bs =>
      if axis ≠ 0 then .ask else
      match Dense.positions ids with
      | .inr ns => asBytes (ns.mapM (fun n => bs[n]?))
      | .inl r => r
    | _ => .ask

/-- A vector of whole cells and the corresponding list give the same route.
Both obey the local route bound. -/
theorem gather_vector (v : Value) (dt : Tensor.Dtype) (xs : List Int) (axis : Nat) :
    gather v (.tensor ⟨dt, [xs.length], .whole xs⟩) axis =
      gather v (.list (xs.map Value.int)) axis := by
  simp [gather, route]

theorem gather_tensor_rows (t : Tensor) (keys : List Value) (bound : keys.length ≤ 4096) :
    gather (.tensor t) (.list keys) 0 = Dense.gather t keys 0 := by
  simp [gather, route, bound]

theorem gather_list_answer {xs keys : List Value} {v : Value}
    (answer : gather (.list xs) (.list keys) 0 = .value v) :
    Dense.choose xs keys = .value v := by
  by_cases bound : keys.length ≤ 4096
  · simpa [gather, route, bound] using answer
  · simp [gather, route, bound] at answer

def slice (t : Tensor) (axis lo hi : Nat) : Reply :=
  match t.shape[axis]? with
  | none => .fails "slice axis out of bounds"
  | some n =>
    if hi > n ∨ lo > hi then .fails "tensor slice out of bounds"
    else if hi - lo > 4096 then .ask
    else if lo = hi then
      .value (.tensor ⟨t.dtype, t.shape.set axis 0, Dense.Cells.map (fun _ => []) t.cells⟩)
    else Dense.gather t ((List.range (hi - lo)).map fun i : Nat => .int (Int.ofNat (lo + i))) axis

/-- Concatenation is along the first axis. Work on cells so that a partial
byte of a packed input never contributes a padding field. -/
def appendTensor (x y : Tensor) : Option Tensor := do
  let a :: rest := x.shape | none
  let b :: tail := y.shape | none
  guard (x.dtype = y.dtype ∧ rest = tail)
  let s := (a + b) :: rest
  guard (Dense.validStrides s && decide (Tensor.size s ≤ 4096))
  match x.cells, y.cells with
  | .whole xs, .whole ys => return ⟨x.dtype, s, .whole (xs ++ ys)⟩
  | .real p xs, .real q ys =>
    guard (p = q)
    return ⟨x.dtype, s, .real p (xs ++ ys)⟩
  | _, _ => none

def concatTensors (t : Tensor) (others : List Value) : Reply :=
  if t.shape.isEmpty then .fails "cannot concatenate scalars"
  else if others.length > 64 then .ask
  else match others.foldlM (fun x y => match y with
    | .tensor u => appendTensor x u
    | _ => none) t with
    | some u => .value (.tensor u)
    | none => .ask

def concatBytes (first : List Nat) (others : List Value) : Reply :=
  if others.length > 64 then .ask else
  asBytes (others.foldlM (fun xs v => match v with
    | .bytes ys => if xs.length + ys.length ≤ 512 then some (xs ++ ys) else none
    | _ => none) first)

def names := ["urn:ebo:std:discovery#discoverGather",
  "urn:ebo:std:binary#fromBase64", "urn:ebo:std:binary#fromHex",
  "urn:ebo:std:binary#toBase64", "urn:ebo:std:binary#toHex", "urn:ebo:std:binary#byteLength",
  "urn:ebo:std:binary#tensorBytes", "urn:ebo:std:tensor#dtype", "urn:ebo:std:tensor#slice"]

def function (iri : String) (args : List Value) : Reply := match iri, args with
  | "urn:ebo:std:discovery#discoverGather", [bank, actions] => Routes.discover bank actions
  | "urn:ebo:std:binary#fromBase64", [.str s] => asBytes (fromBase64 s)
  | "urn:ebo:std:binary#fromHex", [.str s] => asBytes (fromHex s)
  | "urn:ebo:std:binary#toBase64", [.bytes bs] => .value (.str (base64 bs))
  | "urn:ebo:std:binary#toHex", [.bytes bs] => .value (.str (hex bs))
  | "urn:ebo:std:binary#byteLength", [.bytes bs] => .value (.int bs.length)
  | "urn:ebo:std:binary#byteLength", [.tensor t] => .value (.int (size t.dtype t.shape))
  | "urn:ebo:std:binary#tensorBytes", [.tensor t] => asBytes (pack t)
  | "urn:ebo:std:tensor#dtype", [.tensor t] => .value (.str t.dtype.name)
  | "urn:ebo:std:tensor#toList", [.bytes bs] => .value (.list (bs.map fun b : Nat => .int (Int.ofNat b)))
  | "urn:ebo:std:tensor#slice", [.bytes bs, .int (.ofNat a), .int (.ofNat b)] =>
    if a ≤ b ∧ b ≤ bs.length then .value (.bytes ((bs.drop a).take (b - a)))
    else .fails "byte slice out of bounds"
  | "urn:ebo:std:tensor#slice", [.tensor t, .int (.ofNat a), .int (.ofNat b)] =>
    slice t 0 a b
  | "urn:ebo:std:tensor#slice", [.tensor t, .int (.ofNat i), .int (.ofNat a), .int (.ofNat b)] =>
    slice t i a b
  | "urn:ebo:std:tensor#gather", [v, route] => gather v route 0
  | "urn:ebo:std:tensor#gather", [v, route, .int (.ofNat axis)] => gather v route axis
  | "urn:ebo:std:tensor#tensor", [.str name, .list dims, .bytes bs] =>
    match Tensor.named name.toList, Dense.positions dims with
    | some t, .inr shape => ofBytes t shape bs
    | _, _ => .ask
  | _, _ => .ask

end Ebo.Packed
