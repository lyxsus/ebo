/-
RDF observations on a decoded dataset. Start from the catalogue, since
an assertion stream cannot reconstruct an empty named graph.
-/
import Ebo.Value

namespace Ebo

/-- Row fields are RDF terms. Only IRIs become ordinary program values. -/
def rowValue : Rdf.Term → Value
  | .iri s => .iri s
  | t => .term t

def nullValue : Value := .std "urn:ebo:json:null"

/-- Removing repeated witnesses keeps exactly one copy of each endpoint. -/
theorem dedup_witnesses (xs : List Rdf.Term) :
    ∀ acc : List Rdf.Term, acc.Nodup →
      (List.eraseDups.loop xs acc).Nodup ∧
      ∀ t, t ∈ List.eraseDups.loop xs acc ↔ t ∈ acc ∨ t ∈ xs := by
  induction xs with
  | nil => intro acc d; simp [List.eraseDups.loop, (List.reverse_perm acc).symm.nodup d]
  | cons x xs ih =>
    intro acc d
    by_cases m : x ∈ acc
    · rw [List.eraseDups.loop, show acc.elem x = true by simpa using m]
      refine ⟨(ih acc d).1, fun t => ?_⟩
      rw [(ih acc d).2, List.mem_cons]
      exact ⟨fun h => h.imp_right Or.inr, fun h =>
        h.elim Or.inl fun e => e.elim (fun eq => Or.inl (eq ▸ m)) Or.inr⟩
    · rw [List.eraseDups.loop, show acc.elem x = false by simpa using m]
      have next := ih (x :: acc) (List.nodup_cons.mpr ⟨m, d⟩)
      exact ⟨next.1, fun t => by simp only [next.2, List.mem_cons, or_assoc, or_left_comm]⟩

namespace Inventory
open Rdf

/-- Repeated declarations share one entry, in first declaration order. -/
def headers (d : Dataset) : List (Option Term) :=
  none :: d.names.eraseDups.map some

private theorem named_nodup (xs : List Term) (h : xs.Nodup) :
    (xs.map some).Nodup := by
  induction xs with
  | nil => exact .nil
  | cons x xs ih =>
    obtain ⟨absent, tail⟩ := List.nodup_cons.mp h
    refine List.nodup_cons.mpr ⟨?_, ih tail⟩
    intro m
    obtain ⟨y, mem, eq⟩ := List.mem_map.mp m
    exact absent (Option.some.inj eq ▸ mem)

theorem headers_nodup (d : Dataset) : (headers d).Nodup :=
  List.nodup_cons.mpr ⟨by simp, named_nodup _ (dedup_witnesses d.names [] .nil).1⟩

theorem named_iff (d : Dataset) (n : Term) :
    some n ∈ headers d ↔ n ∈ d.names := by
  simp [headers, List.eraseDups, (dedup_witnesses d.names [] .nil).2]

theorem named_rename {f : Blank → Blank} (inj : Rdf.Injective f) (d : Dataset) (name : Term) :
    some (name.rename f) ∈ headers (d.rename f) ↔ some name ∈ headers d := by
  have renamed : (d.rename f).names = d.names.map (Term.rename f) := by
    simp [Dataset.rename, Dataset.names, List.map_map, Function.comp_def]
  rw [named_iff, named_iff, renamed, List.mem_map]
  exact ⟨fun ⟨t, mem, eq⟩ => (Term.rename_injective inj eq) ▸ mem,
    fun mem => ⟨name, mem, rfl⟩⟩

theorem named_merge (d e : Dataset) (n : Term) :
    some n ∈ headers (d.merge e) ↔ some n ∈ headers d ∨ some n ∈ headers e := by
  simp only [named_iff, Dataset.merge, Dataset.names, List.map_append, List.mem_append]

/-- Traversed only at the headers in the catalogue. -/
def selection (d : Dataset) : Option Term → Graph
  | none => d.default.distinct
  | some n => ((d.graph n).getD []).distinct

def entries (d : Dataset) : List (Option Term × Graph) :=
  (headers d).map fun n => (n, selection d n)

theorem entry_keys (d : Dataset) : (entries d).map Prod.fst = headers d := by
  simp [entries, List.map_map, Function.comp_def]

