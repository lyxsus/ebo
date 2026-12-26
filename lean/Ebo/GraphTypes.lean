/-
Positive evidence for graph-scoped types. Missing evidence is not a
refutation. Only a successful check can discharge an annotation here.
-/
import Ebo.Lexical
import Ebo.Order
import Ebo.Shapes

namespace Ebo

def GraphAtom.read : Expr → Option GraphAtom
  | .iri cls => if Shapes.nominal cls then some (.nominal cls) else none
  | .std "urn:ebo:std:types#String" => some (.primitive "String")
  | .std "urn:ebo:std:types#IRI" | .std "urn:ebo:std:types#Iri" => some (.primitive "IRI")
  | .std "urn:ebo:std:types#Bool" => some (.primitive "Bool")
  | .std "urn:ebo:std:types#Int" => some (.primitive "Int")
  | .std "urn:ebo:std:types#Rational" => some (.primitive "Rational")
  | .std "urn:ebo:std:types#Term" => some (.primitive "Term")
  | _ => none

def GraphAtom.text : GraphAtom → String
  | .nominal s | .primitive s => s

def GraphAtom.established (g : Rdf.Graph) (v : Rdf.Term) : GraphAtom → Bool
  | .nominal cls => v.resource && decide
      (Rdf.Triple.mk v "http://www.w3.org/1999/02/22-rdf-syntax-ns#type" (.iri cls) ∈ g)
  | .primitive "Term" => true
  | .primitive "IRI" => match v with | .iri _ => true | _ => false
  | .primitive p => match v with
    | .literal (.typed x dt) =>
      Rdf.Lexical.typed x dt && match p with
      | "String" => dt == Rdf.xsd "string"
      | "Int" | "Rational" => dt == Rdf.xsd "integer"
      | "Bool" => dt == Rdf.xsd "boolean"
      | _ => false
    | _ => false

/-- A graph is needed to justify any other nominal relationship. -/
def GraphAtom.subtype (a b : GraphAtom) : Option Bool :=
  if a = b then some true else match a, b with
    | .primitive "Int", .primitive "Rational" => some true
    | .primitive "Rational", .primitive "Term" => some false
    | _, .primitive "Term" => some true
    | .primitive _, .primitive _ => some false
    | _, _ => none

def GraphField.text (f : GraphField) : String :=
  let suffix := if f.required then (if f.many then "+" else "")
    else (if f.many then "*" else "?")
  "<" ++ f.predicate ++ ">: " ++ f.expected.text ++ suffix

def GraphField.read : Expr → Option GraphField
  | e@(.other "ShapeField" _ [_, _, _, ty]) => do
    let f ← Shapes.fieldOf e
    let expected ← GraphAtom.read ty
    return ⟨f.predicate, expected, f.lo != 0, f.hi.isNone⟩
  | _ => none

def GraphField.permits (producer client : GraphField) : Option Bool :=
  if (client.required && !producer.required) || (!client.many && producer.many)
    then some false else producer.expected.subtype client.expected

theorem GraphField.required_preserved {producer client : GraphField}
    (ok : producer.permits client = some true) (required : client.required = true) :
    producer.required = true := by
  cases h : producer.required
  · simp [GraphField.permits, required, h] at ok
  · rfl

def GraphField.targets (g : Rdf.Graph) (v : Rdf.Term) (f : GraphField) : List Rdf.Term :=
  (g.filterMap fun t => if t.s = v ∧ t.p = f.predicate then some t.o else none).eraseDups

def GraphField.established (g : Rdf.Graph) (v : Rdf.Term) (f : GraphField) : Bool :=
  let vs := f.targets g v
  (!f.required || !vs.isEmpty) && (f.many || decide (vs.length ≤ 1)) &&
    vs.all fun x => f.expected.established g x

theorem GraphField.allTargets {g : Rdf.Graph} {v x : Rdf.Term} {f : GraphField}
    (ok : f.established g v = true) (edge : x ∈ f.targets g v) :
    f.expected.established g x = true := by
  simp only [GraphField.established, Bool.and_eq_true, List.all_eq_true] at ok
  exact ok.2 x edge

namespace GraphType

def text : GraphType → String
  | .atom a => a.text
  | .fields fs => "{ " ++ String.intercalate "; " (fs.map GraphField.text) ++ " }"
  | .both a b => "(" ++ a.text ++ " & " ++ b.text ++ ")"
  | .either a b => "(" ++ a.text ++ " | " ++ b.text ++ ")"

def record (parts : List Expr) : Option GraphType := do
  guard (!parts.isEmpty && decide (parts.length ≤ 256))
  let fields ← parts.mapM GraphField.read
  guard ((fields.map GraphField.predicate).eraseDups.length = fields.length)
  return .fields (sortBy (fun a b => decide (a.predicate ≤ b.predicate)) fields)

def size : GraphType → Nat
  | .atom _ => 1
  | .fields fs => 1 + fs.length
  | .both a b | .either a b => 1 + a.size + b.size

def depth : GraphType → Nat
  | .atom _ => 1
  | .fields _ => 2
  | .both a b | .either a b => 1 + max a.depth b.depth

def combine (op : Op) (a b : GraphType) : Option GraphType := do
  let t ← match op with
    | .and => some (GraphType.both a b)
    | .or => some (GraphType.either a b)
    | _ => none
  guard (t.size ≤ 4096 ∧ t.depth ≤ 48)
  return t

def ofValue : Value → Option GraphType
  | .contract ty => some ty
  | .iri cls => GraphType.atom <$> GraphAtom.read (.iri cls)
  | _ => none

def joined (op : Op) (a b : Value) : Reply :=
  match ofValue a, ofValue b with
  | some x, some y => match combine op x y with
    | some ty => .value (.contract ty)
    | none => .ask
  | _, _ => .ask

private def fieldsMeet (offered : List GraphField) : List GraphField → Option Bool
  | [] => some true
  | want :: rest => do
    let some found := offered.find? (fun x => x.predicate == want.predicate) | return false
    if ← found.permits want then fieldsMeet offered rest else return false

def subtype (a b : GraphType) : Option Bool :=
  if a = b then some true else match a, b with
    | .atom x, .atom y => x.subtype y
    | .fields xs, .fields ys => fieldsMeet xs ys
    | .fields _, .atom (.primitive "Term") => some true
    | _, _ => none

def established (g : Rdf.Graph) (v : Rdf.Term) : GraphType → Bool
  | .atom a => a.established g v
  | .fields fs => v.resource && fs.all (GraphField.established g v)
  | .both a b => a.established g v && b.established g v
  | .either a b => a.established g v || b.established g v

/-- Each flat field visits at most all triples. This upper bound counts
both alternatives even when the first is decisive. -/
def accepts (g : Rdf.Graph) (v : Rdf.Term) (ty : GraphType) : Bool :=
  decide (ty.size * (1 + g.length) ≤ 1048576) && ty.established g v

theorem classEvidence {g : Rdf.Graph} {v : Rdf.Term} {cls : String}
    (ok : accepts g v (.atom (.nominal cls)) = true) :
    Rdf.Triple.mk v "http://www.w3.org/1999/02/22-rdf-syntax-ns#type" (.iri cls) ∈ g := by
  simp only [accepts, established, GraphAtom.established, Bool.and_eq_true,
    decide_eq_true_eq] at ok
  exact ok.2.2

end GraphType
end Ebo
