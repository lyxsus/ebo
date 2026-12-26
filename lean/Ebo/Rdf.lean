/-
RDF as Ebo's data reader keeps it (docs/data.md, crates/ebo-data).

* Two terms are equal when their spellings are: `"01"^^xsd:integer` and
  `"1"^^xsd:integer` differ. Nothing is normalized except the letter case of a
  language tag, which the reader lowers before a term gets here.
* A plain string is a literal of type `xsd:string`.
* A blank node is its scope and its number in that scope. Labels do not matter
  outside the file or graph literal that uses them.
* A graph is a set of triples. A list stands for it, and order and repeats in
  the list mean nothing (`Graph.Same`).
* A dataset has one default graph and a catalogue of named graphs. An empty
  named graph is part of it.
* Quoted triples are terms. Quoting a triple does not assert it.
-/
namespace Ebo.Rdf

inductive Direction where
  | ltr | rtl
  deriving DecidableEq, Repr

inductive Literal where
  | typed (text datatype : String)
  | tagged (text language : String) (direction : Option Direction)
  deriving DecidableEq, Repr

/-- Where a blank node was read, and which of that place's nodes it is. -/
structure Blank where
  scope : Nat
  number : Nat
  deriving DecidableEq, Repr

inductive Term where
  | iri (s : String)
  | blank (b : Blank)
  | literal (l : Literal)
  /-- `<<(s p o)>>`. The predicate is an IRI. -/
  | quoted (s : Term) (p : String) (o : Term)
  deriving DecidableEq, Repr

structure Triple where
  s : Term
  p : String
  o : Term
  deriving DecidableEq, Repr

/-- Whether a term may be a subject or the name of a graph. -/
def Term.resource : Term → Bool
  | .iri _ | .blank _ => true
  | _ => false

/-- Whether every subject in a term, however deep, is an IRI or a blank node. -/
def Term.valid : Term → Bool
  | .quoted s _ o => s.resource && o.valid
  | _ => true

def Triple.valid (t : Triple) : Bool := t.s.resource && t.o.valid

abbrev Graph := List Triple

/-- The same set of triples. -/
def Graph.Same (g h : Graph) : Prop := ∀ t, t ∈ g ↔ t ∈ h

theorem Graph.Same.refl (g : Graph) : g.Same g := fun _ => .rfl
theorem Graph.Same.symm {g h : Graph} (e : g.Same h) : h.Same g := fun t => (e t).symm
theorem Graph.Same.trans {g h k : Graph} (e : g.Same h) (f : h.Same k) : g.Same k :=
  fun t => (e t).trans (f t)

def Graph.same (g h : Graph) : Bool := g.all (· ∈ h) && h.all (· ∈ g)

theorem Graph.same_iff {g h : Graph} : g.same h = true ↔ g.Same h := by
  simp only [Graph.same, Bool.and_eq_true, List.all_eq_true, decide_eq_true_eq, Graph.Same]
  exact ⟨fun ⟨a, b⟩ t => ⟨a t, b t⟩, fun h => ⟨fun t => (h t).1, fun t => (h t).2⟩⟩

def Graph.union (g h : Graph) : Graph := g ++ h.filter (· ∉ g)
def Graph.minus (g h : Graph) : Graph := g.filter (· ∉ h)
/-- Drop repeats and keep the first of each. -/
def Graph.distinct (g : Graph) : Graph := g.foldl (fun g t => g.union [t]) []

theorem Graph.mem_union {g h : Graph} {t : Triple} : t ∈ g.union h ↔ t ∈ g ∨ t ∈ h := by
  simp only [Graph.union, List.mem_append, List.mem_filter, decide_eq_true_eq]
  by_cases m : t ∈ g <;> simp [m]

theorem Graph.mem_minus {g h : Graph} {t : Triple} : t ∈ g.minus h ↔ t ∈ g ∧ t ∉ h := by
  simp [Graph.minus]

theorem Graph.nodup_union {g h : Graph} (a : g.Nodup) (b : h.Nodup) : (g.union h).Nodup := by
  refine List.pairwise_append.2 ⟨a, b.filter _, fun x xg y xh => ?_⟩
  rintro rfl
  simp only [List.mem_filter, decide_eq_true_eq] at xh
  exact xh.2 xg

private theorem distinct_go (g : Graph) : ∀ acc : Graph, acc.Nodup →
    (g.foldl (fun g t => g.union [t]) acc).Nodup ∧
    ∀ t, t ∈ g.foldl (fun g t => g.union [t]) acc ↔ t ∈ acc ∨ t ∈ g := by
  induction g with
  | nil => intro acc d; simp [d]
  | cons x g ih =>
    intro acc d
    have := ih (acc.union [x]) (Graph.nodup_union d (by simp))
    refine ⟨this.1, fun t => ?_⟩
    simp only [List.foldl_cons, this.2, Graph.mem_union, List.mem_cons, List.not_mem_nil, or_false,
      or_assoc]

