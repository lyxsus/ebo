/-
Closed shape views. Field contracts apply to the distinct values of each
source separately. The resulting path carries one endpoint per witness.
-/
import Ebo.Relations

namespace Ebo.Shapes

def fieldOf : Expr → Option ShapeField
  | .other "ShapeField" text (.str raw :: .str base :: prop :: ty :: rest) => do
    let predicate ← match prop with
      | .iri p => some p
      | .other "Reference" word [] =>
        if base != "" && word == raw && (word.splitOn ":").length == 1 then some (base ++ raw)
        else none
      | _ => none
    let name := if raw.startsWith "<" then predicate else (raw.splitOn "::").getLast?.getD raw
    let words := text.splitOn " "
    let suffix := words.filter fun s => ["?", "*", "+"].contains s
    guard (rest.length ≤ 1 && suffix.length ≤ 1)
    let derived := rest.head?
    match ty with
    | .call (.std "urn:ebo:std:rdf#Cardinality") [t, .int (.ofNat lo), .int (.ofNat hi)] =>
      guard (suffix.isEmpty && decide (lo ≤ hi ∧ hi ≤ 18446744073709551615))
      return ⟨name, predicate, lo, some hi, t, derived⟩
    | .call (.std "urn:ebo:std:rdf#Cardinality") _ => none
    | _ =>
      let lo := if suffix.contains "?" || suffix.contains "*" then 0 else 1
      let hi := if suffix.contains "+" || suffix.contains "*" then none else some 1
      return ⟨name, predicate, lo, hi, ty, derived⟩
  | _ => none

private def schema (ds : List (Nat × Expr)) (parts : List Expr) : Option PathSchema := do
  let fields ← parts.mapM fieldOf
  guard ((fields.map ShapeField.name).eraseDups.length = fields.length)
  guard ((fields.map ShapeField.predicate).eraseDups.length = fields.length)
  return ⟨fields, ds⟩

def read (env : Env) (parts : List Expr) : Option PathSchema :=
  match env with
  | [.defs ds] | [.defs ds, .watchTargets _] => schema ds parts
  | _ => none

/-- XSD and language datatypes need lexical checks, even if the graph
also asserts a type edge to the same IRI. -/
def nominal (cls : String) : Bool :=
  cls != "" && !(cls.startsWith "http://www.w3.org/2001/XMLSchema#") &&
    cls != "http://www.w3.org/1999/02/22-rdf-syntax-ns#langString" &&
    cls != "http://www.w3.org/1999/02/22-rdf-syntax-ns#dirLangString"

/-- A field can point back to the same shape. Look up just one layer. -/
private def contract (s : PathSchema) (ty : Expr) :
    Option (Option PathSchema × (Rdf.Term → Bool)) := do
  match ty with
  | .name id =>
    let .other "Shape" _ parts ← s.defs.lookup id | none
    return (some (← schema s.defs parts), Rdf.Term.resource)
  | .std "urn:ebo:std:types#IRI" | .std "urn:ebo:std:types#Iri" =>
    return (none, fun | .iri _ => true | _ => false)
  | .std "urn:ebo:std:types#String" =>
    return (none, fun | .literal (.typed _ d) => d == Rdf.xsd "string" | _ => false)
  | .std "urn:ebo:std:types#Int" =>
    return (none, fun
      | .literal (.typed x d) => d == Rdf.xsd "integer" && x.toInt?.isSome
      | _ => false)
  | .std "urn:ebo:std:types#Bool" =>
    return (none, fun
      | .literal (.typed x d) => d == Rdf.xsd "boolean" && ["0", "1", "false", "true"].contains x
      | _ => false)
  | .iri cls =>
    -- This contract needs a type witness in the selected graph.
    guard (nominal cls)
    return (none, Rdf.Term.resource)
  | _ => none

