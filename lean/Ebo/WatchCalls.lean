import Ebo.Value
import Ebo.Infer

/-! A watch can expose whether another consumer already computed a revision
delta. The pure evaluator only answers for a fresh watch, a fresh inline edit
or a named edit with a single direct advance site. -/

namespace Ebo.WatchCalls

private def advancing := "urn:ebo:std:rdf#advance"

private def children : Expr → List Expr
  | .member e _ | .step e _ _ | .not e | .neg e | .lam _ e => [e]
  | .spreadCall f _ source => [f, source]
  | .call f args | .items f args => f :: args
  | .index e k | .bin _ e k | .typed e k | .each _ e k | .check _ e k => [e, k]
  | .ite c a b => [c, a, b]
  | .block ds e => e :: ds.map (·.2)
  | .exports ds _ => ds.map (·.2)
  | .list es | .tuple es | .pattern _ es | .other _ _ es => es
  | .record fs => fs.map (·.2)
  | .int _ | .decimal _ | .str _ | .bool _ | .iri _ | .name _ | .std _
  | .variable _ | .term _ | .graph _ | .dataset _ => []

/-- An alias, nested call or overly deep expression prevents us from ruling
out a second consumer of the same cached delta. -/
private def separate : Nat → Expr → Bool
  | 0, _ => false
  | fuel + 1, e => match e with
    | .std s => s != advancing
    | _ => (children e).all (separate fuel)

private def edit : Expr → Option (Nat × Bool × Rdf.Graph)
  | .call (.std "urn:ebo:std:rdf#add") [.name parent, .graph delta] =>
    some (parent, true, delta)
  | .call (.std "urn:ebo:std:rdf#remove") [.name parent, .graph delta] =>
    some (parent, false, delta)
  | _ => none

private def namedTarget : Expr → Option Nat
  | .call (.std "urn:ebo:std:rdf#advance") [.name _, .name id] => some id
  | _ => none

private def simpleSite (defs : List (Nat × Expr)) : Expr → Bool
  | .call (.std "urn:ebo:std:rdf#advance") [.name _, .name id] =>
    ((defs.lookup id).bind edit).isSome
  | .call (.std "urn:ebo:std:rdf#advance") [.name _, destination] => (edit destination).isSome
  | e => separate 128 e

/-- Keep ordinary environments unchanged. For an exclusive edit chain,
record only its destination IDs, never the values of any future edits. -/
private def metadata (defs : List (Nat × Expr)) (results : List (String × Expr))
    (statements : List Expr) : Env :=
  let targets := defs.filterMap fun d => namedTarget d.2
  bif targets.isEmpty then []
  else bif targets.eraseDups.length == targets.length &&
      defs.all (fun d => simpleSite defs d.2) &&
      results.all (fun r => separate 128 r.2) && statements.all (separate 128) then
    [.watchTargets targets]
  else []

def scope (defs : List (Nat × Expr)) (results : List (String × Expr))
    (statements : List Expr) : Env :=
  .defs defs :: metadata defs results statements

inductive Site where
  | initial (source : Option Nat) (groups : List String)
  | revision (parent : Nat) (id : Option Nat) (add : Bool) (delta : Rdf.Graph)

private def fresh : Expr → Bool
  | .call (.std "urn:ebo:std:rdf#snapshot(incremental)") [_, .bool true]
  | .call (.std "urn:ebo:std:rdf#snapshot(complete,incremental)") [_, _, .bool true]
  | .call (.std "urn:ebo:std:rdf#snapshot(incremental,infer)") [_, .bool true, _]
  | .call (.std "urn:ebo:std:rdf#snapshot(complete,incremental,infer)") [_, _, .bool true, _] => true
  | _ => false

private def byNames : Expr → Option (List String)
  | .variable n => some [n]
  | .list es => es.mapM fun e => match e with
    | .variable n => some n
    | _ => none
  | _ => none

private def construction (defs : List (Nat × Expr)) (source query : Expr)
    (groups : List String) : Option (Site × List Expr) := do
  let id ← match source with
    | .name n => do
      let e ← defs.lookup n
      guard (fresh e)
      pure (some n)
    | _ => do
      guard (fresh source)
      pure none
  return (.initial id groups, [source, query])

