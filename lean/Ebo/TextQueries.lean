/-
Observations on bounded, canonical text stores. A search returns ascending
physical row numbers. The index is checked on reading the store.
-/
import Ebo.TextColumns

namespace Ebo.TextQueries
open TextColumns

private def padded (width n : Nat) : String :=
  let text := toString n
  String.mk (List.replicate (width - text.length) '0') ++ text

/-- Civil date from a signed day count relative to 1970-01-01.
The cycle begins in March, after the variable-length month. -/
def date (days : Int) : Option String := do
  guard (-719162 ≤ days ∧ days < 2932897)
  let z := (days + 719468).toNat
  let era := z / 146097
  let part := z % 146097
  let y := (part - part / 1460 + part / 36524 - part / 146096) / 365
  let within := part - (365 * y + y / 4 - y / 100)
  let marched := (5 * within + 2) / 153
  let month := if marched < 10 then marched + 3 else marched - 9
  let year := y + era * 400 + (if month < 3 then 1 else 0)
  let day := within - (153 * marched + 2) / 5 + 1
  return padded 4 year ++ "-" ++ padded 2 month ++ "-" ++ padded 2 day

def moment (ms : Int) : Option String := do
  let day ← date (ms / 86400000)
  let time := (ms % 86400000).toNat
  let sec := time / 1000
  let rem := time % 1000
  let frac := if rem = 0 then "" else
    "." ++ String.mk (((padded 3 rem).data.reverse.dropWhile (· == '0')).reverse)
  return day ++ "T" ++ padded 2 (sec / 3600) ++ ":" ++ padded 2 (sec / 60 % 60) ++
    ":" ++ padded 2 (sec % 60) ++ frac ++ "Z"

def termText (kind n : Int) : Option String := do
  let (datatype, s) ← match kind with
    | 0 => some ("integer", toString n)
    | 1 => some ("boolean", if n = 0 then "false" else "true")
    | 2 => (date n).map fun d => ("date", d)
    | 3 => (moment n).map fun d => ("dateTime", d)
    | _ => none
  return "T" ++ mark ++ Rdf.xsd datatype ++ mark ++ s

private def values (kinds numbers : Value) : Option Reply := do
  let ks ← ints kinds
  let ns ← ints numbers
  if ks.length ≠ ns.length then return .fails "columns differ in length"
  let some xs := (ks.zip ns).mapM (fun (k, n) => termText k n)
    | return .fails "no literal for value"
  return .value (← pack xs)

private def hasPart (p : List Char) : List Char → Bool
  | [] => p.isEmpty
  | c :: cs => p.isPrefixOf (c :: cs) || hasPart p cs

private def flag (b : Bool) : Int := bif b then 1 else 0

private def operand (key : String) (anyTerm : Bool) : Option String :=
  match literal key with
  | some (s, _) => some s
  | none =>
    if !anyTerm then none
    else match key.splitOn mark with
      | "I" :: x :: xs => some (String.intercalate mark (x :: xs))
      | "T" :: _ :: x :: xs => some (String.intercalate mark (x :: xs))
      | _ => none

/-- String literals and language-tagged literals use their lexical text.
STR also admits IRIs and typed literals. Invalid positions return -1. -/
def query (mode pattern : String) : Option (String → Int) := do
  let anyTerm := mode.startsWith "str:"
  let m := bif anyTerm then String.mk (mode.data.drop 4) else mode
  let lower := m.startsWith "lower:"
  let upper := m.startsWith "upper:"
  let test := bif lower || upper then String.mk (m.data.drop 6) else m
  guard (["contains", "starts", "ends", "equals", "length", "language"].contains test)
  guard (pattern.length ≤ 128)
  return fun key =>
    if test = "language" then
      match literal key with
      | some (_, tag) => flag ((tag.splitOn "--").head? == some pattern)
      | none => if key.startsWith "T" then flag (pattern == "") else -1
    else match operand key anyTerm with
      | none => -1
      | some s =>
        let text := bif lower then s.toLower else bif upper then s.toUpper else s
        match test with
        | "length" => Int.ofNat text.length
        | "equals" =>
          let tag := ((literal key).map Prod.snd).getD ""
          flag (tag == "" && text == pattern)
        | "starts" => flag (pattern.data.isPrefixOf text.data)
        | "ends" => flag (pattern.data.reverse.isPrefixOf text.data.reverse)
        | _ => flag (hasPart pattern.data text.data)

private def matchingRows (stores rows : Value) (mode pattern : String) : Option Reply := do
  let xs ← texts stores
  let positions ← ints rows
  let test ← query mode pattern
  let cells := positions.map fun i => ((TextColumns.get xs i).map test).getD (-1)
  return .value (ids cells)

private def search (stores : Value) (mode pattern : String) : Option Reply := do
  guard (["contains", "starts", "ends"].contains mode)
  let xs ← texts stores
  let test ← query mode pattern
  let hits := xs.zipIdx.filterMap fun (key, row) =>
    if test key = 1 then some (Int.ofNat row) else none
  return .value (ids hits)

def names := ["urn:ebo:std:columns#matchTexts", "urn:ebo:std:columns#searchTexts",
  "urn:ebo:std:columns#valueTexts"]

def function (iri : String) (args : List Value) : Reply := match iri, args with
  | "urn:ebo:std:columns#matchTexts", [stores, rows, .str mode, .str pattern] =>
    (matchingRows stores rows mode pattern).getD .ask
  | "urn:ebo:std:columns#searchTexts", [stores, .str mode, .str pattern] =>
    (search stores mode pattern).getD .ask
  | "urn:ebo:std:columns#valueTexts", [ks, ns] => (values ks ns).getD .ask
  | _, _ => .ask

end Ebo.TextQueries
