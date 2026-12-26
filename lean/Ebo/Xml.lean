/- A small fragment of ebo-runtime/src/program/xml.rs. Names are lexical.
Mixed text and element children keep their order. Only ordinary elements,
quoted attributes and a fixed set of references are handled here. -/
import Ebo.Value

namespace Ebo.Xml

private def space (c : Char) : Bool :=
  c == ' ' || c == '\t' || c == '\r' || c == '\n'

private def valid (c : Char) : Bool :=
  space c || decide (32 ≤ c.toNat ∧ c.toNat ≠ 65534 ∧ c.toNat ≠ 65535)

private def initial (c : Char) : Bool :=
  c == '_' || decide ('a' ≤ c ∧ c ≤ 'z') || decide ('A' ≤ c ∧ c ≤ 'Z')

private def letter (c : Char) : Bool :=
  initial c || c.isDigit || c == '.' || c == ':' || c == '-'

private def name (s : String) : Bool :=
  decide (s.utf8ByteSize ≤ 64) && s.data.head?.any initial && s.data.all letter

private def takeName (cs : List Char) : Option (String × List Char) := do
  let key := cs.takeWhile letter
  let s := String.mk key
  guard (name s)
  return (s, cs.drop key.length)

/-- Literal XML 1.0 line endings normalize before entity expansion. A
character reference for whitespace keeps the character even in an attribute. -/
private def content (attr : Bool) : List Char → Option (List Char)
  | [] => some []
  | '&' :: 'l' :: 't' :: ';' :: rest => (content attr rest).map ('<' :: ·)
  | '&' :: 'g' :: 't' :: ';' :: rest => (content attr rest).map ('>' :: ·)
  | '&' :: 'a' :: 'm' :: 'p' :: ';' :: rest => (content attr rest).map ('&' :: ·)
  | '&' :: 'a' :: 'p' :: 'o' :: 's' :: ';' :: rest => (content attr rest).map ('\'' :: ·)
  | '&' :: 'q' :: 'u' :: 'o' :: 't' :: ';' :: rest => (content attr rest).map ('"' :: ·)
  | '&' :: '#' :: '9' :: ';' :: rest => (content attr rest).map ('\t' :: ·)
  | '&' :: '#' :: '1' :: '0' :: ';' :: rest => (content attr rest).map ('\n' :: ·)
  | '&' :: '#' :: '1' :: '3' :: ';' :: rest => (content attr rest).map ('\r' :: ·)
  | '&' :: _ | '<' :: _ => none
  | ']' :: ']' :: '>' :: _ => none
  | '\r' :: '\n' :: rest => (content attr rest).map ((if attr then ' ' else '\n') :: ·)
  | c :: rest =>
    let x := if attr && space c then ' ' else if c == '\r' then '\n' else c
    (content attr rest).map (x :: ·)

private abbrev Fields := List (String × Value)

/-- Runtime records enumerate their fields in name order. Repeated attribute
names cannot be silently overwritten. -/
private def put (key text : String) : Fields → Option Fields
  | [] => some [(key, .str text)]
  | (k, v) :: rest =>
    if key = k then none
    else if key < k then some ((key, .str text) :: (k, v) :: rest)
    else (put key text rest).map ((k, v) :: ·)

private def attributes : Nat → List Char → Fields → Option (Fields × Bool × List Char)
  | 0, _, _ => none
  | fuel + 1, cs, attrs => do
    match cs.dropWhile space with
    | '>' :: rest => return (attrs, false, rest)
    | '/' :: '>' :: rest => return (attrs, true, rest)
    | start =>
      guard (cs.head?.any space)
      let (k, tail) ← takeName start
      let '=' :: after := tail.dropWhile space | none
      let q :: body := after.dropWhile space | none
      guard (q == '\'' || q == '"')
      let raw := body.takeWhile (· != q)
      let _ :: rest := body.drop raw.length | none
      let text ← content true raw
      let sorted ← put k (String.mk text) attrs
      attributes fuel rest sorted

private def opening (cs : List Char) : Option (String × Fields × Bool × List Char) := do
  let (tag, after) ← takeName cs
  let (attrs, empty, rest) ← attributes 9 after []
  return (tag, attrs, empty, rest)

def element (tag : String) (attrs : List (String × Value)) (children : List Value) : Value :=
  .record [("attributes", .record attrs), ("children", .list children), ("name", .str tag)]

