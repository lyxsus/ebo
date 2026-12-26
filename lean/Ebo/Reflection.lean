/-
An inert description of a clause or an ordered theory. All edges belong to
the reflection vocabulary. Describing an atom never asserts its conclusion.
-/
import Ebo.Value

namespace Ebo.Reflection

private structure Builder where
  scope : Nat
  next : Nat := 0
  rev : Rdf.Graph := []
  slots : List (String × Rdf.Term) := []

private abbrev Build := StateM Builder

private def vocab (s : String) := "urn:ebo:logic:" ++ s

private def fresh : Build Rdf.Term := do
  let b ← get
  set { b with next := b.next + 1 }
  return .blank ⟨b.scope, b.next⟩

private def emit (s : Rdf.Term) (p : String) (o : Rdf.Term) : Build Unit :=
  modify fun b => { b with rev := ⟨s, vocab p, o⟩ :: b.rev }

private def node (kind : String) : Build Rdf.Term := do
  let id ← fresh
  emit id "kind" (.iri (vocab kind))
  return id

private def indexed (s : Rdf.Term) (p : String) (i : Nat) (o : Rdf.Term) : Build Unit := do
  let item ← fresh
  emit s p item
  emit item "index" (.literal (.typed (toString i) (Rdf.xsd "integer")))
  emit item "value" o

private def part : Part → Build Rdf.Term
  | .name iri => pure (.iri iri)
  | .var name => do
    if let some slot := (← get).slots.lookup name then return slot
    let slot ← node "Slot"
    emit slot "name" (.literal (.typed name (Rdf.xsd "string")))
    modify fun b => { b with slots := (name, slot) :: b.slots }
    return slot

private def atom (t : Part × Part × Part) : Build Rdf.Term := do
  let id ← node "Atom"
  emit id "subject" (← part t.1)
  emit id "predicate" (← part t.2.1)
  emit id "object" (← part t.2.2)
  return id

private def clause (c : Clause) : Build Rdf.Term := do
  let id ← node "Rule"
  modify fun b => { b with slots := [] }
  for (t, i) in c.body.zipIdx do
    indexed id "premise" i (← atom t)
  emit id "head" (← atom c.head)
  return id

private def theory (cs : List Clause) : Build Rdf.Term := do
  let id ← node "Theory"
  for (c, i) in cs.zipIdx do
    indexed id "rule" i (← clause c)
  return id

/-- Exporter indices fit in a machine word. Keep these local blank nodes
outside both the syntax index space and the file input scopes. -/
private def describe (site : Nat) (build : Build Rdf.Term) : Reply :=
  let (_, result) := build.run { scope := 2 ^ 64 + site }
  .value (.graph (Rdf.Graph.distinct result.rev.reverse))

def reflect (site : Nat) : List Value → Reply
  | [.clause c] =>
    if c.body.length ≤ 128 then describe site (clause c) else .ask
  | [.theory cs] =>
    if cs.length ≤ 64 ∧ (cs.map fun c => c.body.length).sum ≤ 128 then
      describe site (theory cs)
    else .ask
  | _ => .ask

end Ebo.Reflection
