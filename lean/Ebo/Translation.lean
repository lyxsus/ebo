/-
What the certificate of a translation is worth.

`read` turns the RDF graph of a program back into its syntax tree. The theorem
`read_facts` says that it finds the tree again in any graph with the same triples,
in any order. So a certified program follows from the graph alone, which is
`Certified.of_graph`.

The other theorems are about the tree: each declaration has its own number
(`index_unique`, `lookup_defs`), a certified name leads to the innermost
declaration around it (`find_here`, `lexical_sound`), and each parameter gets
exactly one argument (`arrange_spec`). The last part has one equation for each form
that `decode` gives a meaning to.
-/
import Ebo.Match
import Ebo.Syntax

namespace Ebo.Syntax
open Ebo.Rdf (Literal Term Triple Graph xsd length_le_of_subset ascending_ext)

/-! ## Numbers of nodes -/

mutual
theorem Node.self_mem : ∀ n : Node, n ∈ n.all
  | .mk .. => by simp [Node.all]
end

theorem mem_allOf {m : Node} : ∀ {ns : List Node}, m ∈ allOf ns ↔ ∃ n ∈ ns, m ∈ n.all
  | [] => by simp [allOf]
  | n :: rest => by simp [allOf, mem_allOf (ns := rest)]

theorem all_eq (n : Node) : n.all = n :: allOf n.children := by
  cases n; simp [Node.all, Node.children]

theorem all_sublist {n : Node} : ∀ {ns : List Node}, n ∈ ns → n.all.Sublist (allOf ns)
  | m :: rest, h => by
    simp only [allOf]
    rcases List.mem_cons.1 h with rfl | h
    · exact List.sublist_append_left ..
    · exact (all_sublist h).trans (List.sublist_append_right ..)

mutual
/-- Everything below a node of a tree is in the tree. -/
theorem Node.inner : ∀ {r n : Node}, n ∈ r.all → n.all.Sublist r.all
  | .mk i k t l m v p cs, n, h => by
    simp only [Node.all, List.mem_cons] at h
    rcases h with rfl | h
    · exact .refl _
    · simp only [Node.all]
      exact (below_all h).trans (List.sublist_cons_self ..)
theorem below_all : ∀ {rs : List Node} {n : Node}, n ∈ allOf rs → n.all.Sublist (allOf rs)
  | r :: rest, n, h => by
    simp only [allOf, List.mem_append] at h ⊢
    rcases h with h | h
    · exact (Node.inner h).trans (List.sublist_append_left ..)
    · exact (below_all h).trans (List.sublist_append_right ..)
end

/-- A list of trees is a part of all their nodes, in the same order. -/
theorem self_sublist : ∀ ns : List Node, ns.Sublist (allOf ns)
  | [] => .slnil
  | n :: rest => by
    simp only [allOf, all_eq, List.cons_append]
    exact ((self_sublist rest).trans (List.sublist_append_right ..)).cons₂ _

theorem children_sublist {files : List Node} {n : Node} (h : n ∈ allOf files) :
    n.children.Sublist (allOf files) := by
  refine .trans ?_ (below_all h)
  rw [all_eq]
  exact (self_sublist _).trans (List.sublist_cons_self ..)

theorem numbered_eq {files : List Node} (h : numbered files = true) :
    (allOf files).map (·.index) = List.range (allOf files).length := by
  simpa [numbered] using h

theorem ascending {files : List Node} (h : numbered files = true) :
    ((allOf files).map (·.index)).Pairwise (· < ·) := by
  rw [numbered_eq h]; exact List.pairwise_lt_range

theorem index_lt {files : List Node} (h : numbered files = true) {n : Node}
    (m : n ∈ allOf files) : n.index < (allOf files).length := by
  have : n.index ∈ (allOf files).map (·.index) := List.mem_map_of_mem m
  rw [numbered_eq h] at this
  exact List.mem_range.1 this

theorem unique_of_nodup {α β : Type} {f : α → β} : ∀ {l : List α}, (l.map f).Nodup →
    ∀ {a b : α}, a ∈ l → b ∈ l → f a = f b → a = b
  | x :: xs, d, a, b, ha, hb, e => by
    simp only [List.map_cons, List.nodup_cons] at d
    rcases List.mem_cons.1 ha with x | x <;> rcases List.mem_cons.1 hb with y | y
    · rw [x, y]
    · subst x; exact absurd (e ▸ List.mem_map_of_mem y) d.1
    · subst y; exact absurd (e ▸ List.mem_map_of_mem x) d.1
    · exact unique_of_nodup d.2 x y e

/-- Two nodes with one number are the same node. -/
theorem index_unique {files : List Node} (h : numbered files = true) {n m : Node}
    (hn : n ∈ allOf files) (hm : m ∈ allOf files) (e : n.index = m.index) : n = m :=
  unique_of_nodup ((ascending h).imp Nat.ne_of_lt) hn hm e

