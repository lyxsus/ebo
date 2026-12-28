/-
Finite untyped relationships. The runtime implementation is in
program/traversal/relation.rs and program/traversal/reach.rs.
-/
import Ebo.Value

namespace Ebo.Rdf.Relationship

/-- One occurrence per support. `width` bounds the length of any supporting
proof and `cost` bounds the proof steps charged while building the relation.
Overestimating either may leave a large question unanswered. -/
structure Supports where
  pairs : List (Term × Term)
  width : Nat
  cost : Nat

/-- Compose on term identity, keeping all pairs of matching witnesses. -/
def compose (left right : List (Term × Term)) : List (Term × Term) :=
  left.flatMap fun (x, y) => right.filterMap fun (u, v) =>
    if y = u then some (x, v) else none

theorem mem_compose {x z : Term} {l r : List (Term × Term)} :
    (x, z) ∈ compose l r ↔ ∃ y, (x, y) ∈ l ∧ (y, z) ∈ r := by
  unfold compose
  constructor
  · intro h
    obtain ⟨⟨a, b⟩, hl, h⟩ := List.mem_flatMap.mp h
    obtain ⟨⟨c, d⟩, hr, e⟩ := List.mem_filterMap.mp h
    by_cases eq : b = c
    · subst c
      simp at e
      obtain ⟨rfl, rfl⟩ := e
      exact ⟨b, hl, hr⟩
    · simp [eq] at e
  · rintro ⟨y, hl, hr⟩
    exact List.mem_flatMap.mpr ⟨(x, y), hl, List.mem_filterMap.mpr ⟨(y, z), hr, by simp⟩⟩

/-- Expand each predecessor once. Reaching an old destination contributes
evidence without putting it back on the queue. If fuel runs out with work
pending, discard the entire result. -/
def explore (edges : List (Term × Term)) :
    Nat → List Term → List Term → List Term → Option (List Term)
  | _, [], _, out => some out
  | 0, _ :: _, _, _ => none
  | fuel + 1, mid :: queue, seen, out =>
    let next := edges.filterMap fun e => if e.1 = mid then some e.2 else none
    let fresh := next.eraseDups.filter fun x => !(seen.contains x)
    explore edges fuel (queue ++ fresh) (seen ++ fresh) (out ++ next)

/-- Reflexive closure also includes isolated subjects of the selected graph.
A self-loop can provide a second support in addition to the zero-step one. -/
def expand (g : Graph) (reflexive : Bool) (base : Supports) : Option Supports := do
  let ends := base.pairs.flatMap fun e => [e.1, e.2]
  let active := (ends ++ (if reflexive then g.map Triple.s else [])).eraseDups
  let n := active.length
  let width := n * base.width
  let cost := base.cost + n * (1 + base.pairs.length * max 1 width)
  guard (n ≤ 128 ∧ n * base.pairs.length ≤ 4096 ∧ cost ≤ 1048576)
  let groups ← active.mapM fun start => do
    let targets ← explore base.pairs n [start] [start] (if reflexive then [start] else [])
    return targets.map fun t => (start, t)
  return ⟨groups.flatten, width, cost⟩

/-- Computing the whole relation bounds the work of restricting it to
a set of starting points. The right operand of a chain can visit fewer
vertices in the runtime. -/
def supports (g : Graph) : Relationship → Option Supports
  | .edge p => do
    let pairs := g.filterMap fun t => if t.p = p then some (t.s, t.o) else none
    guard (pairs.length ≤ 4096)
    return ⟨pairs, 1, pairs.length⟩
  | .reverse r => do
    let a ← supports g r
    return { a with pairs := a.pairs.map Prod.swap }
  | .chain left right => do
    let a ← supports g left
    let b ← supports g right
    guard (a.pairs.length * b.pairs.length ≤ 65536)
    let pairs := compose a.pairs b.pairs
    let width := a.width + b.width
    let cost := a.cost + b.cost + pairs.length * max 1 width
    guard (pairs.length ≤ 4096 ∧ cost ≤ 1048576)
    return ⟨pairs, width, cost⟩
  | .reach reflexive r => (supports g r).bind (expand g reflexive)

def matching (g : Graph) (r : Relationship) : Reply :=
  match supports g.distinct r with
  | some s => .value (.rows ⟨["?source", "?target"], s.pairs.map (fun e => [e.1, e.2]), [], .missing⟩)
  | none => .ask

/-- A fresh closed starting path carries a single empty prefix. Longer
prefixes require the length of the evidence for each walk. -/
def follow (r : Relationship) : List Value → Reply
  | [.path g p] =>
    if p.predicates.isEmpty && decide (p.bag = [.iri p.start]) then
      match supports g.distinct r with
      | some s =>
        let targets := s.pairs.filterMap fun e => if e.1 = .iri p.start then some e.2 else none
        if targets.length * max 1 s.width ≤ 1048576 then
          .value (.path g ⟨p.start, [r.label], targets⟩)
        else .ask
      | none => .ask
    else .ask
  | _ => .ask

end Ebo.Rdf.Relationship