theorem Graph.nodup_distinct (g : Graph) : g.distinct.Nodup :=
  (distinct_go g [] .nil).1

theorem Graph.distinct_same (g : Graph) : g.distinct.Same g := fun t => by
  simp [Graph.distinct, (distinct_go g [] .nil).2]

/-! ## Renaming blank nodes -/

def Term.rename (f : Blank → Blank) : Term → Term
  | .blank b => .blank (f b)
  | .quoted s p o => .quoted (s.rename f) p (o.rename f)
  | t => t

def Triple.rename (f : Blank → Blank) (t : Triple) : Triple :=
  ⟨t.s.rename f, t.p, t.o.rename f⟩

def Graph.rename (f : Blank → Blank) (g : Graph) : Graph := g.map (·.rename f)

/-- A renaming that never merges two blank nodes. -/
def Injective (f : Blank → Blank) : Prop := ∀ a b, f a = f b → a = b

theorem Term.rename_injective {f : Blank → Blank} (h : Injective f) :
    ∀ {a b : Term}, a.rename f = b.rename f → a = b
  | .iri _, b, e => by cases b <;> simp_all [Term.rename]
  | .literal _, b, e => by cases b <;> simp_all [Term.rename]
  | .blank x, b, e => by
    cases b <;> simp only [Term.rename, reduceCtorEq, Term.blank.injEq] at e ⊢
    exact h _ _ e
  | .quoted s p o, b, e => by
    cases b <;> simp only [Term.rename, reduceCtorEq, Term.quoted.injEq] at e ⊢
    exact ⟨rename_injective h e.1, e.2.1, rename_injective h e.2.2⟩

theorem Triple.rename_injective {f : Blank → Blank} (h : Injective f) {a b : Triple}
    (e : a.rename f = b.rename f) : a = b := by
  cases a; cases b
  simp only [Triple.rename, Triple.mk.injEq] at e ⊢
  exact ⟨Term.rename_injective h e.1, e.2.1, Term.rename_injective h e.2.2⟩

theorem Term.rename_comp (f g : Blank → Blank) : ∀ t : Term,
    (t.rename f).rename g = t.rename (fun b => g (f b))
  | .iri _ | .literal _ | .blank _ => rfl
  | .quoted s p o => by simp only [Term.rename, rename_comp f g s, rename_comp f g o]

theorem Triple.rename_comp (f g : Blank → Blank) (t : Triple) :
    (t.rename f).rename g = t.rename (fun b => g (f b)) := by
  simp only [Triple.rename, Term.rename_comp]

/-- `f` and `g` undo each other. -/
structure Inverse (f g : Blank → Blank) : Prop where
  left : ∀ b, g (f b) = b
  right : ∀ b, f (g b) = b

theorem Inverse.injective {f g : Blank → Blank} (h : Inverse f g) : Injective f :=
  fun a b e => by rw [← h.left a, e, h.left b]

theorem Term.rename_id {f : Blank → Blank} (h : ∀ b, f b = b) : ∀ t : Term, t.rename f = t
  | .iri _ | .literal _ => rfl
  | .blank b => by simp only [Term.rename, h]
  | .quoted s p o => by simp only [Term.rename, rename_id h s, rename_id h o]

theorem Triple.rename_id {f : Blank → Blank} (h : ∀ b, f b = b) (t : Triple) : t.rename f = t := by
  simp only [Triple.rename, Term.rename_id h]

/-- Two graphs that differ only in the identity of their blank nodes. Ebo's
`==` on graphs is `Same`, which is stricter. -/
def Graph.Isomorphic (g h : Graph) : Prop :=
  ∃ f f', Inverse f f' ∧ (g.rename f).Same h

theorem Graph.Isomorphic.refl (g : Graph) : g.Isomorphic g :=
  ⟨id, id, ⟨fun _ => rfl, fun _ => rfl⟩, fun t => by
    simp [Graph.rename, Triple.rename_id (f := id) fun _ => rfl]⟩

theorem Graph.Same.rename {g h : Graph} (f : Blank → Blank) (e : g.Same h) :
    (g.rename f).Same (h.rename f) := fun t => by
  simp only [Graph.rename, List.mem_map]
  exact ⟨fun ⟨a, m, r⟩ => ⟨a, (e a).1 m, r⟩, fun ⟨a, m, r⟩ => ⟨a, (e a).2 m, r⟩⟩

theorem Graph.rename_comp (f g : Blank → Blank) (k : Graph) :
    (k.rename f).rename g = k.rename (fun b => g (f b)) := by
  simp only [Graph.rename, List.map_map]
  exact List.map_congr_left fun t _ => Triple.rename_comp f g t