theorem entries_unique (d : Dataset) : ((entries d).map Prod.fst).Nodup := by
  rw [entry_keys]
  exact headers_nodup d

theorem entry_iff (d : Dataset) (n : Option Term) (g : Graph) :
    (n, g) ∈ entries d ↔ n ∈ headers d ∧ selection d n = g := by
  constructor
  · intro h
    obtain ⟨name, mem, eq⟩ := List.mem_map.mp h
    cases eq
    exact ⟨mem, rfl⟩
  · rintro ⟨mem, rfl⟩
    exact List.mem_map.mpr ⟨n, mem, rfl⟩

theorem default_first (d : Dataset) :
    (entries d).head? = some (none, d.default.distinct) := rfl

theorem empty_present {d : Dataset} {n : Term} (h : d.graph n = some []) :
    (some n, []) ∈ entries d := by
  have mem : n ∈ d.names := by
    by_cases m : n ∈ d.names
    · exact m
    · simp [Dataset.graph, m] at h
  exact (entry_iff _ _ _).mpr ⟨(named_iff _ _).mpr mem, by simp [selection, h, Graph.distinct]⟩

/-- Blocks can repeat triples. A quotation inside an object adds no row. -/
theorem selection_exact (d : Dataset) (n : Option Term) (g : Graph)
    (present : (n, g) ∈ entries d) :
    g.Nodup ∧ ∀ t : Triple, t ∈ g ↔
      match n with
      | none => t ∈ d.default
      | some name => ∃ block, (name, block) ∈ d.named ∧ t ∈ block := by
  obtain ⟨mem, rfl⟩ := (entry_iff _ _ _).mp present
  cases n with
  | none => exact ⟨d.default.nodup_distinct, d.default.distinct_same⟩
  | some name =>
    have valid := (named_iff d name).mp mem
    obtain ⟨rows, found⟩ : ∃ rows, d.graph name = some rows := by
      unfold Dataset.graph
      rw [if_pos valid]
      exact ⟨_, rfl⟩
    simp only [selection, found, Option.getD_some]
    exact ⟨rows.nodup_distinct, fun t =>
      (rows.distinct_same t).trans (Dataset.mem_graph found t)⟩

/-- Record fields are stored in key order. A name must be a resource. -/
def entryValue : Option Term × Graph → Option Value
  | (none, g) => some (.record [("graph", .graph g), ("kind", .str "default"), ("name", nullValue)])
  | (some (.iri i), g) =>
    some (.record [("graph", .graph g), ("kind", .str "iri"), ("name", .iri i)])
  | (some (.blank b), g) =>
    some (.record [("graph", .graph g), ("kind", .str "blank"), ("name", .term (.blank b))])
  | _ => none

/-- Denotation after admission. File assumptions omit native source lengths,
so this is not unconditional evaluator dispatch. -/
def graphEntries (d : Dataset) : Option Value :=
  Value.list <$> (entries d).mapM entryValue

def directionValue : Option Direction → Value
  | none => nullValue
  | some .ltr => .str "ltr"
  | some .rtl => .str "rtl"

def langDatatype (dir : Option Direction) : String :=
  "http://www.w3.org/1999/02/22-rdf-syntax-ns#" ++
    (if dir.isSome then "dirLangString" else "langString")

/-- One layer only. Children are native typed values. The lexical spelling
never passes through a numeric conversion or Unicode normalization. -/
def components : Term → Value
  | .iri i => .record [("kind", .str "iri"), ("value", .iri i)]
  | .blank b => .record [("kind", .str "blank"), ("value", .term (.blank b))]
  | .literal (.typed s d) => .record [("datatype", .iri d), ("direction", nullValue),
      ("kind", .str "literal"), ("language", nullValue), ("lexical", .str s)]
  | .literal (.tagged s l dir) => .record [("datatype", .iri (langDatatype dir)),
      ("direction", directionValue dir), ("kind", .str "literal"), ("language", .str l),
      ("lexical", .str s)]
  | .quoted s p o => .record [("kind", .str "triple"), ("object", rowValue o),
      ("predicate", .iri p), ("subject", rowValue s)]

theorem row_roundtrip (t : Term) : (rowValue t).asTerm = some t := by cases t <;> rfl

