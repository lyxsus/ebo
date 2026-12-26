/-
A bijection applies across an entire dataset. Simple entailment instead
checks selected views and may assign one term to several blanks.
-/
import Ebo.Inventory
import Ebo.Order
import Ebo.Value

namespace Ebo.Rdf

/-- Hide larger IRI aliases without changing the underlying assertions. -/
def Materialized.canonicalFacts (m : Materialized) : Graph :=
  let hidden := m.facts.filterMap fun t => match t.s, t.o with
    | .iri a, .iri b =>
      if t.p = "http://www.w3.org/2002/07/owl#sameAs" ∧ b < a then some a else none
    | _, _ => none
  let visible := fun (t : Term) => match t with
    | .iri i => !hidden.contains i
    | _ => true
  m.facts.filter fun t => visible t.s && visible (.iri t.p) && visible t.o

theorem Materialized.canonical_subset (m : Materialized) {t : Triple}
    (h : t ∈ m.canonicalFacts) : t ∈ m.facts :=
  (List.mem_filter.mp h).1

end Ebo.Rdf

namespace Ebo.Rdf.Dataset

def isomorphicBy (ps : Pairs) (d e : Dataset) : Bool :=
  (d.rename ps.apply).same e

theorem isomorphicBy_sound {ps : Pairs} {d e : Dataset}
    (ok : d.isomorphicBy ps e = true) : d.Isomorphic e :=
  ⟨ps.apply, ps.undo, ps.inverse, same_iff.mp ok⟩

/-- Swap the current image of a blank into position. Previous swaps
matter when the two blank scopes overlap. -/
private def assignments (d e : Dataset) :
    List Blank → List Blank → Pairs → Option Pairs
  | [], [], ps => if d.isomorphicBy ps e then some ps else none
  | [], _ :: _, _ => none
  | x :: xs, ys, ps =>
    ys.findSome? fun y => assignments d e xs (ys.erase y) (ps ++ [(ps.apply x, y)])

private def align : List Blank → List Blank → Pairs → Pairs
  | x :: xs, y :: ys, ps => align xs ys (ps ++ [(ps.apply x, y)])
  | _, _, ps => ps

/-- A failed fast candidate is inconclusive. Exhaust all bijections only
on small inputs. Size checks match the runtime's necessary conditions. -/
def compareBlanks (d e : Dataset) : Reply :=
  let xs := d.blankIds
  let ys := e.blankIds
  if xs.length != ys.length || d.names.eraseDups.length != e.names.eraseDups.length ||
      d.tripleCount != e.tripleCount then .value (.bool false)
  else if xs.isEmpty then .value (.bool (d.same e))
  else if xs.length > 64 then .ask
  else if d.isomorphicBy (align xs ys []) e then .value (.bool true)
  else if xs.length ≤ 5 ∧ d.tripleCount + d.names.length + e.names.length ≤ 128 then
    .value (.bool (assignments d e xs ys []).isSome)
  else .ask

private theorem search_hit {α β : Type} (tryOne : α → Option β) (items : List α)
    (ok : (items.findSome? tryOne).isSome = true) :
    ∃ x, (tryOne x).isSome = true := by
  induction items with
  | nil => simp [List.findSome?] at ok
  | cons x xs ih =>
    cases hx : tryOne x with
    | some y => exact ⟨x, by rw [hx]; rfl⟩
    | none =>
      apply ih
      simpa [List.findSome?, hx] using ok

/-- All branches of the bounded search recheck the complete dataset at
the terminal assignment. A successful search always has a witness. -/
private theorem assignments_sound {d e : Dataset} (xs ys : List Blank) (ps : Pairs)
    (hit : (assignments d e xs ys ps).isSome = true) : d.Isomorphic e := by
  induction xs generalizing ys ps with
  | nil =>
    cases ys with
    | nil =>
      by_cases ok : d.isomorphicBy ps e = true
      · exact isomorphicBy_sound ok
      · simp [assignments, ok] at hit
    | cons => simp [assignments] at hit
  | cons x xs ih =>
    rw [assignments] at hit
    obtain ⟨y, next⟩ := search_hit _ _ hit
    exact ih (ys.erase y) (ps ++ [(ps.apply x, y)]) next

private theorem rename_identity (d : Dataset) : d.rename id = d := by
  have h : ∀ b : Blank, id b = b := fun _ => rfl
  have blocks : d.named.map (fun (n, g) => (n.rename id, g.rename id)) = d.named := by
    calc
      d.named.map (fun (n, g) => (n.rename id, g.rename id)) = d.named.map id := by
        apply List.map_congr_left
        intro pair _
        rcases pair with ⟨n, g⟩
        change (n.rename id, g.rename id) = (n, g)
        rw [Term.rename_id h, Graph.rename_id h]
      _ = d.named := List.map_id d.named
  rw [Dataset.rename, Graph.rename_id h, blocks] <;> cases d <;> rfl