private def withScope (defs : List (Nat × Expr)) (targets : List Nat) :
    String → List Expr → Option (Site × List Expr)
  | "urn:ebo:std:rdf#watch", [source, query] => construction defs source query []
  | "urn:ebo:std:rdf#watch(by)", [source, query, names] => do
    construction defs source query (← byNames names)
  | "urn:ebo:std:rdf#advance", [.name prior, .name id] => do
    guard (targets.contains id)
    let (parent, add, delta) ← (defs.lookup id).bind edit
    return (.revision parent (some id) add delta, [.name prior, .name id])
  | "urn:ebo:std:rdf#advance", [.name prior, destination] => do
    let (parent, add, delta) ← edit destination
    return (.revision parent none add delta, [.name prior, destination])
  | _, _ => none

def site (env : Env) (iri : String) (args : List Expr) : Option (Site × List Expr) :=
  bif iri == advancing || iri == "urn:ebo:std:rdf#watch" || iri == "urn:ebo:std:rdf#watch(by)" then
    match env with
    | [.defs ds] => withScope ds [] iri args
    | [.defs ds, .watchTargets targets] => withScope ds targets iri args
    | _ => none
  else none

def evaluate (s : Site) (args : List Value) : Reply :=
  let result : Option Rdf.PositiveWatch := match s, args with
    | .initial id groups, [.materialized v, .pattern p] =>
      bif v.incremental then
        Rdf.PositiveWatch.start id v.asserted v.facts v.profile p groups
      else none
    | .revision parent id add delta, [.watch w, .materialized v] =>
      bif v.incremental then
        w.advance parent id add delta v.asserted v.facts v.profile
      else none
    | _, _ => none
  match result with
  | some w => .value (.watch w)
  | none => .ask

/-- Collection keys are lists even when they have just one column.
Only stable IRI cells occur in public keys of the supported watches. -/
private def changeKeys (keys : List Rdf.Key) : Reply :=
  let rows : Option (List Value) := keys.mapM fun key => do
    let cells ← key.mapM fun t => match t with
      | .iri s => some (Value.iri s)
      | _ => none
    return Value.list cells
  match rows with
  | some xs => .value (.list xs)
  | none => .ask

/-- The complete watchChanges record also contains the runtime view identity.
The reflected program has no source location or instance identity. Keep that
field and the full record opaque. Flat positive plans have neither explicit
refusals nor outstanding signature obligations. -/
def changeField (name : String) : Value → Reply
  | .watch w => match name with
    | "added" => changeKeys w.changes.added
    | "removed" => changeKeys w.changes.removed
    | "evidence" => changeKeys w.changes.evidence
    | "reasons" => .value (.list [])
    | "insertedWitnesses" => .value (.int w.changes.inserted)
    | "deletedWitnesses" => .value (.int w.changes.deleted)
    | "strategy" => .value (.str "positive")
    | "incomplete" => .value (.bool false)
    | _ => .ask
  | _ => .ask

private def typeIri := "http://www.w3.org/1999/02/22-rdf-syntax-ns#type"
private def subclassIri := "http://www.w3.org/2000/01/rdf-schema#subClassOf"

/-- Re-saturate the same assertion source as View::rebuilt. Each assertion
retains its origins because rebuilding shares the source data. For subclass
require every derived fact to have a unique direct rdfs9 proof from assertions,
disjoint from the asserted facts. This makes the full support graph recoverable
from the source and prevents a matching fact count from hiding other proofs. -/
def cleanGraph (w : Rdf.PositiveWatch) : Option Rdf.Graph := do
  guard (w.asserted.length ≤ 128 ∧ w.facts.length ≤ 128)
  guard (w.asserted.distinct = w.asserted ∧ w.facts.distinct = w.facts)
  if w.profile == "infer:none" then
    guard (w.directSupports = 0)
    guard (w.asserted.same w.facts)
    return w.asserted
  guard (w.profile = "infer:subclass")
  let types := w.asserted.filter fun t => t.p == typeIri
  let subs := w.asserted.filter fun t => t.p == subclassIri
  let heads : Rdf.Graph := types.flatMap fun t => subs.filterMap fun s =>
    if t.o = s.s then some (Rdf.Triple.mk t.s typeIri s.o) else none
  guard (heads.length ≤ 128 ∧ heads.length = w.directSupports)
  guard (heads.eraseDups.length = heads.length)
  guard (heads.all fun t => decide (t ∉ w.asserted) &&
    subs.all (fun s => decide (t.o ≠ s.s)))
  let .inr g := Infer.closure Infer.subclass 3 w.asserted 0 | none
  guard (Rdf.Graph.same (w.asserted ++ heads) g && Rdf.Graph.same g w.facts)
  return g