theorem lookup_unique {α : Type} : ∀ {l : List (Nat × α)}, (l.map (·.1)).Nodup →
    ∀ {i : Nat} {a : α}, (i, a) ∈ l → lookup l i = some a
  | (j, b) :: rest, d, i, a, h => by
    simp only [List.map_cons, List.nodup_cons] at d
    rcases List.mem_cons.1 h with e | h
    · cases e; simp [lookup]
    · have : j ≠ i := fun e => d.1 (e ▸ List.mem_map_of_mem (f := (·.1)) h)
      simp [lookup, beq_eq_false_iff_ne.2 this, lookup_unique d.2 h]

theorem statements_sublist : ∀ files : List Node,
    (files.flatMap (·.children)).Sublist (allOf files)
  | [] => .slnil
  | f :: rest => by
    simp only [List.flatMap_cons, allOf, all_eq f]
    exact ((self_sublist _).trans (List.sublist_cons_self ..)).append (statements_sublist rest)

/-- The number of a definition leads to its own body, and to no other. -/
theorem lookup_defs {files : List Node} (h : numbered files = true) {n : Node}
    (m : n ∈ files.flatMap (·.children)) (k : n.kind = "Definition") :
    lookup (program files).defs n.index =
      some (definition (decode (context files) deep) n) := by
  apply lookup_unique
  · simp only [program, List.map_map]
    refine List.Nodup.sublist ?_ ((ascending h).imp Nat.ne_of_lt)
    exact ((List.filter_sublist ..).trans (statements_sublist files)).map _
  · simp only [program]
    exact List.mem_map.2 ⟨n, by simp [m, k], rfl⟩

/-! ## Reading the graph -/

/-- The object of the first triple with this subject and predicate. -/
def one (g : Graph) (s : Term) (p : String) : Option Term :=
  (g.find? fun t => decide (t.s = s ∧ t.p = space ++ p)).map (·.o)