/-- Covers the no-blank branch, the first alignment and the exhaustive
fallback. A refusal or a negative result is outside this implication. -/
theorem compareBlanks_sound {d e : Dataset}
    (positive : d.compareBlanks e = .value (.bool true)) : d.Isomorphic e := by
  unfold compareBlanks at positive
  dsimp only at positive
  split at positive
  · cases positive
  · split at positive
    · refine ⟨id, id, ⟨fun _ => rfl, fun _ => rfl⟩, ?_⟩
      rw [rename_identity]
      exact same_iff.mp (Value.bool.inj (Reply.value.inj positive))
    · split at positive
      · contradiction
      · split at positive
        · rename_i ok
          exact isomorphicBy_sound ok
        · split at positive
          · exact assignments_sound d.blankIds e.blankIds []
              (Value.bool.inj (Reply.value.inj positive))
          · contradiction

theorem compareBlanks_preserves_iri {d e : Dataset}
    (positive : d.compareBlanks e = .value (.bool true)) {iri : String}
    (present : Term.iri iri ∈ d.names) : Term.iri iri ∈ e.names := by
  by_cases mem : Term.iri iri ∈ e.names
  · exact mem
  · exact False.elim (Inventory.missing_iri present mem (compareBlanks_sound positive))

end Ebo.Rdf.Dataset

namespace Ebo.SimpleEntailment

open Rdf

abbrev Assignment := List (Blank × Term)

def substitute (a : Assignment) : Term → Term
  | .blank b => (a.lookup b).getD (.blank b)
  | t => t

def instantiate (a : Assignment) (t : Triple) : Triple :=
  ⟨substitute a t.s, t.p, substitute a t.o⟩

def supports (data query : Graph) (a : Assignment) : Bool :=
  query.all fun t => decide (instantiate a t ∈ data)

theorem supported {data query : Graph} {a : Assignment} (ok : supports data query a = true)
    {t : Triple} (row : t ∈ query) : instantiate a t ∈ data := by
  simp only [supports, List.all_eq_true, decide_eq_true_eq] at ok
  exact ok t row

private def bindTerm (a : Assignment) (key value : Term) : Option Assignment := do
  match key with
  | .blank b => match a.lookup b with
    | none => return (b, value) :: a
    | some prev =>
      guard (prev = value)
      return a
  | _ =>
    guard (key = value)
    return a

private def solve : List (Triple × Graph) → Assignment → Option Assignment
  | [], a => some a
  | (t, options) :: rest, a => options.findSome? fun f => do
    let a ← bindTerm a t.s f.s
    let a ← bindTerm a t.o f.o
    solve rest a

private def fits : Term → Term → Bool
  | .blank _, _ => true
  | a, b => decide (a = b)

private def optionsFor (data : Graph) (t : Triple) : Graph :=
  data.filter fun f => t.p == f.p && fits t.s f.s && fits t.o f.o

private def ground (t : Triple) : Bool := t.s.blankIds.isEmpty && t.o.blankIds.isEmpty

/-- Bound both finding options and attempting assignments. Recheck
a successful substitution against every query triple. -/
def entails (data query : Graph) : Option Bool := do
  guard (query.length ≤ 128 ∧ query.length * data.length ≤ 65536)
  let choices := (query.filter fun t => !ground t).map fun t => (t, optionsFor data t)
  let widths := choices.map fun row => row.2.length
  let leaves := widths.foldl (fun n w => min 1048577 (n * max 1 w)) 1
  guard (widths.sum + leaves * choices.length ≤ 1048576)
  if !(query.all fun t => !ground t || decide (t ∈ data)) then return false
  match solve (sortBy (fun a b => decide (a.2.length ≤ b.2.length)) choices) [] with
  | none => return false
  | some a =>
    guard (supports data query a)
    return true

def selected : Value → Option Graph
  | .graph g | .snapshot g _ | .selected _ g => some g
  | .dataset d => some d.default.distinct
  | .canonical m => some m.canonicalFacts
  | .materialized m => some m.facts
  | _ => none

private def quoted : Triple → Bool
  | ⟨_, _, .quoted ..⟩ => true
  | _ => false

def equivalent (a b : Graph) : Reply :=
  if a.any quoted || b.any quoted then
    .fails "simpleEntailment currently requires RDF 1.1 graphs"
  else match entails a b with
    | some false => .value (.bool false)
    | some true => match entails b a with
      | some answer => .value (.bool answer)
      | none => .ask
    | none => .ask

def evaluate : List Value → Reply
  | [a, b] => match selected a, selected b with
    | some g, some h => equivalent g h
    | _, _ => .ask
  | _ => .ask

end Ebo.SimpleEntailment
