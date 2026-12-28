import Ebo.Match

/-! Positive watches over small tracked default graphs. Public keys are grouped
without multiplicity, but each witness retains every private slot of every leaf.
Projection hides cells from the key only. A revision can therefore change the
evidence for a surviving key even when its witness count is unchanged. -/

namespace Ebo.Rdf

structure WatchWitness where
  key : Key
  slots : Key
  deriving DecidableEq, Repr

structure WatchDelta where
  added : List Key
  removed : List Key
  evidence : List Key
  inserted : Nat
  deleted : Nat
  deriving Repr

structure PositiveWatch where
  /-- The declaration of the tracked snapshot, for checking the next edit. -/
  source : Option Nat
  asserted : Graph
  facts : Graph
  profile : String
  plan : Plan
  groups : List String
  witnesses : List WatchWitness
  changes : WatchDelta
  reusedFacts : Nat
  directSupports : Nat
  deriving Repr

namespace PositiveWatch

/-- Closely bound the intermediates as well as the final result. -/
private def solutions (g : Graph) : List Atom → List Binding → Option (List Binding)
  | [], bs => some bs
  | a :: rest, bs => do
    guard (bs.length * g.length ≤ 16384)
    let next := bs.flatMap (step g a)
    guard (next.length ≤ 256)
    solutions g rest next

private def body (g : Graph) (p : Pattern) : Option (List WatchWitness) := do
  guard (p.atoms.length ≤ 32 ∧ p.count ≤ 64)
  guard (p.slots.length = p.columns.length ∧ p.columns.eraseDups.length = p.columns.length)
  let bs ← solutions g p.atoms [List.replicate p.count none]
  bs.mapM fun b => do
    let key ← p.slots.mapM (Binding.get b)
    let slots ← (List.range p.count).mapM (Binding.get b)
    return ⟨key, slots⟩

private def joinWitnesses (left right : List String)
    (xs ys : List WatchWitness) : Option (List WatchWitness) := do
  guard (xs.length * ys.length ≤ 4096)
  let more := extra left right
  let groups ← xs.mapM fun x => do
    let matching := ys.filter fun y => agree left right x.key y.key
    matching.mapM fun y => do
      let rest ← pick right more y.key
      return WatchWitness.mk (x.key ++ rest) (x.slots ++ y.slots)
  let joined := groups.flatten
  guard (joined.length ≤ 256)
  return joined

/-- A repeated use of a leaf gets fresh private slots. The components of a
full witness stay in structural order, so the comparison survives reindexing. -/
private def assignments (g : Graph) : Nat → Plan → Option (List WatchWitness)
  | 0, _ => none
  | n + 1, p => match p with
    | .body q => body g q
    | .project names q => do
      guard (names.eraseDups.length = names.length)
      let xs ← assignments g n q
      xs.mapM fun x => do
        let k ← pick q.columns names x.key
        return { x with key := k }
    | .join a b => do
      let xs ← assignments g n a
      let ys ← assignments g n b
      joinWitnesses a.columns b.columns xs ys
    | _ => none

private def smallPlan : Plan → Nat
  | .body _ => 1
  | .project _ q => 1 + smallPlan q
  | .join a b => 1 + smallPlan a + smallPlan b
  | _ => 65

private def rdfType := "http://www.w3.org/1999/02/22-rdf-syntax-ns#type"
private def subClass := "http://www.w3.org/2000/01/rdf-schema#subClassOf"

private def isIri : Term → Bool
  | .iri _ => true
  | _ => false

/-- Keep displayed key spellings independent of blank-node allocation. -/
private def visible (t : Triple) : Bool :=
  isIri t.s && (match t.o with
    | .iri _ => true
    | .literal _ => t.p != rdfType && t.p != subClass
    | _ => false)

/-- A direct support of the subclass profile is one rdfs9 firing, even if
the head was already asserted. Both premises range over the saturated graph. -/
private def supports (profile : String) (facts : Graph) : Option Nat := do
  if profile == "infer:none" then return 0
  guard (profile = "infer:subclass")
  let types := facts.filter fun t => t.p == rdfType
  let subs := facts.filter fun t => t.p == subClass
  return types.foldl (fun n t => n + (subs.filter fun s => decide (s.s = t.o)).length) 0

