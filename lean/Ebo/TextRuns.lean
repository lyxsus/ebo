/-
A bounded fragment of the text library. Nonempty runs of ASCII character
classes have a greedy, leftmost interpretation. Capture alternatives
are considered in source order. Other patterns stay outside the model.
-/
import Ebo.Value

namespace Ebo.TextRuns

private def atom (c : Char) : Bool :=
  c == '_' || c.isDigit || decide ('a' ≤ c ∧ c ≤ 'z') || decide ('A' ≤ c ∧ c ≤ 'Z')

private abbrev Class := List (Char × Char)

private def ranges : List Char → Option Class
  | [] => some []
  | ['-'] => some [('-', '-')]
  | a :: '-' :: b :: rest => do
    guard (atom a && atom b && decide (a ≤ b))
    return (a, b) :: (← ranges rest)
  | c :: rest => do
    guard (atom c)
    return (c, c) :: (← ranges rest)

private def run (p : String) : Option Class := do
  let '+' :: body := p.data.reverse | none
  match body.reverse with
  | [c] =>
    guard (atom c || c == '-')
    return [(c, c)]
  | '[' :: rest =>
    let ']' :: rev := rest.reverse | none
    guard (!rev.isEmpty)
    ranges rev.reverse
  | _ => none

private def accepts (cls : Class) (c : Char) : Bool :=
  cls.any fun (a, b) => decide (a ≤ c ∧ c ≤ b)

private structure Span where
  group : Nat
  start : Nat
  stop : Nat
  text : String

/-- Every step consumes at least one character. A successful run consumes
its entire maximal span before the next search starts. -/
private def scan (classes : List Class) : Nat → List Char → Nat → Option (List Span)
  | _, [], _ => some []
  | 0, _ :: _, _ => none
  | fuel + 1, c :: rest, pos => do
    match classes.zipIdx.find? (fun pair => accepts pair.1 c) with
    | none => scan classes fuel rest (pos + 1)
    | some (cls, idx) =>
      let more := rest.takeWhile (accepts cls)
      let stop := pos + 1 + more.length
      let span : Span := ⟨idx, pos, stop, String.mk (c :: more)⟩
      return span :: (← scan classes fuel (rest.drop more.length) stop)

private def anchored (x p : String) : Option Value := do
  let '^' :: body := p.data | none
  let '$' :: rev := body.reverse | none
  let cls ← run (String.mk rev.reverse)
  return .bool (!x.isEmpty && x.data.all (accepts cls))

private def alternatives (p : String) : Option (List Class) := do
  let '(' :: body := p.data | none
  let ')' :: rev := body.reverse | none
  let choices := (String.mk rev.reverse).splitOn ")|("
  guard (2 ≤ choices.length ∧ choices.length ≤ 16)
  choices.mapM run

private def find (x p : String) : Option Value := do
  let (classes, count) ← match run p with
    | some cls => some ([cls], 0)
    | none => (alternatives p).map fun cs => (cs, cs.length)
  let spans ← scan classes x.length x.data 0
  return .list (spans.map fun span =>
    let groups := (List.range count).map fun j =>
      Value.str (if j = span.group then span.text else "")
    .record [("end", .int span.stop), ("groups", .list groups),
      ("start", .int span.start), ("text", .str span.text)])

private def lex (x p : String) : Option Value := do
  let classes ← alternatives p
  let spans ← scan classes x.length x.data 0
  let kept := spans.filter (fun m => m.group != 0)
  return .record [
    ("ends", .list (kept.map fun m => .int m.stop)),
    ("groups", .list (kept.map fun m => .int m.group)),
    ("starts", .list (kept.map fun m => .int m.start)),
    ("texts", .list (kept.map fun m => .str m.text))]

/-- A literal suffix anchored at the end can match at most once.
Dollar expansions in the replacement need a separate capture model. -/
private def replaceEnd (x p replacement : String) : Option Value := do
  let '$' :: suffixChars := p.data.reverse | none
  guard (!suffixChars.isEmpty && suffixChars.all (fun c => atom c || c == '-'))
  guard (replacement.length ≤ 256 ∧ !replacement.data.contains '$')
  if suffixChars.isPrefixOf x.data.reverse then
    return .str (String.mk (x.data.take (x.length - suffixChars.length)) ++ replacement)
  return .str x

def names := ["urn:ebo:std:text#matchesRegex", "urn:ebo:std:text#findRegex",
  "urn:ebo:std:text#lexRegex", "urn:ebo:std:text#replaceRegex"]

private def applyText (iri : String) (args : List Value) : Option Value := do
  let .str x :: .str p :: rest := args | none
  guard (x.length ≤ 512 ∧ p.length ≤ 128)
  match iri, rest with
  | "urn:ebo:std:text#matchesRegex", [] => anchored x p
  | "urn:ebo:std:text#findRegex", [] => find x p
  | "urn:ebo:std:text#lexRegex", [] => lex x p
  | "urn:ebo:std:text#replaceRegex", [.str replacement] => replaceEnd x p replacement
  | _, _ => none

def function (iri : String) (args : List Value) : Reply :=
  match applyText iri args with
  | some v => .value v
  | none => .ask

end Ebo.TextRuns