/-- A complete run of text between two tags becomes one child, even when
the reader emits separate reference events inside it. Every descent and
every next sibling consumes fuel. -/
private def contents : Nat → String → List Char → Option (List Value × List Char)
  | 0, _, _ => none
  | _, _, [] => none
  | _ + 1, tag, '<' :: '/' :: cs => do
    let (ending, after) ← takeName cs
    guard (ending = tag)
    let '>' :: rest := after.dropWhile space | none
    return ([], rest)
  | fuel + 1, tag, '<' :: cs => do
    let (child, attrs, empty, after) ← opening cs
    let (kids, tail) ← if empty then some ([], after) else contents fuel child after
    let (more, rest) ← contents fuel tag tail
    return (element child attrs kids :: more, rest)
  | fuel + 1, tag, cs => do
    let raw := cs.takeWhile (· != '<')
    guard (!raw.isEmpty)
    let text ← content false raw
    let (more, rest) ← contents fuel tag (cs.drop raw.length)
    return (.str (String.mk text) :: more, rest)

private def root (s : String) : Option (String × Fields × List Value) := do
  guard (s.utf8ByteSize ≤ 512)
  guard (s.data.all valid)
  let '<' :: cs := s.data.dropWhile space | none
  let (tag, attrs, empty, after) ← opening cs
  let (children, rest) ← if empty then some ([], after) else contents 16 tag after
  guard (rest.all space)
  return (tag, attrs, children)

def parse (s : String) : Option Value :=
  (root s).map fun (tag, attrs, children) => element tag attrs children

/-- A successful parse exposes the same three fields that the writer consumes. -/
theorem parse_fields {s : String} {v : Value} (h : parse s = some v) :
    ∃ tag attrs children, v = .record [("attributes", .record attrs),
      ("children", .list children), ("name", .str tag)] := by
  cases result : root s with
  | none => simp [parse, result] at h
  | some data =>
    obtain ⟨tag, attrs, children⟩ := data
    have same : element tag attrs children = v := by simpa [parse, result] using h
    exact ⟨tag, attrs, children, same.symm⟩

/-! ## Serialization -/

private def escapeChar (attr : Bool) : Char → List Char
  | '<' => "&lt;".data
  | '>' => "&gt;".data
  | '&' => "&amp;".data
  | '\'' => "&apos;".data
  | '"' => "&quot;".data
  | '\r' => "&#13;".data
  | '\n' => bif attr then "&#10;".data else ['\n']
  | '\t' => bif attr then "&#9;".data else ['\t']
  | c => [c]

private def escape (attr : Bool) (s : String) : Option String := do
  guard (s.utf8ByteSize ≤ 512)
  guard (s.data.all valid)
  return String.mk (s.data.flatMap (escapeChar attr))

private def writeAttrs (attrs : Fields) : Option String := do
  guard ((attrs.take 9).length ≤ 8)
  let sorted ← attrs.foldlM (init := ([] : Fields)) fun acc (k, v) => do
    let .str s := v | none
    guard (name k)
    put k s acc
  let parts ← sorted.mapM fun (k, v) => do
    let .str s := v | none
    let text ← escape true s
    return " " ++ k ++ "=\"" ++ text ++ "\""
  return String.join parts

private inductive Fragment where
  | node (depth : Nat) (v : Value)
  | close (tag : String)

/-- The pending tasks bound the total work, including on trees with repeated
subtrees. Even a childless element has an explicit closing tag. -/
private def emit : Nat → List Fragment → String → Option String
  | _, [], out => if out.utf8ByteSize ≤ 4096 then some out else none
  | 0, _ :: _, _ => none
  | fuel + 1, step :: pending, out => do
    guard (out.utf8ByteSize ≤ 4096)
    match step with
    | .close tag => emit fuel pending (out ++ "</" ++ tag ++ ">")
    | .node depth (.str s) =>
      guard (1 < depth)
      let text ← escape false s
      emit fuel pending (out ++ text)
    | .node depth (.record fields) =>
      guard (depth ≤ 16 ∧ (fields.take 4).length = 3)
      let some (.str tag) := fields.lookup "name" | none
      let some (.record attrs) := fields.lookup "attributes" | none
      let some (.list children) := fields.lookup "children" | none
      guard (name tag)
      guard ((children.take 33).length ≤ 32)
      let pairs ← writeAttrs attrs
      let todo := children.map (Fragment.node (depth + 1)) ++ (.close tag :: pending)
      emit fuel todo (out ++ "<" ++ tag ++ pairs ++ ">")
    | _ => none

def serialize (v : Value) : Option String := emit 128 [.node 1 v] ""

def names : List String := ["urn:ebo:std:xml#parseXml", "urn:ebo:std:xml#toXml"]

def function (iri : String) (args : List Value) : Reply :=
  match iri, args with
  | "urn:ebo:std:xml#parseXml", [.str s] => ((parse s).map Reply.value).getD .ask
  | "urn:ebo:std:xml#toXml", [v] =>
    ((serialize v).map (fun s => Reply.value (.str s))).getD .ask
  | _, _ => .ask

end Ebo.Xml