private def derivedEdge (ds : List (Nat × Expr)) : Nat → Expr → Option Rdf.Relationship
  | 0, _ => none
  | d + 1, .name id => (ds.lookup id).bind (derivedEdge ds d)
  | _d + 1, .call (.std "urn:ebo:std:relations#edge") [.iri p] => some (.edge p)
  | d + 1, .call (.std "urn:ebo:std:tensor#transpose") [e] => do
    match ← derivedEdge ds d e with
    | .reverse r => return r
    | r => return .reverse r
  | d + 1, .call (.std "urn:ebo:std:relations#transitive") [e] => do
    return .reach false (← derivedEdge ds d e)
  | d + 1, .call (.std "urn:ebo:std:relations#closure") [e] => do
    return .reach true (← derivedEdge ds d e)
  | d + 1, .bin .dot a b => do return .chain (← derivedEdge ds d a) (← derivedEdge ds d b)
  | _d + 1, _ => none

def within (f : ShapeField) (n : Nat) : Bool :=
  decide (f.lo ≤ n) && (f.hi.map (fun hi => decide (n ≤ hi))).getD true

theorem within_bounds {f : ShapeField} {n : Nat} (h : within f n = true) :
    f.lo ≤ n ∧ ∀ hi, f.hi = some hi → n ≤ hi := by
  cases e : f.hi <;> simp [within, e] at h ⊢ <;> exact h

/-- Distinct sources can reach the same target. Only a nonempty source
can transfer a lower bound, and its multiplicity cannot increase that bound. -/
def compose (v : ShapedPath) (f : ShapeField) : Nat × Option Nat :=
  let upper : Option Nat := do
    let a ← v.hi
    let b ← f.hi
    guard (a * b ≤ 18446744073709551615)
    return a * b
  (if v.lo = 0 then 0 else f.lo, upper)

/-- A direct single-source read can defer the minimum until both coverage
and OWL evidence are known. The maximum is unconditional, and composition
always retains the original declared bounds. -/
private def followField (deferMinimum : Bool) (v : ShapedPath) (name : String)
    (iri : Option String) : Option ShapedPath := do
  let s ← v.shape
  let f ← s.fields.find? fun field =>
    match iri with
    | some p => field.predicate == p
    | none => field.name == name
  let (child, accepts) ← contract s f.expected
  let relation ← match f.derived with
    | none => some (Rdf.Relationship.edge f.predicate)
    | some expr => derivedEdge s.defs 12 expr
  guard (relation.depth ≤ 80 ∧ relation.label.utf8ByteSize ≤ 65536)
  let support ← relation.supports v.graph.distinct
  let targets := fun (start : Rdf.Term) => support.pairs.filterMap fun (a, b) =>
    if a = start then some b else none
  let checked := if deferMinimum then { f with lo := 0 } else f
  guard (v.path.keys.all fun k => within checked (targets k).eraseDups.length)
  guard (v.path.bag.length * support.pairs.length ≤ 1048576)
  let bag := v.path.bag.flatMap targets
  guard (bag.length * (v.path.predicates.length + max 1 support.width) ≤ 1048576)
  guard (bag.all accepts)
  match f.expected with
  | .iri cls => guard (bag.all fun t =>
      decide (Rdf.Triple.mk t "http://www.w3.org/1999/02/22-rdf-syntax-ns#type" (.iri cls) ∈ v.graph))
  | _ => pure ()
  let (lo, hi) := compose v f
  return ⟨⟨v.path.start, v.path.predicates ++ [relation.label], bag⟩, v.graph, child, lo, hi, v.site⟩

def follow (v : ShapedPath) (name : String) (iri : Option String) : Option ShapedPath :=
  followField false v name iri

/-- The relation is evaluated before restricting to starting keys. Keep
the full product of alternative witnesses and preserve the source site. -/
def traverse (v : ShapedPath) (r : Rdf.Relationship) : Reply :=
  match r.supports v.graph.distinct with
  | none => .ask
  | some support =>
    if v.path.bag.length * support.pairs.length > 1048576 then .ask else
    let bag := v.path.bag.flatMap fun s => support.pairs.filterMap fun pair =>
      if pair.1 = s then some pair.2 else none
    let p := { v.path with predicates := v.path.predicates ++ [r.label], bag := bag }
    if bag.length * (v.path.predicates.length + max 1 support.width) > 1048576 then .ask
    else .value (.view ⟨p, v.graph, none, 0, none, v.site⟩)

