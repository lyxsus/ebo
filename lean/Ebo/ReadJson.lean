import Ebo.Value

/-! The scalar, list and record fragment of program/json.rs. This reader
checks the syntax itself. Unsupported or malformed input is left to the
host, including decimal and exponent tokens with their distinct types. -/

namespace Ebo.ReadJson

private def skipSpace (cs : List Char) : List Char :=
  cs.dropWhile fun c => c == ' ' || c == '\t' || c == '\r' || c == '\n'

private def digit (c : Char) : Bool := decide (48 ≤ c.toNat ∧ c.toNat ≤ 57)

private def hexDigit (c : Char) : Option Nat := do
  let n := c.toNat
  if digit c then return n - 48
  if 65 ≤ n ∧ n ≤ 70 then return n - 55
  if 97 ≤ n ∧ n ≤ 102 then return n - 87
  none

private def hexUnit : List Char → Option (Nat × List Char)
  | a :: b :: c :: d :: rest => do
    let x ← hexDigit a
    let y ← hexDigit b
    let z ← hexDigit c
    let t ← hexDigit d
    return (((x * 16 + y) * 16 + z) * 16 + t, rest)
  | _ => none

/-- A UTF-16 surrogate must occur as one half of a valid escaped pair. -/
private def unicodeEscape (cs : List Char) : Option (Char × List Char) := do
  let (hi, rest) ← hexUnit cs
  if hi < 0xD800 ∨ 0xDFFF < hi then return (Char.ofNat hi, rest)
  guard (hi < 0xDC00)
  let '\\' :: 'u' :: tail := rest | none
  let (lo, after) ← hexUnit tail
  guard (0xDC00 ≤ lo ∧ lo ≤ 0xDFFF)
  let code := 0x10000 + (hi - 0xD800) * 1024 + (lo - 0xDC00)
  return (Char.ofNat code, after)

private def escaped : List Char → Option (Char × List Char)
  | '"' :: cs => some ('"', cs)
  | '\\' :: cs => some ('\\', cs)
  | '/' :: cs => some ('/', cs)
  | 'b' :: cs => some (Char.ofNat 8, cs)
  | 'f' :: cs => some (Char.ofNat 12, cs)
  | 'n' :: cs => some ('\n', cs)
  | 'r' :: cs => some ('\r', cs)
  | 't' :: cs => some ('\t', cs)
  | 'u' :: cs => unicodeEscape cs
  | _ => none

/-- One unit per decoded scalar, plus one for the closing quote. -/
private def quoted : Nat → List Char → List Char → Option (String × List Char)
  | 0, _, _ | _, [], _ => none
  | _fuel + 1, '"' :: rest, rev => some (String.mk rev.reverse, rest)
  | fuel + 1, '\\' :: rest, rev => do
    let (c, after) ← escaped rest
    quoted fuel after (c :: rev)
  | fuel + 1, c :: rest, rev => do
    guard (32 ≤ c.toNat)
    quoted fuel rest (c :: rev)

private def integer (cs : List Char) : Option (Int × List Char) := do
  let (negative, body) := match cs with
    | '-' :: rest => (true, rest)
    | _ => (false, cs)
  let digits := body.takeWhile digit
  let first :: tail := digits | none
  guard (first != '0' || tail.isEmpty)
  guard (digits.length ≤ 19)
  let magnitude := digits.foldl (fun n c => n * 10 + (c.toNat - 48)) 0
  let n := if negative then -(Int.ofNat magnitude) else Int.ofNat magnitude
  guard (-9223372036854775808 ≤ n ∧ n ≤ 9223372036854775807)
  return (n, body.drop digits.length)

/-- A parser passes the unused global node budget and unconsumed characters
to its caller. Keys belong to their object and are bounded separately. -/
private abbrev Reader (α : Type) := Nat → List Char → Option (α × Nat × List Char)

/-- Read a nonempty sequence. A comma always requires another item. The
structural fuel bounds the number of siblings while each item also charges
the shared node budget for its entire subtree. -/
private def nonempty {α : Type} (item : Reader α) (close : Char) :
    Nat → Nat → List Char → Option (List α × Nat × List Char)
  | 0, _, _ => none
  | fuel + 1, budget, cs => do
    let (x, left, rest) ← item budget (skipSpace cs)
    let sep :: after := skipSpace rest | none
    if sep == close then return ([x], left, after)
    guard (sep = ',')
    let (xs, remaining, tail) ← nonempty item close fuel left after
    return (x :: xs, remaining, tail)

private def sequenceOf {α : Type} (item : Reader α) (close : Char) : Reader (List α) :=
  fun budget cs => match skipSpace cs with
    | [] => none
    | c :: rest => if c == close then some ([], budget, rest)
      else nonempty item close budget budget (c :: rest)

private def memberOf (child : Reader Value) : Reader (String × Value) :=
  fun budget cs => do
    let '"' :: rest := cs | none
    let (key, after) ← quoted 513 rest []
    let ':' :: body := skipSpace after | none
    let (value, left, tail) ← child budget body
    return ((key, value), left, tail)

/-- Runtime record names are sorted. Reject repeated decoded keys even
when their source spellings differ. -/
private def addField (pair : String × Value) :
    List (String × Value) → Option (List (String × Value))
  | [] => some [pair]
  | head :: rest => do
    guard (pair.1 ≠ head.1)
    if pair.1 < head.1 then return pair :: head :: rest
    return head :: (← addField pair rest)

private def valueAt : Nat → Reader Value
  | 0 => fun _ _ => none
  | depth + 1 => fun budget cs => do
    let .succ left := budget | none
    let child : Reader Value := fun n tail => valueAt depth n tail
    match skipSpace cs with
    | 'n' :: 'u' :: 'l' :: 'l' :: rest => return (.std "urn:ebo:json:null", left, rest)
    | 't' :: 'r' :: 'u' :: 'e' :: rest => return (.bool true, left, rest)
    | 'f' :: 'a' :: 'l' :: 's' :: 'e' :: rest => return (.bool false, left, rest)
    | '"' :: rest =>
      let (s, tail) ← quoted 513 rest []
      return (.str s, left, tail)
    | '[' :: rest =>
      let (items, remaining, tail) ← sequenceOf child ']' left rest
      return (.list items, remaining, tail)
    | '{' :: rest =>
      let (pairs, remaining, tail) ← sequenceOf (memberOf child) '}' left rest
      let fields ← pairs.foldlM (fun acc pair => addField pair acc) []
      return (.record fields, remaining, tail)
    | input =>
      let (n, tail) ← integer input
      return (.int n, left, tail)

private def document (s : String) : Option Value := do
  guard (s.utf8ByteSize ≤ 2048)
  let (v, _, rest) ← valueAt 16 128 s.data
  guard (skipSpace rest).isEmpty
  return v

def parse (s : String) : Reply :=
  match document s with
  | some value => .value value
  | none => .ask

end Ebo.ReadJson