/-- Give every body occurrence its own additional columns for every slot,
including private variables, in structural order. The extra names cannot
be ordinary query variables. A join still uses exactly the shared public
columns. Projection keeps all additional columns for proof comparison. -/
private def expanded : Nat → String → Rdf.Plan → Option (Rdf.Plan × List String)
  | 0, _, _ => none
  | fuel + 1, path, plan => match plan with
    | .body p => do
      guard (p.slotNames.length = p.count ∧ p.slotNames.eraseDups.length = p.count)
      guard (p.slotNames.all (fun s => s.startsWith "?"))
      guard (p.columns.all (· ∈ p.slotNames))
      guard (p.slots = p.columns.map p.slotNames.idxOf)
      let slots := List.range p.count
      guard (slots.all fun i => p.atoms.any fun a =>
        decide (a.s = .var i ∨ a.o = .var i))
      let trace := slots.map fun i => path ++ toString i
      let full := { p with columns := p.columns ++ trace, slots := p.slots ++ slots }
      return (.body full, trace)
    | .project names q => do
      guard (names.all (· ∈ q.columns))
      let (body, trace) ← expanded fuel path q
      return (.project (names ++ trace) body, trace)
    | .join a b => do
      let (left, xs) ← expanded fuel (path ++ "L") a
      let (right, ys) ← expanded fuel (path ++ "R") b
      let trace := xs ++ ys
      guard (trace.length ≤ 128)
      return (.project (plan.columns ++ trace) (.join left right), trace)
    | _ => none

/-- A slot vector determines each grounded triple at each atom site. The
program, slot names, source origins and unique supports stay fixed. Thus
comparing complete assignments also compares the hidden positive evidence.
The only negative reason on this fragment is the implicit missing key. -/
private def evidenceAgrees (w : Rdf.PositiveWatch) (g : Rdf.Graph) : Option Unit := do
  -- Bound every intermediate before invoking the ordinary recursive matcher.
  let _ ← Rdf.PositiveWatch.start w.source w.asserted g w.profile w.plan w.groups
  let (full, trace) ← expanded 16 "slot" w.plan
  guard (full.predicates = w.plan.predicates)
  let table := full.rows g
  guard (table.columns = w.plan.columns ++ trace)
  let width := w.plan.columns.length
  guard (table.bag.all fun k => decide (k.length = width + trace.length))
  let fresh := table.bag.map fun k => Rdf.WatchWitness.mk (k.take width) (k.drop width)
  guard (fresh.length = w.witnesses.length ∧ fresh.eraseDups.length = fresh.length)
  guard (fresh.all (· ∈ w.witnesses) && w.witnesses.all (· ∈ fresh))

/-- Compare grouped counts on distinct public keys and compare the entire
bag separately, so that every public key keeps its own multiplicity. -/
def verify (w : Rdf.PositiveWatch) : Reply :=
  match cleanGraph w with
  | none => .ask
  | some g => match evidenceAgrees w g with
    | none => .ask
    | some () =>
      let expected := w.plan.rows g
      let grouped := Rdf.Rows.project w.groups ⟨expected.columns, expected.keys, [], .missing⟩
      let counts := grouped.keys.map fun k =>
        (k, (grouped.bag.filter fun j => decide (j = k)).length)
      if expected.columns = w.rows.columns ∧ expected.keys = w.rows.keys ∧
          Rdf.sorted expected.bag = Rdf.sorted w.rows.bag ∧ counts = w.counts then
        .value (.bool true)
      else .ask

/-- A successful verification entails agreement with ordinary evaluation
on the independently saturated graph, including per-key multiplicities. -/
theorem verify_rows {w : Rdf.PositiveWatch} (h : verify w = .value (.bool true)) :
    ∃ g, cleanGraph w = some g ∧ (w.plan.rows g).keys = w.rows.keys ∧
      Rdf.sorted (w.plan.rows g).bag = Rdf.sorted w.rows.bag := by
  cases hg : cleanGraph w with
  | none => simp [verify, hg] at h
  | some g =>
    cases he : evidenceAgrees w g with
    | none => simp [verify, hg, he] at h
    | some u =>
      cases u
      simp only [verify, hg, he] at h
      split at h
      · rename_i ok
        exact ⟨g, rfl, ok.2.1, ok.2.2.1⟩
      · contradiction

end Ebo.WatchCalls