theorem Graph.rename_id {f : Blank → Blank} (h : ∀ b, f b = b) (g : Graph) : g.rename f = g := by
  simp only [Graph.rename]
  exact (List.map_congr_left fun t _ => Triple.rename_id h t).trans (List.map_id g)

theorem Graph.Isomorphic.symm {g h : Graph} : g.Isomorphic h → h.Isomorphic g
  | ⟨f, f', i, e⟩ => ⟨f', f, ⟨i.right, i.left⟩, by
    have := (e.rename f').symm
    rwa [Graph.rename_comp, Graph.rename_id i.left] at this⟩

theorem Graph.Isomorphic.trans {g h k : Graph} : g.Isomorphic h → h.Isomorphic k → g.Isomorphic k
  | ⟨f, f', i, e⟩, ⟨r, r', j, d⟩ =>
    ⟨fun b => r (f b), fun b => f' (r' b),
      ⟨fun b => by simp only [j.left, i.left], fun b => by simp only [i.right, j.right]⟩, by
      have := (e.rename r).trans d
      rwa [Graph.rename_comp] at this⟩

/-! ### A check of a given renaming -/

abbrev Pairs := List (Blank × Blank)

/-- Swap the two nodes of each pair, one pair after the other. Whatever the
pairs are, this merges no nodes. -/
def swap (a b x : Blank) : Blank := if x = a then b else if x = b then a else x

theorem swap_swap (a b x : Blank) : swap a b (swap a b x) = x := by
  unfold swap
  by_cases p : x = a
  · subst p; by_cases q : b = x <;> simp [q]
  · by_cases q : x = b
    · subst q; simp [p]
    · simp [p, q]

def Pairs.apply : Pairs → Blank → Blank
  | [], x => x
  | (a, b) :: rest, x => apply rest (swap a b x)

def Pairs.undo : Pairs → Blank → Blank
  | [], x => x
  | (a, b) :: rest, x => swap a b (undo rest x)

theorem Pairs.inverse : ∀ ps : Pairs, Inverse ps.apply ps.undo
  | [] => ⟨fun _ => rfl, fun _ => rfl⟩
  | (a, b) :: rest => ⟨
    fun x => by simp only [apply, undo, (inverse rest).left, swap_swap],
    fun x => by simp only [apply, undo, swap_swap, (inverse rest).right]⟩

/-- Check that renaming by `ps` turns one graph into the other. -/
def Graph.isomorphicBy (ps : Pairs) (g h : Graph) : Bool := (g.rename ps.apply).same h

theorem Graph.isomorphicBy_sound {ps : Pairs} {g h : Graph}
    (e : g.isomorphicBy ps h = true) : g.Isomorphic h :=
  ⟨ps.apply, ps.undo, ps.inverse, Graph.same_iff.1 e⟩

/-! ## Datasets -/

structure Dataset where
  default : Graph
  /-- Named graphs. A name may come more than once, and its blocks add up. -/
  named : List (Term × Graph)
  deriving Repr

def Dataset.names (d : Dataset) : List Term := d.named.map (·.1)

/-- A named graph, or nothing for a name that the dataset does not have. An
empty graph is something. -/
def Dataset.graph (d : Dataset) (name : Term) : Option Graph :=
  if name ∈ d.names then
    some ((d.named.filter (·.1 = name)).flatMap (·.2))
  else none

/-- Count graph/triple pairs. Equal triples in different graphs are distinct. -/
def Dataset.tripleCount (d : Dataset) : Nat :=
  d.default.distinct.length + (d.names.eraseDups.map fun name =>
    ((d.graph name).getD []).distinct.length).sum

def Term.blankIds : Term → List Blank
  | .blank b => [b]
  | .quoted s _ o => s.blankIds ++ o.blankIds
  | _ => []

/-- Graphs and embedded triples share a single scope in a dataset. -/
def Dataset.blankIds (d : Dataset) : List Blank :=
  let facts := d.default ++ d.named.flatMap (·.2)
  let ids := facts.flatMap fun t => t.s.blankIds ++ t.o.blankIds
  (d.names.flatMap Term.blankIds ++ ids).eraseDups

def Dataset.blankCount (d : Dataset) : Nat := d.blankIds.length

/-- The same default graph, the same names and the same graph for each. -/
def Dataset.Same (d e : Dataset) : Prop :=
  d.default.Same e.default ∧ ∀ name, match d.graph name, e.graph name with
    | some g, some h => g.Same h
    | none, none => True
    | _, _ => False

/-- Exact graph names and exact triples, independently of declaration order.
A name with an empty graph must still be present on both sides. -/
def Dataset.sameAt (d e : Dataset) (name : Term) : Bool :=
  match d.graph name, e.graph name with
  | some g, some h => g.same h
  | none, none => true
  | _, _ => false