theorem quoted_children (s : Term) (p : String) (o : Term) :
    components (.quoted s p o) = .record [("kind", .str "triple"), ("object", rowValue o),
      ("predicate", .iri p), ("subject", rowValue s)] ∧
    (rowValue s).asTerm = some s ∧ (Value.iri p).asTerm = some (.iri p) ∧
    (rowValue o).asTerm = some o :=
  ⟨rfl, row_roundtrip s, rfl, row_roundtrip o⟩

private theorem direction_injective {x y : Option Direction}
    (h : directionValue x = directionValue y) : x = y := by
  cases x with
  | none => cases y with
    | none => rfl
    | some b => cases b <;> simp [directionValue, nullValue] at h
  | some a =>
    cases y with
    | none => cases a <;> simp [directionValue, nullValue] at h
    | some b => cases a <;> cases b <;> simp_all [directionValue]

theorem literal_injective {x y : Literal}
    (h : components (.literal x) = components (.literal y)) : x = y := by
  cases x <;> cases y <;> simp [components, nullValue] at h ⊢
  · exact ⟨h.2, h.1⟩
  · exact ⟨h.2.2.2, h.2.2.1, direction_injective h.2.1⟩

inductive Side where
  | subject | predicate | object

def follow : List Side → Term → Option Term
  | [], t => some t
  | .subject :: rest, .quoted s _ _ => follow rest s
  | .predicate :: rest, .quoted _ p _ => follow rest (.iri p)
  | .object :: rest, .quoted _ _ o => follow rest o
  | _ :: _, _ => none

theorem follow_rename (f : Blank → Blank) (path : List Side) (t : Term) :
    follow path (t.rename f) = (follow path t).map (Term.rename f) := by
  induction path generalizing t with
  | nil => rfl
  | cons side path ih =>
    cases t with
    | quoted s p o =>
      cases side with
      | subject => exact ih s
      | predicate => exact ih (.iri p)
      | object => exact ih o
    | _ => cases side <;> rfl