def step (v : ShapedPath) (name : String) (iri : Option String) : Reply :=
  match v.shape, iri with
  | none, some predicate => traverse v (.edge predicate)
  | _, _ => match follow v name iri with
    | some p => .value (.view p)
    | none => .ask

/-- Restricting a map or projection to one subject keeps all its witnesses. -/
def restrict (v : ShapedPath) : Rdf.Term → Option ShapedPath
  | .iri id =>
    let bag := v.path.bag.filter fun t => decide (t = .iri id)
    some ⟨⟨id, [], bag⟩, v.graph, v.shape, 1, some 1, none⟩
  | _ => none

def oneRecord : List Value → Reply
  | [r] => .value r
  | _ => .ask

/-- A typed restriction, its property and the class of the unnamed value
are all required. An existential premise never becomes a named endpoint. -/
def witnesses (g : Rdf.Graph) (subject predicate : String) : List ExistenceEvidence :=
  let rdfType := "http://www.w3.org/1999/02/22-rdf-syntax-ns#type"
  let onProperty := "http://www.w3.org/2002/07/owl#onProperty"
  let someValues := "http://www.w3.org/2002/07/owl#someValuesFrom"
  g.flatMap fun t =>
    if t.s = .iri subject ∧ t.p = rdfType then
      let on := Rdf.Triple.mk t.o onProperty (.iri predicate)
      if on ∈ g then g.filterMap fun s =>
        if s.s = t.o ∧ s.p = someValues then some ⟨t, on, s⟩ else none
      else []
    else []

theorem witnesses_grounded {g : Rdf.Graph} {subject predicate : String} {w : ExistenceEvidence}
    (hw : w ∈ witnesses g subject predicate) :
    w.membership ∈ g ∧ w.onProperty ∈ g ∧ w.someValuesFrom ∈ g := by
  simp only [witnesses, List.mem_flatMap] at hw
  obtain ⟨t, ht, h⟩ := hw
  split at h
  · split at h
    · rename_i on
      obtain ⟨s, hs, e⟩ := List.mem_filterMap.mp h
      split at e
      · cases e
        exact ⟨ht, on, hs⟩
      · contradiction
    · simp at h
  · simp at h

def bindView (m : Rdf.Materialized) (subject : String) : Value :=
  let root : ShapedPath := ⟨⟨subject, [], [.iri subject]⟩, m.facts, none, 1, some 1, none⟩
  .access ⟨root, m.profile, m.coverage, none, [], false, none⟩

/-- Only single-source direct fields have an inference and coverage model
here. Leave other access paths to the host. -/
private def readField (p : AccessPath) (name : String) (iri : Option String) :
    Option AccessPath := do
  guard (p.request.isNone && p.complete && !p.invalid && p.view.path.predicates.isEmpty)
  let subject := p.view.path.start
  guard (p.view.path.bag = [.iri subject])
  let field : Option (ShapedPath × String × Nat) := match p.view.shape with
    | some s => do
      let f ← s.fields.find? fun fld => match iri with
        | none => fld.name == name
        | some k => fld.predicate == k
      guard f.derived.isNone
      let child ← followField true p.view name iri
      pure (child, f.predicate, f.lo)
    | none => do
      let k ← iri
      let .value (.view child) := traverse p.view (.edge k) | none
      pure (child, k, 0)
  let (v, pred, minimum) ← field
  let evidence := if p.profile == "infer:owlRL" && v.path.bag.isEmpty then
      witnesses v.graph subject pred else []
  let missing := if p.coverage.has pred then none else some pred
  -- The sole source is the bound IRI. A deficit is a violation only on
  -- a covered predicate without an unnamed witness. The other cases keep
  -- their obligations and cannot trigger a default or a scalar read.
  guard (missing.isSome || !evidence.isEmpty || decide (minimum ≤ v.path.keys.length))
  return { p with view := v, missing := missing, evidence := evidence }

def accessStep (p : AccessPath) (name : String) (iri : Option String) : Reply :=
  match readField p name iri with
  | some v => .value (.access v)
  | none => .ask

end Ebo.Shapes