def Dataset.same (d e : Dataset) : Bool :=
  d.default.same e.default && (d.names ++ e.names).all (d.sameAt e)

theorem Dataset.same_iff {d e : Dataset} : d.same e = true ↔ d.Same e := by
  simp only [Dataset.same, Bool.and_eq_true, Graph.same_iff, List.all_eq_true, Dataset.Same]
  constructor
  · rintro ⟨hd, h⟩
    refine ⟨hd, fun name => ?_⟩
    by_cases listed : name ∈ d.names ++ e.names
    · have eq := h name listed
      unfold Dataset.sameAt at eq
      cases a : d.graph name <;> cases b : e.graph name <;>
        simp [a, b, Graph.same_iff] at eq ⊢ <;> exact eq
    · simp only [List.mem_append, not_or] at listed
      simp [Dataset.graph, listed.1, listed.2]
  · rintro ⟨hd, h⟩
    refine ⟨hd, fun name _ => ?_⟩
    have eq := h name
    unfold Dataset.sameAt
    cases a : d.graph name <;> cases b : e.graph name <;>
      simp [a, b, Graph.same_iff] at eq ⊢ <;> exact eq

/-- One renaming for the whole dataset, because its graphs share their blank
nodes, also with the names of graphs. -/
def Dataset.rename (f : Blank → Blank) (d : Dataset) : Dataset :=
  ⟨d.default.rename f, d.named.map fun (n, g) => (n.rename f, g.rename f)⟩

def Dataset.Isomorphic (d e : Dataset) : Prop :=
  ∃ f f', Inverse f f' ∧ (d.rename f).Same e

/-- Both datasets together, as `|` on datasets computes it. -/
def Dataset.merge (d e : Dataset) : Dataset := ⟨d.default.union e.default, d.named ++ e.named⟩

theorem Dataset.mem_graph {d : Dataset} {name : Term} {g : Graph} (h : d.graph name = some g)
    (t : Triple) : t ∈ g ↔ ∃ k, (name, k) ∈ d.named ∧ t ∈ k := by
  unfold Dataset.graph at h
  split at h
  · cases h
    simp only [List.mem_flatMap, List.mem_filter, decide_eq_true_eq, Prod.exists]
    exact ⟨fun ⟨n, k, ⟨m, e⟩, i⟩ => ⟨k, e ▸ m, i⟩, fun ⟨k, m, i⟩ => ⟨name, k, ⟨m, rfl⟩, i⟩⟩
  · exact nomatch h

/-- A name is in the union exactly when one side has it. -/
theorem Dataset.graph_merge_isSome (d e : Dataset) (name : Term) :
    ((d.merge e).graph name).isSome = ((d.graph name).isSome || (e.graph name).isSome) := by
  simp only [Dataset.graph, Dataset.merge, Dataset.names, List.map_append, List.mem_append]
  by_cases a : name ∈ d.named.map (·.1) <;> by_cases b : name ∈ e.named.map (·.1) <;> simp [a, b]

/-! ## Text -/

private def hex (n : Nat) : Char := "0123456789ABCDEF".toList.getD (n % 16) '0'

/-- The escapes of N-Triples, as the runtime writes them. -/
def escaped (c : Char) : List Char :=
  match c.toNat with
  | 0x8 => ['\\', 'b'] | 0x9 => ['\\', 't'] | 0xA => ['\\', 'n'] | 0xC => ['\\', 'f']
  | 0xD => ['\\', 'r'] | 0x22 => ['\\', '"'] | 0x5C => ['\\', '\\']
  | n => if n ≤ 0x1F ∨ n = 0x7F ∨ n = 0xFFFE ∨ n = 0xFFFF then
      ['\\', 'u', hex (n / 4096), hex (n / 256), hex (n / 16), hex n]
    else [c]

def quote (s : String) : String := "\"" ++ ⟨s.toList.flatMap escaped⟩ ++ "\""

def xsd (name : String) : String := "http://www.w3.org/2001/XMLSchema#" ++ name

def Literal.text : Literal → String
  | .typed s d => if d = xsd "string" then quote s else quote s ++ "^^<" ++ d ++ ">"
  | .tagged s l none => quote s ++ "@" ++ l
  | .tagged s l (some .ltr) => quote s ++ "@" ++ l ++ "--ltr"
  | .tagged s l (some .rtl) => quote s ++ "@" ++ l ++ "--rtl"

def Term.text : Term → String
  | .iri s => "<" ++ s ++ ">"
  | .blank b => s!"_:b{b.scope}_{b.number}"
  | .literal l => l.text
  | .quoted s p o => "<<( " ++ s.text ++ " <" ++ p ++ "> " ++ o.text ++ " )>>"

end Ebo.Rdf
