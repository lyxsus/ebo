/-
Bounded portable scalar operations. Decoding checks the unique canonical
encoding, including surrogate exclusion and the shortest admissible form.
-/
import Ebo.Dense
import Ebo.Lexical

namespace Ebo.Portable

def fileName (path : String) : String :=
  String.mk (((path.data.reverse.dropWhile (· == '/')).takeWhile (· != '/')).reverse)

def extensionOf (path : String) : String :=
  let name := (fileName path).data.reverse
  let ext := name.takeWhile (· != '.')
  if ext.length + 1 < name.length then String.mk ext.reverse else ""

private def continuation (n : Nat) : Nat := 128 + n % 64

def utf8Char (c : Char) : List Nat :=
  let n := c.toNat
  if n < 128 then [n]
  else if n < 2048 then [192 + n / 64, continuation n]
  else if n < 65536 then [224 + n / 4096, continuation (n / 64), continuation n]
  else [240 + n / 262144, continuation (n / 4096), continuation (n / 64), continuation n]

def encode (s : String) := s.data.flatMap utf8Char

private def decodeChars : List Nat → Option (List Char)
  | [] => some []
  | x :: xs => do
    if x < 128 then return Char.ofNat x :: (← decodeChars xs)
    guard (194 ≤ x ∧ x ≤ 244)
    match xs with
    | [] => none
    | y :: ys =>
      let two := (x % 32) * 64 + y % 64
      if x < 224 then return Char.ofNat two :: (← decodeChars ys)
      match ys with
      | [] => none
      | z :: zs =>
        let three := (two % 1024) * 64 + z % 64
        if x < 240 then return Char.ofNat three :: (← decodeChars zs)
        match zs with
        | [] => none
        | w :: ws =>
          let four := (three % 32768) * 64 + w % 64
          return Char.ofNat four :: (← decodeChars ws)

def decode (bs : List Nat) : Option String := do
  let cs ← decodeChars bs
  let text := String.mk cs
  if encode text = bs then some text else none

theorem decode_exact {bs : List Nat} {s : String} (ok : decode bs = some s) :
    encode s = bs := by
  cases h : decodeChars bs with
  | none => simp [decode, h] at ok
  | some cs =>
    by_cases same : encode (String.mk cs) = bs
    · have eq : String.mk cs = s := by simpa [decode, h, same] using ok
      exact eq ▸ same
    · simp [decode, h, same] at ok

/-- Rust reads the selected precision before widening to a Float64 value.
An overflowing decimal has no finite result. -/
def parseFloat (s : String) (bits : Int) : Reply :=
  if (bits ≠ 32 ∧ bits ≠ 64) ∨ s.length > 128 then .ask
  else if !Rdf.Lexical.typed s (Rdf.xsd "double") then .value (.list [])
  else
    let (neg, body) := match s.data with
      | '-' :: cs => (true, cs)
      | '+' :: cs => (false, cs)
      | cs => (false, cs)
    match Dense.decimal (String.mk body) with
    | none => .ask
    | some (n, d) =>
      let format := if bits = 32 then Float.binary32 else Float.binary64
      match Float.round format neg n.natAbs d 0 with
      | none => .value (.list [])
      | some x => match x.to Float.binary64 with
        | some y => .value (.list [.float .float64 y])
        | none => .ask

def names : List String := ["urn:ebo:std:path#fileName", "urn:ebo:std:path#extension",
  "urn:ebo:std:encoding#toUtf8", "urn:ebo:std:encoding#fromUtf8", "urn:ebo:std:text#parseFloat"]

def function (iri : String) (args : List Value) : Reply := match iri, args with
  | "urn:ebo:std:path#fileName", [.str path] => .value (.str (fileName path))
  | "urn:ebo:std:path#extension", [.str path] => .value (.str (extensionOf path))
  | "urn:ebo:std:encoding#toUtf8", [.str s] =>
    if s.length > 512 then .ask else
    let bs := encode s
    if bs.length > 512 then .ask else .value (.bytes bs)
  | "urn:ebo:std:encoding#fromUtf8", [.bytes bs] =>
    if bs.length > 512 then .ask else match decode bs with
      | none => .fails "invalid UTF-8"
      | some s => .value (.str s)
  | "urn:ebo:std:text#parseFloat", [.str s, .int bits] => parseFloat s bits
  | _, _ => .ask

end Ebo.Portable