def publicKeys (ws : List WatchWitness) : List Key := sorted (distinct (ws.map (·.key)))

def difference (old now : List WatchWitness) : WatchDelta :=
  let before := publicKeys old
  let after := publicKeys now
  let inserted := now.filter (· ∉ old)
  let deleted := old.filter (· ∉ now)
  let touched := (inserted ++ deleted).map (·.key)
  ⟨after.filter (· ∉ before), before.filter (· ∉ after),
    after.filter (fun k => decide (k ∈ before ∧ k ∈ touched)), inserted.length, deleted.length⟩

def rows (w : PositiveWatch) : Rows := ⟨w.plan.columns, w.witnesses.map (·.key), [], .missing⟩

theorem rows_keys (w : PositiveWatch) : w.rows.keys = publicKeys w.witnesses := rfl

theorem changed_key_survives {old now : List WatchWitness} {k : Key}
    (h : k ∈ (difference old now).evidence) : k ∈ publicKeys old ∧ k ∈ publicKeys now := by
  have hx := List.mem_filter.mp h
  exact ⟨(of_decide_eq_true hx.2).1, hx.1⟩

/-- Count the distinct public keys in a group, independently of how many
private assignments support each one. With no grouping columns there is a
single empty group if and only if there are keys. -/
def counts (w : PositiveWatch) : List (Key × Nat) :=
  let groups := w.rows.keys.filterMap (pick w.plan.columns w.groups)
  (sorted (distinct groups)).map fun k => (k, (groups.filter (fun j => decide (j = k))).length)

def materializeCounts (w : PositiveWatch) (predicate : String) : Option Graph :=
  w.counts.mapM fun pair => match pair.1 with
    | [.iri subject] => some ⟨.iri subject, predicate, .literal (.typed (toString pair.2) (xsd "integer"))⟩
    | _ => none

private def evaluate (profile : String) (facts : Graph) (plan : Plan) :
    Option (List WatchWitness × Nat) := do
  guard (facts.length ≤ 128 ∧ smallPlan plan ≤ 64)
  guard (facts.all visible)
  let direct ← supports profile facts
  let ws ← assignments facts 16 plan
  guard (ws.all fun w => w.key.all isIri)
  return (ws.eraseDups, direct)

/-- The caller has established that this is a freshly constructed tracked
snapshot and a simple positive query without typed signature contracts. -/
def start (id : Option Nat) (asserted facts : Graph) (profile : String)
    (plan : Plan) (groups : List String) : Option PositiveWatch := do
  guard (groups.eraseDups.length = groups.length)
  guard (groups.all (· ∈ plan.columns))
  let (ws, direct) ← evaluate profile facts plan
  return ⟨id, asserted, facts, profile, plan, groups, ws, difference [] ws, 0, direct⟩

/-- One direct, exclusive revision of the watched snapshot. A repeated add
might change origins without changing membership. An edit to the subclass
premises might change the supports of a surviving fact. Neither is inferred
from graph membership. -/
def advance (w : PositiveWatch) (parent : Nat) (id : Option Nat) (add : Bool)
    (delta asserted facts : Graph) (profile : String) : Option PositiveWatch := do
  guard (w.source = some parent ∧ profile = w.profile)
  guard (delta.length ≤ 128 ∧ facts.length ≤ 128)
  guard (delta.all visible)
  if profile == "infer:subclass" then
    guard (delta.all fun t => t.p != rdfType && t.p != subClass)
  if add then guard (delta.all (· ∉ w.asserted))
  let edit (g : Graph) := bif add then g.union delta.distinct else g.minus delta
  guard ((edit w.asserted).same asserted && (edit w.facts).same facts)
  let (ws, direct) ← evaluate profile facts w.plan
  guard (direct = w.directSupports)
  let reused := (w.facts.filter (· ∈ facts)).length
  return ⟨id, asserted, facts, profile, w.plan, w.groups, ws,
    difference w.witnesses ws, reused, direct⟩

end PositiveWatch
end Ebo.Rdf