/-- One injective map for both the graph name and the nested endpoint.
A rebound name cannot be repaired by renaming only the header. -/
theorem binding_iff {f : Blank → Blank} (inj : Rdf.Injective f)
    (path : List Side) (t name : Term) :
    follow path (t.rename f) = some (name.rename f) ↔ follow path t = some name := by
  rw [follow_rename]
  cases follow path t with
  | none => simp
  | some endpoint =>
    simp only [Option.map_some', Option.some.injEq]
    exact ⟨Term.rename_injective inj, congrArg (Term.rename f)⟩

/-- Dataset equivalence preserves presence, even when both selections
would have no triples. This is a consequence of the catalogue in Same. -/
theorem same_headers {d e : Dataset} (eq : d.Same e) (name : Term) :
    some name ∈ headers d ↔ some name ∈ headers e := by
  rw [named_iff, named_iff]
  have atName := eq.2 name
  by_cases left : name ∈ d.names <;> by_cases right : name ∈ e.names <;>
    simp [Dataset.graph, left, right] at atName ⊢

theorem same_selections {d e : Dataset} (eq : d.Same e) (name : Option Term) :
    (selection d name).Same (selection e name) := by
  have distinct : ∀ {g h : Graph}, g.Same h → g.distinct.Same h.distinct :=
    fun {g h} agree t => (g.distinct_same t).trans ((agree t).trans (h.distinct_same t).symm)
  cases name with
  | none => exact distinct eq.1
  | some n =>
    have atName := eq.2 n
    simp only [selection]
    apply distinct
    cases a : d.graph n <;> cases b : e.graph n <;> rw [a, b] at atName
    · exact Graph.Same.refl _
    · exact False.elim atName
    · exact False.elim atName
    · exact atName

/-- A single witness must explain all headers, every selected graph
and all endpoint bindings at once. Per-graph witnesses are insufficient. -/
theorem common_witness {d e : Dataset} (iso : d.Isomorphic e) :
    ∃ f g : Blank → Blank, Inverse f g ∧
      (∀ n : Term, some n ∈ headers d ↔ some (n.rename f) ∈ headers e) ∧
      (∀ n, (selection (d.rename f) n).Same (selection e n)) ∧
      (∀ (path : List Side) (t name : Term), follow path (t.rename f) = some (name.rename f) ↔
        follow path t = some name) := by
  obtain ⟨f, g, inv, eq⟩ := iso
  exact ⟨f, g, inv, fun n =>
    (named_rename inv.injective d n).symm.trans (same_headers eq (n.rename f)),
    same_selections eq, binding_iff inv.injective⟩

/-- A single missing IRI suffices to refute equivalence, irrespective
of the asserted triple counts or the size of the blank search. -/
theorem missing_iri {d e : Dataset} {iri : String}
    (present : Term.iri iri ∈ d.names) (absent : Term.iri iri ∉ e.names) :
    ¬d.Isomorphic e := by
  intro h
  obtain ⟨f, _, _, names, _⟩ := common_witness h
  exact absent ((named_iff e (.iri iri)).mp
    ((names (.iri iri)).mp ((named_iff d (.iri iri)).mpr present)))

theorem distinct_scopes {a b : Blank} (different : a.scope ≠ b.scope) :
    Term.blank a ≠ Term.blank b :=
  fun eq => different (congrArg Blank.scope (Term.blank.inj eq))

/-- Restrict the concrete call to a small canonical grammar. A source
blank carries no native label length in the symbolic input. A quoted
child must independently meet these same restrictions. -/
private def shortIri (s : String) : Bool :=
  decide (s.utf8ByteSize ≤ 512) &&
    (s.startsWith "urn:" || s.startsWith "http://" || s.startsWith "https://") &&
    s.toList.all fun c => c.isAlpha || c.isDigit || ":/-._~#".toList.contains c

private def admissible : Nat → Term → Bool
  | _, .iri i => shortIri i
  | _, .blank _ => false
  | _, .literal (.typed s d) =>
    decide (s.utf8ByteSize ≤ 512) && shortIri d &&
      d != langDatatype none && d != langDatatype (some .ltr)
  | _, .literal (.tagged s l _) =>
    decide (s.utf8ByteSize ≤ 512 ∧ 2 ≤ l.length ∧ l.length ≤ 3) &&
      l.toList.all (fun c => decide (97 ≤ c.toNat ∧ c.toNat ≤ 122))
  | depth + 1, .quoted (.iri i) p o => shortIri i && shortIri p && admissible depth o
  | _, .quoted .. => false

/-- Four quote levels and 512 bytes per field keep even the escaped
spelling below the native 65536-byte limit. Inputs are decoded terms. -/
def termComponents (v : Value) : Reply :=
  match v.asTerm with
  | some t => bif admissible 4 t then .value (components t) else .ask
  | none => .ask

theorem blank_without_label (b : Blank) :
    termComponents (.term (.blank b)) = .ask := rfl

/-! ### Per-call admission after decoding

The caller supplies byte counts. Ordinal blank IDs carry identity only.
Fuel is the amount remaining after ordinary call costs. These rules
do not model aggregate graph-program boundary transfers. -/
namespace Admission

abbrev LabelBytes := Blank → Option Nat

/-- Include the seven bytes of " graph " for every selected source.
DEFAULT is seven bytes. The other labels carry angle brackets or "_:". -/
def suffixBytes (sizes : LabelBytes) : Option Term → Option Nat
  | none => some 14
  | some (.iri i) => some (9 + i.utf8ByteSize)
  | some (.blank b) => (fun n => 9 + n) <$> sizes b
  | _ => none

def selectedBytes (d : Dataset) (source : Option Nat) (sizes : LabelBytes) :
    Option Nat :=
  match source with
  | none => none
  | some n =>
    let add := fun (xs : List Nat) => n * (headers d).length + xs.sum
    add <$> (headers d).mapM (suffixBytes sizes)

theorem default_bytes (g : Graph) (n : Nat) (sizes : LabelBytes) :
    selectedBytes ⟨g, []⟩ (some n) sizes = some (n + 14) := by
  change some (n * 1 + (14 + 0)) = _
  simp

theorem empty_blank_bytes (g : Graph) (b : Blank) (n m : Nat) (sizes : LabelBytes)
    (h : sizes b = some m) :
    selectedBytes ⟨g, [(.blank b, [])]⟩ (some n) sizes =
      some (n * 2 + (14 + (9 + m))) := by
  change ((fun xs : List Nat => n * 2 + xs.sum) <$>
    [none, some (Term.blank b)].mapM (suffixBytes sizes)) = _
  simp [suffixBytes, h]

/-- A direct call has no fuel counter. A reflected call may use the
last unit of fuel, but may never silently saturate a subtraction. -/
def reserve (fuel : Option Nat) (cost : Nat) : Option (Option Nat) :=
  match fuel with
  | none => some none
  | some n => if cost ≤ n then some (some (n - cost)) else none

theorem reserve_iff (before after cost : Nat) :
    reserve (some before) cost = some (some after) ↔ before = after + cost := by
  by_cases fits : cost ≤ before
  · simp only [reserve, if_pos fits, Option.some.injEq]
    omega
  · have impossible : before ≠ after + cost := by omega
    simp [reserve, fits, impossible]

def charge (d : Dataset) : Nat := (headers d).length + d.tripleCount

def project (d : Dataset) (source : Option Nat) (sizes : LabelBytes)
    (fuel : Option Nat) : Option (Value × Option Nat) :=
  if (headers d).length > 16384 ∨ d.tripleCount > 16384 then none else
  match reserve fuel (charge d) with
  | none => none
  | some left =>
    match selectedBytes d source sizes with
    | none => none
    | some bytes =>
      if bytes > 1048576 then none else
      match graphEntries d with
      | some v => some (v, left)
      | none => none

theorem missing_source (d : Dataset) (sizes : LabelBytes) (fuel : Option Nat) :
    project d none sizes fuel = none := by
  unfold project
  split
  · rfl
  · cases reserve fuel (charge d) <;> rfl

theorem project_iff (d : Dataset) (source : Option Nat) (sizes : LabelBytes)
    (fuel rest : Option Nat) (v : Value) :
    project d source sizes fuel = some (v, rest) ↔
      (headers d).length ≤ 16384 ∧ d.tripleCount ≤ 16384 ∧
      reserve fuel (charge d) = some rest ∧
      (∃ bytes, selectedBytes d source sizes = some bytes ∧ bytes ≤ 1048576) ∧
      graphEntries d = some v := by
  by_cases hc : (headers d).length > 16384
  · simp [project, hc, Nat.not_le.mpr hc]
  by_cases tc : d.tripleCount > 16384
  · simp [project, tc, Nat.not_le.mpr tc]
  cases hr : reserve fuel (charge d) with
  | none => simp [project, hc, tc, hr]
  | some left =>
    cases hb : selectedBytes d source sizes with
    | none => simp [project, hc, tc, hr, hb]
    | some bytes =>
      by_cases full : bytes > 1048576
      · simp [project, hc, tc, hr, hb, full, Nat.not_le.mpr full]
      cases hv : graphEntries d <;>
        simp [project, hc, tc, hr, hb, full, hv, Nat.le_of_not_gt hc,
          Nat.le_of_not_gt tc, Nat.le_of_not_gt full, and_comm]

/-- Ground.text() for an IRI is its raw IRI. For other terms it is
the canonical RDF spelling, including escapes and quote delimiters. -/
def blocks (bytes : Nat) : Nat := (bytes + 63) / 64

theorem blocks_cover (bytes : Nat) :
    bytes ≤ blocks bytes * 64 ∧ blocks bytes * 64 < bytes + 64 := by
  unfold blocks
  omega

/-- Conditional on successful RDF decoding of precisely this spelling. -/
def decoded (t : Term) (size fuel : Option Nat) : Option (Value × Option Nat) :=
  match size with
  | none => none
  | some bytes =>
    if bytes > 65536 then none else
    match reserve fuel (blocks bytes) with
    | none => none
    | some left => some (components t, left)

theorem decoded_iff (t : Term) (bytes before after : Nat) (v : Value) :
    decoded t (some bytes) (some before) = some (v, some after) ↔
      bytes ≤ 65536 ∧ before = after + blocks bytes ∧ components t = v := by
  rw [← reserve_iff]
  by_cases large : bytes > 65536
  · simp [decoded, large, Nat.not_le.mpr large]
  cases hr : reserve (some before) (blocks bytes) <;>
    simp [decoded, large, Nat.le_of_not_gt large, hr, and_comm]

end Admission

end Inventory
end Ebo