theorem one_some {g : Graph} {s : Term} {p : String} {o : Term}
    (h : ⟨s, space ++ p, o⟩ ∈ g) (u : ∀ o', ⟨s, space ++ p, o'⟩ ∈ g → o' = o) :
    one g s p = some o := by
  unfold one
  cases f : g.find? fun t => decide (t.s = s ∧ t.p = space ++ p) with
  | none => simpa using List.find?_eq_none.1 f _ h
  | some t =>
    have m := List.mem_of_find?_eq_some f
    have q := List.find?_some f
    simp only [decide_eq_true_eq] at q
    obtain ⟨ts, tp, to⟩ := t
    obtain ⟨rfl, rfl⟩ := q
    simp [u _ m]

theorem one_none {g : Graph} {s : Term} {p : String} (h : ∀ o, ⟨s, space ++ p, o⟩ ∉ g) :
    one g s p = none := by
  unfold one
  rw [List.find?_eq_none.2]
  · rfl
  · intro t m
    simp only [decide_eq_true_eq]
    rintro ⟨rfl, e⟩
    exact h t.o (e ▸ m)

/-- What is left of a name after `urn:ebo:syntax:`. -/
def bare (s : String) : String := ⟨s.data.drop space.data.length⟩

theorem bare_space (k : String) : bare (space ++ k) = k := by
  have : (space ++ k).data = space.data ++ k.data := rfl
  simp [bare, this, List.drop_append_of_le_length]

/-- The text in a literal, or none. -/
def textOf : Option Term → String
  | some (.literal (.typed s _)) => s
  | _ => ""

/-- Read the node with a number from the graph. `name` gives the IRI of a node, and
`most` is a bound on the numbers. -/
def read (name : Nat → String) (g : Graph) (most : Nat) : Nat → Nat → Option Node
  | 0, _ => none
  | d + 1, i => do
    let s := Term.iri (name i)
    let .iri kind ← one g s "kind" | none
    let below := (List.range most).filter fun j =>
      decide ((⟨s, space ++ "child", .iri (name j)⟩ : Triple) ∈ g)
    let children ← below.mapM (read name g most d)
    let link := match one g s "target", one g s "iri" with
      | some (.iri t), _ => match (List.range most).find? fun j => decide (name j = t) with
        | some j => .node j
        | none => .standard t
      | _, some (.iri t) => .iri t
      | _, _ => .none
    return .mk i (bare kind) (textOf (one g s "text")) link (textOf (one g s "member"))
      (match one g s "value" with | some (.literal v) => some v | _ => none)
      (one g s "public").isSome children

/-- Read all files. A graph has at least one triple for each node, so its length
is bound enough. -/
def readFiles (name : Nat → String) (g : Graph) : Option (List Node) :=
  let most := g.length
  let roots := (List.range most).filter fun i =>
    decide (one g (.iri (name i)) "kind" = some (.iri (space ++ "Root")))
  roots.mapM (read name g most most)

/-- What a graph of syntax has to keep, besides `numbered`. A link to a node leads
to a node of the tree, and the name of no node is one of the standard library. -/
structure Readable (name : Nat → String) (files : List Node) : Prop where
  injective : ∀ i j, name i = name j → i = j
  links : ∀ n ∈ allOf files, ∀ i, n.link = .node i → i < (allOf files).length
  standard : ∀ n ∈ allOf files, ∀ s, n.link = .standard s → ∀ i, name i ≠ s
  roots : ∀ n ∈ allOf files, n.kind = "Root" ↔ n ∈ files

theorem own_subject {name : Nat → String} {n : Node} {t : Triple} (h : t ∈ n.own name) :
    t.s = .iri (name n.index) := by
  simp only [Node.own, List.mem_append, List.mem_cons, List.mem_map, List.not_mem_nil,
    or_false] at h
  rcases h with (((((((h | h) | ⟨_, _, h⟩) | h) | h) | h) | h) | h)
  · rw [h]
  · rw [h]
  · rw [← h]
  · split at h <;> simp_all
  · split at h <;> simp_all
  · split at h <;> simp_all
  · split at h <;> simp_all
  · split at h <;> simp_all

theorem mem_facts {name : Nat → String} {files : List Node} (r : Readable name files)
    (h : numbered files = true) {n : Node} (m : n ∈ allOf files) {p : String} {o : Term} :
    ⟨.iri (name n.index), p, o⟩ ∈ facts name files ↔
      ⟨.iri (name n.index), p, o⟩ ∈ n.own name := by
  simp only [facts, List.mem_flatMap]
  constructor
  · rintro ⟨k, mk, t⟩
    have e := own_subject t
    simp only [Term.iri.injEq] at e
    cases index_unique h m mk (r.injective _ _ e)
    exact t
  · exact fun t => ⟨n, m, t⟩

theorem space_inj {a b : String} : space ++ a = space ++ b ↔ a = b := by
  constructor
  · intro h
    have := congrArg String.data h
    simp only [String.data_append, List.append_cancel_left_eq] at this
    exact String.ext this
  · rintro rfl; rfl

section own
variable {name : Nat → String} {n : Node} {o : Term}

theorem own_kind : ⟨.iri (name n.index), space ++ "kind", o⟩ ∈ n.own name ↔
    o = .iri (space ++ n.kind) := by
  simp only [Node.own]
  cases n.value <;> cases n.link <;> by_cases a : n.text = "" <;> by_cases b : n.member = "" <;>
    cases n.pub <;> simp [a, b, space_inj]

theorem own_child : ⟨.iri (name n.index), space ++ "child", o⟩ ∈ n.own name ↔
    ∃ c ∈ n.children, o = .iri (name c.index) := by
  simp only [Node.own]
  cases n.value <;> cases n.link <;> by_cases a : n.text = "" <;> by_cases b : n.member = "" <;>
    cases n.pub <;> simp [a, b, space_inj, eq_comm]

theorem own_text : ⟨.iri (name n.index), space ++ "text", o⟩ ∈ n.own name ↔
    n.text ≠ "" ∧ o = .literal (.typed n.text (xsd "string")) := by
  simp only [Node.own]
  cases n.value <;> cases n.link <;> by_cases a : n.text = "" <;> by_cases b : n.member = "" <;>
    cases n.pub <;> simp [a, b, space_inj]

theorem own_member : ⟨.iri (name n.index), space ++ "member", o⟩ ∈ n.own name ↔
    n.member ≠ "" ∧ o = .literal (.typed n.member (xsd "string")) := by
  simp only [Node.own]
  cases n.value <;> cases n.link <;> by_cases a : n.text = "" <;> by_cases b : n.member = "" <;>
    cases n.pub <;> simp [a, b, space_inj]

theorem own_public : ⟨.iri (name n.index), space ++ "public", o⟩ ∈ n.own name ↔
    n.pub = true ∧ o = .literal (.typed "true" (xsd "boolean")) := by
  simp only [Node.own]
  cases n.value <;> cases n.link <;> by_cases a : n.text = "" <;> by_cases b : n.member = "" <;>
    cases n.pub <;> simp [a, b, space_inj]

theorem own_value : ⟨.iri (name n.index), space ++ "value", o⟩ ∈ n.own name ↔
    ∃ v, n.value = some v ∧ o = .literal v := by
  simp only [Node.own]
  cases n.value <;> cases n.link <;> by_cases a : n.text = "" <;> by_cases b : n.member = "" <;>
    cases n.pub <;> simp [a, b, space_inj]

theorem own_target : ⟨.iri (name n.index), space ++ "target", o⟩ ∈ n.own name ↔
    (∃ i, n.link = .node i ∧ o = .iri (name i)) ∨ ∃ s, n.link = .standard s ∧ o = .iri s := by
  simp only [Node.own]
  cases n.value <;> cases n.link <;> by_cases a : n.text = "" <;> by_cases b : n.member = "" <;>
    cases n.pub <;> simp [a, b, space_inj]

theorem own_iri : ⟨.iri (name n.index), space ++ "iri", o⟩ ∈ n.own name ↔
    ∃ s, n.link = .iri s ∧ o = .iri s := by
  simp only [Node.own]
  cases n.value <;> cases n.link <;> by_cases a : n.text = "" <;> by_cases b : n.member = "" <;>
    cases n.pub <;> simp [a, b, space_inj]

end own

theorem mapM_some {α β : Type} {f : β → Option α} {k : α → β} : ∀ {l : List α},
    (∀ a ∈ l, f (k a) = some a) → (l.map k).mapM f = some l
  | [], _ => rfl
  | a :: l, h => by
    simp only [List.map_cons, List.mapM_cons, h a (.head _),
      mapM_some fun b m => h b (.tail _ m)]
    rfl

/-- `read` gives every node of a tree back. -/
theorem read_node {name : Nat → String} {files : List Node} (r : Readable name files)
    (h : numbered files = true) {g : Graph} (e : g.Same (facts name files)) {most : Nat}
    (enough : (allOf files).length ≤ most) : ∀ (d : Nat) (n : Node), n ∈ allOf files →
      n.all.length ≤ d → read name g most d n.index = some n
  | 0, n, _, l => by simp [all_eq n] at l
  | d + 1, n, m, l => by
    have known {p : String} {o : Term} : ⟨.iri (name n.index), p, o⟩ ∈ g ↔
        ⟨.iri (name n.index), p, o⟩ ∈ n.own name := (e _).trans (mem_facts r h m)
    have kind : one g (.iri (name n.index)) "kind" = some (.iri (space ++ n.kind)) :=
      one_some (known.2 (own_kind.2 rfl)) fun o k => own_kind.1 (known.1 k)
    have text : textOf (one g (.iri (name n.index)) "text") = n.text := by
      by_cases t : n.text = ""
      · rw [one_none fun o k => (own_text.1 (known.1 k)).1 t, t]; rfl
      · rw [one_some (known.2 (own_text.2 ⟨t, rfl⟩)) fun o k => (own_text.1 (known.1 k)).2]; rfl
    have member : textOf (one g (.iri (name n.index)) "member") = n.member := by
      by_cases t : n.member = ""
      · rw [one_none fun o k => (own_member.1 (known.1 k)).1 t, t]; rfl
      · rw [one_some (known.2 (own_member.2 ⟨t, rfl⟩)) fun o k => (own_member.1 (known.1 k)).2]
        rfl
    have pub : (one g (.iri (name n.index)) "public").isSome = n.pub := by
      cases t : n.pub
      · rw [one_none fun o k => by simpa [t] using own_public.1 (known.1 k)]; rfl
      · rw [one_some (known.2 (own_public.2 ⟨t, rfl⟩)) fun o k => (own_public.1 (known.1 k)).2]
        rfl
    have value : (match one g (.iri (name n.index)) "value" with
        | some (.literal v) => some v | _ => none) = n.value := by
      cases t : n.value with
      | none =>
        rw [one_none fun o k => by
          obtain ⟨v, w, _⟩ := own_value.1 (known.1 k); simp [t] at w]
      | some v =>
        rw [one_some (o := .literal v) (known.2 (own_value.2 ⟨v, t, rfl⟩)) fun o k => by
          obtain ⟨v', w, q⟩ := own_value.1 (known.1 k)
          rw [t] at w; cases w; exact q]
    have link : (match one g (.iri (name n.index)) "target", one g (.iri (name n.index)) "iri" with
        | some (.iri t), _ => match (List.range most).find? fun j => decide (name j = t) with
          | some j => .node j
          | none => .standard t
        | _, some (.iri t) => .iri t
        | _, _ => .none) = n.link := by
      cases t : n.link with
      | none =>
        rw [one_none fun o k => ?_, one_none fun o k => ?_]
        · simpa [t] using own_iri.1 (known.1 k)
        · simpa [t] using own_target.1 (known.1 k)
      | node i =>
        rw [one_some (g := g) (o := .iri (name i)) (known.2 (own_target.2 (.inl ⟨i, t, rfl⟩)))
          fun o k => by simpa [t] using own_target.1 (known.1 k)]
        have : (List.range most).find? (fun j => decide (name j = name i)) = some i := by
          cases f : (List.range most).find? (fun j => decide (name j = name i)) with
          | none =>
            have := List.find?_eq_none.1 f i
              (List.mem_range.2 (Nat.lt_of_lt_of_le (r.links n m i t) enough))
            simp at this
          | some j =>
            have := List.find?_some f
            simp only [decide_eq_true_eq] at this
            rw [r.injective _ _ this]
        simp [this]
      | standard s =>
        rw [one_some (g := g) (o := .iri s) (known.2 (own_target.2 (.inr ⟨s, t, rfl⟩)))
          fun o k => by simpa [t] using own_target.1 (known.1 k)]
        have : (List.range most).find? (fun j => decide (name j = s)) = none :=
          List.find?_eq_none.2 fun j _ => by simpa using r.standard n m s t j
        simp [this]
      | iri s =>
        rw [one_none fun o k => ?_, one_some (g := g) (o := .iri s)
          (known.2 (own_iri.2 ⟨s, t, rfl⟩)) fun o k => by simpa [t] using own_iri.1 (known.1 k)]
        simpa [t] using own_target.1 (known.1 k)
    have below : ((List.range most).filter fun j => decide
        ((⟨.iri (name n.index), space ++ "child", .iri (name j)⟩ : Triple) ∈ g)) =
        n.children.map (·.index) := by
      apply ascending_ext
      · exact List.pairwise_lt_range.filter _
      · exact (ascending h).sublist ((children_sublist m).map _)
      · intro j
        simp only [List.mem_filter, List.mem_range, decide_eq_true_eq, known, own_child,
          Term.iri.injEq, List.mem_map]
        constructor
        · rintro ⟨_, c, mc, q⟩; exact ⟨c, mc, (r.injective _ _ q).symm⟩
        · rintro ⟨c, mc, rfl⟩
          exact ⟨Nat.lt_of_lt_of_le (index_lt h ((children_sublist m).subset mc)) enough,
            c, mc, rfl⟩
    have children : (n.children.map (·.index)).mapM (read name g most d) = some n.children :=
      mapM_some fun c mc => by
        apply read_node r h e enough d c ((children_sublist m).subset mc)
        have := (all_sublist mc).length_le
        simp only [all_eq n, List.length_cons] at l
        omega
    simp only [read, kind, below, children, text, member, pub, value, link, bare_space]
    cases n; rfl

theorem nodes_le {name : Nat → String} {files : List Node} (r : Readable name files)
    (h : numbered files = true) {g : Graph} (e : g.Same (facts name files)) :
    (allOf files).length ≤ g.length := by
  let f (n : Node) : Triple := ⟨.iri (name n.index), space ++ "kind", .iri (space ++ n.kind)⟩
  have d : ((allOf files).map f).Nodup := by
    have a := ascending h
    rw [List.pairwise_map] at a
    exact List.pairwise_map.2 (a.imp fun lt eq => by
      simp only [f, Triple.mk.injEq, Term.iri.injEq] at eq
      exact Nat.ne_of_lt lt (r.injective _ _ eq.1))
  have := length_le_of_subset d (bs := g) fun t m => by
    obtain ⟨n, mn, rfl⟩ := List.mem_map.1 m
    exact (e _).2 ((mem_facts r h mn).2 (own_kind.2 rfl))
  simpa using this

/-- Any graph with the same triples as the one of a tree gives that tree. -/
theorem read_facts {name : Nat → String} {files : List Node} (r : Readable name files)
    (h : numbered files = true) {g : Graph} (e : g.Same (facts name files)) :
    readFiles name g = some files := by
  have enough := nodes_le r h e
  have roots : ((List.range g.length).filter fun i => decide
      (one g (.iri (name i)) "kind" = some (.iri (space ++ "Root")))) =
      files.map (·.index) := by
    have kind {n : Node} (m : n ∈ allOf files) :
        one g (.iri (name n.index)) "kind" = some (.iri (space ++ n.kind)) :=
      one_some ((e _).2 ((mem_facts r h m).2 (own_kind.2 rfl))) fun o k =>
        own_kind.1 ((mem_facts r h m).1 ((e _).1 k))
    apply ascending_ext
    · exact List.pairwise_lt_range.filter _
    · exact (ascending h).sublist ((self_sublist files).map _)
    · intro i
      simp only [List.mem_filter, List.mem_range, decide_eq_true_eq, List.mem_map]
      constructor
      · rintro ⟨_, k⟩
        obtain ⟨t, f, _⟩ := Option.map_eq_some'.1 k
        have mt := (e _).1 (List.mem_of_find?_eq_some f)
        have st := List.find?_some f
        simp only [decide_eq_true_eq] at st
        obtain ⟨n, mn, o⟩ := List.mem_flatMap.1 mt
        have s := own_subject o
        rw [st.1, Term.iri.injEq] at s
        cases r.injective _ _ s
        rw [kind mn] at k
        simp only [Option.some.injEq, Term.iri.injEq, space_inj] at k
        exact ⟨n, (r.roots n mn).1 k, rfl⟩
      · rintro ⟨n, mn, rfl⟩
        have m := (self_sublist files).subset mn
        exact ⟨Nat.lt_of_lt_of_le (index_lt h m) enough, by rw [kind m, (r.roots n m).2 mn]⟩
  simp only [readFiles, roots]
  exact mapM_some fun n mn => read_node r h e enough _ n ((self_sublist files).subset mn)
    (Nat.le_trans (all_sublist mn).length_le enough)

/-! ### Names of nodes -/

/-- The number that some digits stand for. -/
def digitsValue (cs : List Char) : Nat := cs.foldl (fun n c => 10 * n + (c.toNat - 48)) 0

theorem digitChar_value : ∀ d < 10, (Nat.digitChar d).toNat - 48 = d := by decide

theorem digits_core : ∀ (fuel n : Nat) (acc : List Char), n < fuel →
    ∃ ds, Nat.toDigitsCore 10 fuel n acc = ds ++ acc ∧ digitsValue ds = n
  | fuel + 1, n, acc, h => by
    have last := digitChar_value (n % 10) (Nat.mod_lt _ (by decide))
    unfold Nat.toDigitsCore
    by_cases z : n / 10 = 0
    · refine ⟨[Nat.digitChar (n % 10)], by simp [z], ?_⟩
      simp only [digitsValue, List.foldl_cons, List.foldl_nil, last]
      omega
    · obtain ⟨ds, e, v⟩ := digits_core fuel (n / 10) (Nat.digitChar (n % 10) :: acc) (by omega)
      refine ⟨ds ++ [Nat.digitChar (n % 10)], by simp [z, e], ?_⟩
      simp only [digitsValue, List.foldl_append, List.foldl_cons, List.foldl_nil, last]
      simp only [digitsValue] at v
      rw [v]; omega

theorem toString_injective {i j : Nat} (h : toString i = toString j) : i = j := by
  have : Nat.toDigits 10 i = Nat.toDigits 10 j := congrArg String.data h
  obtain ⟨a, ea, va⟩ := digits_core (i + 1) i [] (Nat.lt_succ_self _)
  obtain ⟨b, eb, vb⟩ := digits_core (j + 1) j [] (Nat.lt_succ_self _)
  unfold Nat.toDigits at this
  rw [ea, eb, List.append_nil, List.append_nil] at this
  rw [← va, ← vb, this]

theorem nameOf_injective {digest : String} {i j : Nat}
    (h : nameOf digest i = nameOf digest j) : i = j := by
  apply toString_injective
  have := congrArg String.data h
  simp only [nameOf, String.data_append, List.append_cancel_left_eq] at this
  exact String.ext this

/-- What `closed` checks is enough to read the graph that Ebo gives. -/
theorem readable {files : List Node} (h : numbered files = true) (c : closed files = true)
    (digest : String) : Readable (nameOf digest) files := by
  simp only [closed, Bool.and_eq_true, List.all_eq_true, beq_iff_eq] at c
  refine ⟨fun _ _ => nameOf_injective, fun n m i l => ?_, fun n m s l i e => ?_, fun n m => ?_⟩
  · have := c.1 n m
    rw [l] at this
    simpa [Nat.blt_eq] using this
  · have := c.1 n m
    rw [l, ← e] at this
    simp [nameOf] at this
  · constructor
    · intro k
      have : n.index ∈ files.map (·.index) := by
        rw [← c.2]; exact List.mem_map_of_mem (by simp [m, k])
      obtain ⟨f, mf, q⟩ := List.mem_map.1 this
      exact index_unique h ((self_sublist files).subset mf) m q ▸ mf
    · intro mf
      have : n.index ∈ ((allOf files).filter (·.kind == "Root")).map (·.index) := by
        rw [c.2]; exact List.mem_map_of_mem mf
      obtain ⟨f, mk, q⟩ := List.mem_map.1 this
      simp only [List.mem_filter, beq_iff_eq] at mk
      exact index_unique h mk.1 m q ▸ mk.2

/-- A certified program follows from the graph of its syntax alone: whoever has the
triples, in any order, can compute the program. -/
theorem Certified.of_graph {files : List Node} {p : Program} (c : Certified files p)
    (digest : String) {g : Graph} (e : g.Same (facts (nameOf digest) files)) :
    (readFiles (nameOf digest) g).map program = some p := by
  rw [read_facts (readable c.numbered c.closed digest) c.numbered e, Option.map_some', c.same]

/-! ## Scope -/

/-- An entry that says nothing about a name. -/
def Entry.silent (name : String) : Entry → Prop
  | .binds n _ _ | .hides n => n ≠ name
  | .opens => False

/-- `find` gives a declaration if and only if it is the nearest one, with nothing
before it that could give the name. -/
theorem find_here {name : String} {i : Nat} {a : Bool} : ∀ {scope : List Entry},
    find scope name = .here i a ↔ ∃ before after,
      scope = before ++ .binds name i a :: after ∧ ∀ e ∈ before, e.silent name
  | [] => by simp [find]
  | .opens :: rest => by
    simp only [find, reduceCtorEq, false_iff]
    rintro ⟨before, after, e, s⟩
    cases before with
    | nil => simp at e
    | cons b bs => cases e; exact s _ (.head _)
  | .hides n :: rest => by
    simp only [find]
    split
    · rename_i q
      simp only [reduceCtorEq, false_iff]
      rintro ⟨before, after, e, s⟩
      cases before with
      | nil => simp at e
      | cons b bs => cases e; exact s _ (.head _) q
    · rename_i q
      rw [find_here]
      constructor
      · rintro ⟨before, after, rfl, s⟩
        exact ⟨.hides n :: before, after, rfl, fun e m => by
          rcases List.mem_cons.1 m with rfl | m
          · exact q
          · exact s e m⟩
      · rintro ⟨before, after, e, s⟩
        cases before with
        | nil => simp at e
        | cons b bs => cases e; exact ⟨bs, after, rfl, fun e m => s e (.tail _ m)⟩
  | .binds n j b :: rest => by
    simp only [find]
    split
    · rename_i q
      subst q
      constructor
      · intro e; cases e; exact ⟨[], rest, rfl, by simp⟩
      · rintro ⟨before, after, e, s⟩
        cases before with
        | nil => cases e; rfl
        | cons b bs => cases e; exact absurd rfl (s _ (.head _))
    · rename_i q
      rw [find_here]
      constructor
      · rintro ⟨before, after, rfl, s⟩
        exact ⟨.binds n j b :: before, after, rfl, fun e m => by
          rcases List.mem_cons.1 m with rfl | m
          · exact q
          · exact s e m⟩
      · rintro ⟨before, after, e, s⟩
        cases before with
        | nil => cases e; exact absurd rfl q
        | cons b bs => cases e; exact ⟨bs, after, rfl, fun e m => s e (.tail _ m)⟩

/-- `Within s n t m` says that `m` is `n` or below it, and that `t` is the scope at `m`
if `s` is the one at `n`. -/
inductive Within : List Entry → Node → List Entry → Node → Prop
  | self (s : List Entry) (n : Node) : Within s n s n
  | step {s t u : List Entry} {n c m : Node} :
      (t, c) ∈ inside s n → Within t c u m → Within s n u m

theorem lexical_within {s t : List Entry} {n m : Node} (w : Within s n t m) :
    ∀ {d : Nat}, lexical d s n = true → resolved t m = true := by
  induction w with
  | self s n =>
    intro d h
    cases d with
    | zero => simp [lexical] at h
    | succ d => simp only [lexical, Bool.and_eq_true] at h; exact h.1
  | step k _ ih =>
    rename_i s t u n c m
    intro d h
    cases d with
    | zero => simp [lexical] at h
    | succ d =>
      simp only [lexical, Bool.and_eq_true] at h
      have h := h.2
      split at h
      · rename_i none
        simp only [inside, none] at k
        split at k <;> simp at k
      · exact ih (List.all_eq_true.1 h _ k)

/-- In a certified program, a name leads to the innermost declaration around it, if
there is one and that is not a definition by another name. -/
theorem lexical_sound {files : List Node} {p : Program} (c : Certified files p)
    {f m : Node} (mf : f ∈ files) {t : List Entry} (w : Within [] f t m)
    (k : m.kind = "Reference" ∨ m.kind = "Lookup") {i j : Nat} (l : m.link = .node i)
    (h : find t m.first = .here j false) : i = j := by
  have := lexical_within w (List.all_eq_true.1 c.lexical f mf)
  simpa [resolved, k, l, h] using this

/-! ## Arguments -/

theorem mapM_get {α β : Type} {f : α → Option β} : ∀ {l : List α} {bs : List β},
    l.mapM f = some bs → bs.length = l.length ∧
      ∀ i (h : i < l.length) (h' : i < bs.length), f l[i] = some bs[i]
  | [], bs, e => by
    simp only [List.mapM_nil, Option.pure_def, Option.some.injEq] at e
    subst e; simp
  | a :: l, bs, e => by
    simp only [List.mapM_cons, Option.pure_def, Option.bind_eq_bind, Option.bind_eq_some,
      Option.some.injEq] at e
    obtain ⟨b, fa, cs, rest, rfl⟩ := e
    have ⟨len, get⟩ := mapM_get rest
    refine ⟨by simp [len], fun i h h' => ?_⟩
    cases i with
    | zero => simpa using fa
    | succ i => simpa using get i (by simpa using h) (by simpa using h')

/-- Arguments that `arrange` accepts are as many as the parameters. Each parameter gets
an argument that fits it, by its label or else by its place, and no other one fits. -/
theorem arrange_spec {α : Type} {names : List String} {args : List (Option String × α)}
    {es : List α} (h : arrange names args = some es) :
    names.length = args.length ∧ es.length = names.length ∧
    ∀ i (hn : i < names.length) (he : i < es.length), ∃ a ∈ args.zipIdx,
      arrange.fits names[i] i a = true ∧ es[i] = a.1.2 ∧
      ∀ b ∈ args.zipIdx, arrange.fits names[i] i b = true → b = a := by
  unfold arrange at h
  split at h
  · rename_i len
    have ⟨l, get⟩ := mapM_get h
    rw [List.length_zipIdx] at l
    refine ⟨len, l, fun i hn he => ?_⟩
    have g := get i (by simpa using hn) he
    simp only [List.getElem_zipIdx, Nat.zero_add] at g
    split at g
    · rename_i _ lab a k q
      simp only [List.get_eq_getElem, List.getElem_zipIdx, Nat.zero_add] at q
      simp only [Option.some.injEq] at g
      have m {b} : b ∈ args.zipIdx ∧ arrange.fits names[i] i b = true ↔ b = ((lab, a), k) := by
        rw [← List.mem_filter, q, List.mem_singleton]
      have me := m.2 rfl
      exact ⟨_, me.1, me.2, g.symm, fun b mb fb => m.1 ⟨mb, fb⟩⟩
    · simp at g
  · simp at h

/-! ## Expressions

One equation for each form with parts. So `decode` keeps the structure of an
expression, and the meaning of the result is that of `Program.lean`. -/

section forms
variable {c : Context} {d : Nat} {n a b e : Node}

theorem decode_group (k : n.kind = "Group") (h : n.children = [e]) :
    decode c (d + 1) n = decode c d e := by simp [decode, k, h]
theorem decode_not (k : n.kind = "Unary") (h : n.children = [e]) (t : n.text = "!") :
    decode c (d + 1) n = .not (decode c d e) := by simp [decode, k, h, t]
theorem decode_neg (k : n.kind = "Unary") (h : n.children = [e]) (t : n.text = "-") :
    decode c (d + 1) n = .neg (decode c d e) := by simp [decode, k, h, t]
theorem decode_binary {op : Op} (k : n.kind = "Binary") (h : n.children = [a, b])
    (t : operator n.text = some op) :
    decode c (d + 1) n = .bin op (decode c d a) (decode c d b) := by simp [decode, k, h, t]
theorem decode_index (k : n.kind = "Index") (h : n.children = [a, b]) :
    decode c (d + 1) n = .index (indexSource c a b (decode c d a)) (decode c d b) := by
  simp [decode, k, h]
theorem decode_ordinary_index (k : n.kind = "Index") (h : n.children = [a, b])
    (ordinary : ∀ s, b.link ≠ .iri s) :
    decode c (d + 1) n = .index (decode c d a) (decode c d b) := by
  rw [decode_index k h]
  unfold indexSource
  cases eq : b.link <;> try rfl
  exact (ordinary _ eq).elim

theorem decode_iri_index {s : String} (k : n.kind = "Index") (h : n.children = [a, b])
    (iri : b.link = .iri s) :
    decode c (d + 1) n =
      .index (graphSource c (a, decode c d a)).2 (decode c d b) := by
  simp only [decode_index k h, indexSource, iri]

theorem decode_items {keys : List Node} (k : n.kind = "Index")
    (h : n.children = a :: b :: e :: keys) :
    decode c (d + 1) n
      = .items (decode c d a) (decode c d b :: decode c d e :: keys.map (decode c d)) := by
  simp [decode, k, h]
theorem decode_choice (k : n.kind = "Choice") (h : n.children = [a, b, e]) :
    decode c (d + 1) n = .ite (decode c d a) (decode c d b) (decode c d e) := by
  simp [decode, k, h]
theorem decode_lambda (k : n.kind = "Lambda") (h : n.children = [e]) :
    decode c (d + 1) n = .lam [n.index] (decode c d e) := by simp [decode, k, h]
theorem decode_list (k : n.kind = "List")
    (h : few ["Generator"] n.children = true)
    (s : few ["Spread", "NamedArgument"] n.children = true) :
    decode c (d + 1) n = .list (n.children.map (decode c d)) := by simp [decode, k, h, s]
theorem decode_tuple (k : n.kind = "Tuple")
    (s : few ["Spread", "NamedArgument"] n.children = true) :
    decode c (d + 1) n = .tuple (n.children.map (decode c d)) := by simp [decode, k, s]
theorem decode_name {i : Nat} (k : n.kind = "Reference") (l : n.link = .node i)
    (m : n.member = "") (f : i ∉ c.files) :
    decode c (d + 1) n = .name i := by
  simp [decode, k, reference, l, f, m, steps, path, splitAt, splitAt.go]

/-- A call without labels keeps its arguments in their places. -/
theorem decode_call {args : List Node} {i : Nat} (k : n.kind = "Call")
    (h : n.children = a :: args) (l : a.link = .node i)
    (s : few ["Spread"] args = true) (p : few ["NamedArgument"] args = true) :
    decode c (d + 1) n = .call (decode c d a) (args.map (decode c d)) := by
  simp [decode, k, h, call, s, p, l, Function.comp_def]

/-- Even a projection on an unshaped path needs the vocabulary of the
caller. Its child expressions retain their original order. -/
theorem decode_projection (k : n.kind = "Projection") :
    decode c (d + 1) n =
      .other "Projection" n.text (.str (c.base.getD "") :: n.children.map (decode c d)) := by
  simp [decode, k]

/-- A form without a meaning here stays visible, with its parts. -/
theorem decode_unknown (k : n.kind ∉ ["Group", "Literal", "Reference", "Select", "Lookup", "Call",
      "Index", "Unary", "Binary", "Choice", "Lambda", "Block", "List", "Tuple", "Record", "Graph",
      "ShapeField", "Projection", "Pattern"]) :
    decode c (d + 1) n = .other n.kind n.text (n.children.map (decode c d)) := by
  simp only [List.mem_cons, List.not_mem_nil, or_false, not_or] at k
  simp [decode, k, other]
end forms

end Ebo.Syntax
