/-
How Ebo matches a graph pattern. The rules come from the runtime
(crates/ebo-core/src/pattern.rs, crates/ebo-runtime/src/{join,view,algebra}.rs)
and not from SPARQL.

* A predicate is fixed. Subjects and objects are variables or fixed terms. A
  pattern has no blank nodes of its own, and constants match by spelling.
* A variable that occurs twice takes the same term both times.
* The body binds every variable. A column that the body does not mention is an
  error, so no answer ever has an unbound cell.
* An answer is a set of keys, which are the terms of the public columns in the
  order of the signature. Each key has as many witnesses as there are
  assignments behind it. Repeating an atom adds no witness.
* A pattern without columns has one empty key if anything matches.
* Keys are printed in the order of their terms, IRIs before all others. Blank
  nodes have no fixed place in it, so it means nothing for them.
* `&` joins on shared columns, `|` needs the same columns on both sides, and
  private variables never meet.
* `-` needs to know that the graph is complete for every predicate on its right
  side. Without that, Ebo leaves the keys open, and this file gives no answer.
-/
import Ebo.Rdf

namespace Ebo.Rdf

/-! ## One pattern body -/

inductive Port where
  | var (i : Nat)
  | const (t : Term)
  deriving DecidableEq, Repr

structure Atom where
  s : Port
  p : String
  o : Port
  deriving DecidableEq, Repr

/-- A cell for each variable, empty while the variable is free. -/
abbrev Binding := List (Option Term)

def Binding.get (b : Binding) (i : Nat) : Option Term := (b[i]?).join

/-- What a port stands for under a binding. -/
def Port.eval (b : Binding) : Port → Option Term
  | .var i => b.get i
  | .const t => some t

def Port.has (i : Nat) : Port → Prop
  | .var j => j = i
  | .const _ => False

def Atom.has (i : Nat) (a : Atom) : Prop := a.s.has i ∨ a.o.has i

/-- An atom holds in a graph when the graph has the triple it stands for. -/
def Atom.holds (g : Graph) (b : Binding) (a : Atom) : Prop :=
  ∃ t ∈ g, a.p = t.p ∧ a.s.eval b = some t.s ∧ a.o.eval b = some t.o

/-- `c` keeps every cell that `b` has filled. -/
def Binding.Le (b c : Binding) : Prop :=
  b.length = c.length ∧ ∀ i t, b.get i = some t → c.get i = some t

/-- The declarative meaning of a body, from a binding `b` on: `c` extends `b`,
fills nothing but the variables of the body and makes every atom hold. -/
structure Solves (g : Graph) (atoms : List Atom) (b c : Binding) : Prop where
  le : b.Le c
  only : ∀ i t, c.get i = some t → b.get i = some t ∨ ∃ a ∈ atoms, a.has i
  holds : ∀ a ∈ atoms, a.holds g c

/-- Give a port a term, if it does not have another one. -/
def bind (p : Port) (t : Term) (b : Binding) : Option Binding :=
  match p with
  | .const u => if u = t then some b else none
  | .var i => match b.get i with
    | some u => if u = t then some b else none
    | none => some (b.set i (some t))

/-- Every way to make one atom hold, in the order of the triples. -/
def step (g : Graph) (a : Atom) (b : Binding) : List Binding :=
  g.filterMap fun t => if a.p = t.p then (bind a.s t.s b).bind (bind a.o t.o) else none

/-- The reference matcher: one atom after the other, from left to right. -/
def solve (g : Graph) : List Atom → Binding → List Binding
  | [], b => [b]
  | a :: rest, b => (step g a b).flatMap (solve g rest)

/-! ### It finds the solutions and nothing else -/

theorem Binding.Le.refl (b : Binding) : b.Le b := ⟨rfl, fun _ _ h => h⟩
theorem Binding.Le.trans {b c d : Binding} (x : b.Le c) (y : c.Le d) : b.Le d :=
  ⟨x.1.trans y.1, fun i t h => y.2 i t (x.2 i t h)⟩

theorem Binding.ext {b c : Binding} (l : b.length = c.length) (h : ∀ i, b.get i = c.get i) :
    b = c := by
  refine List.ext_getElem l fun i p q => ?_
  have := h i
  simpa [Binding.get, List.getElem?_eq_getElem p, List.getElem?_eq_getElem q] using this

theorem Binding.get_set {b : Binding} {i : Nat} (h : i < b.length) (t : Term) (j : Nat) :
    Binding.get (b.set i (some t)) j = if j = i then some t else b.get j := by
  simp only [Binding.get, List.getElem?_set]
  by_cases e : i = j
  · subst e; simp [h]
  · simp [e, Ne.symm e]

theorem Port.eval_mono {b c : Binding} (h : b.Le c) {p : Port} {t : Term}
    (e : p.eval b = some t) : p.eval c = some t := by
  cases p with
  | var i => exact h.2 i t e
  | const u => exact e

def Port.fits (n : Nat) : Port → Prop
  | .var i => i < n
  | .const _ => True

/-- What `bind` gives, and that it gives the least of what is possible. -/
theorem bind_spec {p : Port} {t : Term} {b : Binding} (f : p.fits b.length) (d : Binding) :
    (∃ c, bind p t b = some c ∧ c.Le d) ↔ b.Le d ∧ p.eval d = some t := by
  cases p with
  | const u =>
    by_cases e : u = t <;> simp [bind, Port.eval, e]
  | var i =>
    simp only [bind, Port.eval]
    cases h : b.get i with
    | some u =>
      by_cases e : u = t
      · subst e
        simp only [if_true, Option.some.injEq, exists_eq_left']
        exact ⟨fun l => ⟨l, l.2 i u h⟩, fun l => l.1⟩
      · simp only [e, if_false, reduceCtorEq, false_and, exists_false, false_iff, not_and]
        intro l q
        rw [l.2 i u h] at q
        exact e (Option.some.inj q)
    | none =>
      simp only [Option.some.injEq, exists_eq_left']
      constructor
      · intro l
        refine ⟨⟨by simpa using l.1, fun j u q => l.2 j u ?_⟩, l.2 i t ?_⟩
        · rw [Binding.get_set f]
          by_cases e : j = i
          · subst e; rw [h] at q; exact nomatch q
          · simp [e, q]
        · rw [Binding.get_set f]; simp
      · intro ⟨l, q⟩
        refine ⟨by simpa using l.1, fun j u r => ?_⟩
        rw [Binding.get_set f] at r
        by_cases e : j = i
        · subst e; simp only [if_true, Option.some.injEq] at r; rw [← r]; exact q
        · simp only [e, if_false] at r; exact l.2 j u r

theorem bind_facts {p : Port} {t : Term} {b c : Binding} (f : p.fits b.length)
    (h : bind p t b = some c) :
    b.Le c ∧ p.eval c = some t ∧ ∀ i u, c.get i = some u → b.get i = some u ∨ p.has i := by
  have := (bind_spec f c).1 ⟨c, h, .refl c⟩
  refine ⟨this.1, this.2, fun i u q => ?_⟩
  cases p with
  | const v =>
    simp only [bind] at h
    split at h
    · cases h; exact .inl q
    · exact nomatch h
  | var j =>
    simp only [bind] at h
    split at h
    · split at h
      · cases h; exact .inl q
      · exact nomatch h
    · cases h
      rw [Binding.get_set f] at q
      by_cases e : i = j
      · exact .inr e.symm
      · simp only [e, if_false] at q; exact .inl q

def Atom.fits (n : Nat) (a : Atom) : Prop := a.s.fits n ∧ a.o.fits n

theorem step_facts {g : Graph} {a : Atom} {b c : Binding} (f : a.fits b.length)
    (h : c ∈ step g a b) :
    b.Le c ∧ a.holds g c ∧ ∀ i u, c.get i = some u → b.get i = some u ∨ a.has i := by
  simp only [step, List.mem_filterMap] at h
  obtain ⟨t, m, h⟩ := h
  split at h
  case isFalse => exact nomatch h
  case isTrue e =>
    obtain ⟨d, x, y⟩ := Option.bind_eq_some.1 h
    have p := bind_facts f.1 x
    have q := bind_facts (p.1.1 ▸ f.2) y
    refine ⟨p.1.trans q.1, ⟨t, m, e, Port.eval_mono q.1 p.2.1, q.2.1⟩, fun i u r => ?_⟩
    rcases q.2.2 i u r with r | r
    · exact (p.2.2 i u r).imp_right .inl
    · exact .inr (.inr r)

theorem step_finds {g : Graph} {a : Atom} {b d : Binding} (f : a.fits b.length)
    (l : b.Le d) (h : a.holds g d) : ∃ c ∈ step g a b, c.Le d := by
  obtain ⟨t, m, e, s, o⟩ := h
  obtain ⟨x, hx, lx⟩ := (bind_spec f.1 d).2 ⟨l, s⟩
  have fx : a.o.fits x.length := (bind_facts f.1 hx).1.1 ▸ f.2
  obtain ⟨y, hy, ly⟩ := (bind_spec fx d).2 ⟨lx, o⟩
  exact ⟨y, List.mem_filterMap.2 ⟨t, m, by simp [e, hx, hy]⟩, ly⟩

/-- The matcher is sound and complete: it returns exactly the bindings that
the declarative meaning allows. -/
theorem solve_iff (g : Graph) : ∀ (atoms : List Atom) (b c : Binding),
    (∀ a ∈ atoms, a.fits b.length) → (c ∈ solve g atoms b ↔ Solves g atoms b c)
  | [], b, c, _ => by
    simp only [solve, List.mem_singleton]
    constructor
    · rintro rfl
      exact ⟨.refl _, fun _ _ h => .inl h, fun _ h => nomatch h⟩
    · intro ⟨l, o, _⟩
      refine Binding.ext l.1.symm fun i => ?_
      cases h : c.get i with
      | some t => exact ((o i t h).resolve_right fun ⟨_, m, _⟩ => nomatch m).symm
      | none =>
        cases k : b.get i with
        | none => rfl
        | some t => rw [l.2 i t k] at h; exact nomatch h
  | a :: rest, b, c, f => by
    have fa := f a (.head _)
    have fr : ∀ {d : Binding}, b.length = d.length → ∀ x ∈ rest, x.fits d.length :=
      fun e x m => e ▸ f x (.tail _ m)
    simp only [solve, List.mem_flatMap]
    constructor
    · intro ⟨d, m, h⟩
      have p := step_facts fa m
      have q := (solve_iff g rest d c (fr p.1.1)).1 h
      refine ⟨p.1.trans q.le, fun i t r => ?_, fun x m => ?_⟩
      · rcases q.only i t r with r | ⟨x, mx, r⟩
        · exact (p.2.2 i t r).imp_right fun r => ⟨a, .head _, r⟩
        · exact .inr ⟨x, .tail _ mx, r⟩
      · cases m with
        | head =>
          obtain ⟨t, mt, e, s, o⟩ := p.2.1
          exact ⟨t, mt, e, Port.eval_mono q.le s, Port.eval_mono q.le o⟩
        | tail _ m => exact q.holds x m
    · intro h
      obtain ⟨d, m, l⟩ := step_finds fa h.le (h.holds a (.head _))
      have p := step_facts fa m
      refine ⟨d, m, (solve_iff g rest d c (fr p.1.1)).2 ⟨l, fun i t r => ?_, fun x m =>
        h.holds x (.tail _ m)⟩⟩
      rcases h.only i t r with q | ⟨x, mx, q⟩
      · exact .inl (p.1.2 i t q)
      · cases mx with
        | tail _ mx => exact .inr ⟨x, mx, q⟩
        | head =>
          -- The first atom holds in `d` already, so its variables are filled.
          obtain ⟨u, _, _, s, o⟩ := p.2.1
          have filled : ∀ {q : Port} {v : Term}, q.has i → q.eval d = some v → d.get i = some t := by
            intro z v hz ev
            cases z with
            | const => exact hz.elim
            | var j =>
              cases hz
              have := l.2 _ v ev
              rw [r] at this
              cases this
              exact ev
          exact .inl (q.elim (filled · s) (filled · o))

/-- From nothing on, a solution fills exactly the variables of the body. -/
theorem solve_total {g : Graph} {atoms : List Atom} {n : Nat} {c : Binding}
    (f : ∀ a ∈ atoms, a.fits n) (h : c ∈ solve g atoms (.replicate n none)) (i : Nat) :
    (∃ t, c.get i = some t) ↔ ∃ a ∈ atoms, a.has i := by
  have s := (solve_iff g atoms _ c (by simpa using f)).1 h
  constructor
  · intro ⟨t, e⟩
    refine (s.only i t e).resolve_left ?_
    simp only [Binding.get, List.getElem?_replicate]
    split <;> simp
  · intro ⟨a, m, q⟩
    obtain ⟨t, _, _, x, y⟩ := s.holds a m
    rcases q with q | q
    · cases e : a.s with
      | const => rw [e] at q; exact q.elim
      | var j => rw [e] at q x; cases q; exact ⟨_, x⟩
    · cases e : a.o with
      | const => rw [e] at q; exact q.elim
      | var j => rw [e] at q y; cases q; exact ⟨_, y⟩

/-! ### Each solution comes once -/

private theorem bind_inj {p : Port} {b x y d : Binding} {t u : Term} (f : p.fits b.length)
    (hx : bind p t b = some x) (hy : bind p u b = some y) (lx : x.Le d) (ly : y.Le d) :
    t = u ∧ x = y := by
  have a := ((bind_spec f d).1 ⟨x, hx, lx⟩).2
  have c := ((bind_spec f d).1 ⟨y, hy, ly⟩).2
  rw [a] at c
  cases c
  rw [hx] at hy
  exact ⟨rfl, Option.some.inj hy⟩

/-- Two triples never lead to bindings with a common extension. -/
private theorem step_apart {g : Graph} (d : g.Nodup) {a : Atom} {b : Binding}
    (f : a.fits b.length) :
    (step g a b).Pairwise fun x y => ∀ c : Binding, x.Le c → ¬ y.Le c := by
  unfold step
  refine List.pairwise_filterMap.2 (d.imp fun {t u} ne => ?_)
  intro x hx y hy c lx ly
  split at hx
  case isFalse => exact nomatch hx
  case isTrue et =>
    split at hy
    case isFalse => exact nomatch hy
    case isTrue eu =>
      obtain ⟨p, p1, p2⟩ := Option.bind_eq_some.1 hx
      obtain ⟨q, q1, q2⟩ := Option.bind_eq_some.1 hy
      have fp : a.o.fits p.length := (bind_facts f.1 p1).1.1 ▸ f.2
      have fq : a.o.fits q.length := (bind_facts f.1 q1).1.1 ▸ f.2
      have r := bind_inj f.1 p1 q1 ((bind_facts fp p2).1.trans lx) ((bind_facts fq q2).1.trans ly)
      obtain ⟨es, rfl⟩ := r
      have o := (bind_inj fp p2 q2 lx ly).1
      exact ne (by cases t; cases u; simp_all)

/-- In a graph without repeats, no solution is found twice. -/
theorem solve_nodup {g : Graph} (d : g.Nodup) : ∀ (atoms : List Atom) (b : Binding),
    (∀ a ∈ atoms, a.fits b.length) → (solve g atoms b).Nodup
  | [], b, _ => by simp [solve]
  | a :: rest, b, f => by
    have fa := f a (.head _)
    refine List.pairwise_flatMap.2 ⟨fun c m => ?_, ?_⟩
    · exact solve_nodup d rest c fun x mx => (step_facts fa m).1.1 ▸ f x (.tail _ mx)
    · refine (step_apart d fa).imp_of_mem fun {x y} mx my apart c cx e ce he => ?_
      subst he
      have len : ∀ {z}, z ∈ step g a b → ∀ k ∈ rest, k.fits z.length :=
        fun mz k mk => (step_facts fa mz).1.1 ▸ f k (.tail _ mk)
      exact apart c ((solve_iff g rest x c (len mx)).1 cx).le ((solve_iff g rest y c (len my)).1 ce).le

/-- Only the set of triples matters. -/
theorem solve_same {g h : Graph} (e : g.Same h) {atoms : List Atom} {b c : Binding}
    (f : ∀ a ∈ atoms, a.fits b.length) : c ∈ solve g atoms b ↔ c ∈ solve h atoms b := by
  rw [solve_iff g atoms b c f, solve_iff h atoms b c f]
  have (x : Atom) : x.holds g c ↔ x.holds h c :=
    ⟨fun ⟨t, m, r⟩ => ⟨t, (e t).1 m, r⟩, fun ⟨t, m, r⟩ => ⟨t, (e t).2 m, r⟩⟩
  exact ⟨fun ⟨l, o, s⟩ => ⟨l, o, fun a m => (this a).1 (s a m)⟩,
    fun ⟨l, o, s⟩ => ⟨l, o, fun a m => (this a).2 (s a m)⟩⟩

/-! ### Blank nodes have no names -/

def Port.rename (f : Blank → Blank) : Port → Port
  | .var i => .var i
  | .const t => .const (t.rename f)
def Atom.rename (f : Blank → Blank) (a : Atom) : Atom := ⟨a.s.rename f, a.p, a.o.rename f⟩
def Binding.rename (f : Blank → Blank) (b : Binding) : Binding := b.map (·.map (·.rename f))

private theorem get_rename (f : Blank → Blank) (b : Binding) (i : Nat) :
    (b.rename f).get i = (b.get i).map (·.rename f) := by
  simp only [Binding.get, Binding.rename, List.getElem?_map]
  cases b[i]? <;> rfl

private theorem bind_rename {f : Blank → Blank} (h : Injective f) (p : Port) (t : Term)
    (b : Binding) : bind (p.rename f) (t.rename f) (b.rename f) = (bind p t b).map (·.rename f) := by
  have same : ∀ u v : Term, u.rename f = v.rename f ↔ u = v :=
    fun u v => ⟨Term.rename_injective h, fun e => e ▸ rfl⟩
  cases p with
  | const u => by_cases e : u = t <;> simp [bind, Port.rename, same, e]
  | var i =>
    simp only [bind, Port.rename, get_rename]
    cases b.get i with
    | none => simp [Binding.rename, List.map_set]
    | some u => by_cases e : u = t <;> simp [same, e]

/-- Renaming the blank nodes of a graph renames them in the answers and does
nothing else, not even to the order. -/
theorem solve_rename {f : Blank → Blank} (h : Injective f) (g : Graph) :
    ∀ (atoms : List Atom) (b : Binding),
      solve (g.rename f) (atoms.map (·.rename f)) (b.rename f) =
        (solve g atoms b).map (·.rename f)
  | [], b => rfl
  | a :: rest, b => by
    have s : step (g.rename f) (a.rename f) (b.rename f) = (step g a b).map (·.rename f) := by
      simp only [step, Graph.rename, List.filterMap_map, List.map_filterMap]
      congr 1
      funext t
      simp only [Function.comp, Atom.rename, Triple.rename]
      split
      · rw [bind_rename h]
        cases bind a.s t.s b with
        | none => rfl
        | some c => exact bind_rename h _ _ _
      · rfl
    simp only [List.map_cons, solve, s, List.flatMap_map, List.map_flatMap]
    congr 1
    funext c
    exact solve_rename h g rest c

/-! ## Patterns and rows -/

/-- A lowered pattern. `columns` are the variables of its signature. -/
structure Pattern where
  columns : List String
  slots : List Nat
  count : Nat
  atoms : List Atom
  /-- The original names of all slots, including existential witnesses.
  Rule bodies need these even when they are absent from the signature. -/
  slotNames : List String
  deriving DecidableEq, Repr

/-- Every variable has a cell, and every column a name. -/
def Pattern.Fits (p : Pattern) : Prop :=
  p.columns.length = p.slots.length ∧ ∀ a ∈ p.atoms, a.fits p.count

abbrev Key := List Term

/-- A definite rejection retains the public witness keys, with multiplicity.
The declared columns identify which bindings the witness keys contain. Source
locations and full derivation traces remain part of the native proof. -/
inductive RowReason where
  | missing
  | insufficient (columns : List String) (column : String) (required : Nat)
      (groups : List (Term × List Key))
  | excluded (columns : List String) (witnesses : List Key)
  deriving DecidableEq, Repr

structure RejectedRow where
  key : Key
  reason : RowReason
  deriving DecidableEq, Repr

/-- An answer. `bag` has a key once for each of its witnesses, in no order that
means anything. Definite rejections are kept separately from this positive bag.
Missing completeness still prevents the evaluator from settling a plan. -/
structure Rows where
  columns : List String
  bag : List Key
  rejected : List RejectedRow
  fallback : RowReason
  deriving DecidableEq, Repr

def Pattern.rows (g : Graph) (p : Pattern) : Rows :=
  ⟨p.columns, (solve g p.atoms (.replicate p.count none)).filterMap
    (fun c => p.slots.mapM c.get), [], .missing⟩

/-- The keys of a pattern are the public cells of the solutions of its body. -/
theorem Pattern.mem_rows {g : Graph} {p : Pattern} (f : p.Fits) (k : Key) :
    k ∈ (p.rows g).bag ↔
      ∃ c, Solves g p.atoms (.replicate p.count none) c ∧ p.slots.mapM c.get = some k := by
  simp only [rows, List.mem_filterMap]
  exact exists_congr fun c =>
    and_congr_left fun _ => solve_iff g p.atoms _ c (by simpa using f.2)

/-! ### Keys -/

/-- Add a key if it is new. -/
def fresh (ks : List Key) (k : Key) : List Key := if k ∈ ks then ks else ks ++ [k]
def distinct (ks : List Key) : List Key := ks.foldl fresh []

private theorem distinct_go (ks : List Key) : ∀ acc : List Key, acc.Nodup →
    (ks.foldl fresh acc).Nodup ∧ ∀ k, k ∈ ks.foldl fresh acc ↔ k ∈ acc ∨ k ∈ ks := by
  induction ks with
  | nil => intro acc d; simp [d]
  | cons x ks ih =>
    intro acc d
    have new : (fresh acc x).Nodup ∧ ∀ k, k ∈ fresh acc x ↔ k ∈ acc ∨ k = x := by
      unfold fresh
      split
      case isTrue m => exact ⟨d, fun k => ⟨.inl, fun h => h.elim id fun e => e ▸ m⟩⟩
      case isFalse m =>
        exact ⟨List.pairwise_append.2 ⟨d, by simp, fun a ma b mb => by
          rintro rfl; exact m (by simp only [List.mem_singleton] at mb; exact mb ▸ ma)⟩, fun k => by simp⟩
    have := ih _ new.1
    refine ⟨this.1, ?_⟩
    intro k
    rw [List.foldl_cons, this.2 k, new.2 k, List.mem_cons, or_assoc]

theorem distinct_nodup (ks : List Key) : (distinct ks).Nodup := (distinct_go ks [] .nil).1
theorem mem_distinct (ks : List Key) (k : Key) : k ∈ distinct ks ↔ k ∈ ks := by
  simp [distinct, (distinct_go ks [] .nil).2]

/-- IRIs come before all other terms, and each kind is in the order of its text. -/
def Term.before (a b : Term) : Bool := match a, b with
  | .iri a, .iri b => decide (a < b)
  | .iri _, _ => true
  | _, .iri _ => false
  | a, b => decide (a.text < b.text)

def Key.before : Key → Key → Bool
  | a :: as, b :: bs => if a = b then Key.before as bs else a.before b
  | [], _ :: _ => true
  | _, _ => false

def insert (k : Key) : List Key → List Key
  | [] => [k]
  | j :: rest => if Key.before k j then k :: j :: rest else j :: insert k rest

def sorted (ks : List Key) : List Key := ks.foldr insert []

theorem insert_perm (k : Key) : ∀ ks, (insert k ks).Perm (k :: ks)
  | [] => .refl _
  | j :: rest => by
    unfold insert
    split
    · exact .refl _
    · exact ((insert_perm k rest).cons j).trans (.swap k j rest)

theorem sorted_perm : ∀ ks, (sorted ks).Perm ks
  | [] => .refl _
  | k :: ks => (insert_perm k _).trans ((sorted_perm ks).cons k)

/-- The set of keys, in the order in which Ebo prints it. -/
def Rows.keys (r : Rows) : List Key := sorted (distinct r.bag)

theorem Rows.mem_keys (r : Rows) (k : Key) : k ∈ r.keys ↔ k ∈ r.bag :=
  (sorted_perm _).mem_iff.trans (mem_distinct r.bag k)

theorem Rows.keys_nodup (r : Rows) : r.keys.Nodup :=
  (sorted_perm _).symm.nodup (distinct_nodup r.bag)

/-- Lists in ascending order are equal if they have the same members. -/
theorem ascending_ext : ∀ {as bs : List Nat}, as.Pairwise (· < ·) → bs.Pairwise (· < ·) →
    (∀ i, i ∈ as ↔ i ∈ bs) → as = bs
  | [], [], _, _, _ => rfl
  | [], b :: bs, _, _, e => by simpa using (e b).2
  | a :: as, [], _, _, e => by simpa using (e a).1
  | a :: as, b :: bs, ha, hb, e => by
    rw [List.pairwise_cons] at ha hb
    have ab : a = b := by
      rcases List.mem_cons.1 ((e a).1 (.head _)) with h | h
      · exact h
      · rcases List.mem_cons.1 ((e b).2 (.head _)) with k | k
        · exact k.symm
        · exact absurd (hb.1 a h) (Nat.lt_asymm (ha.1 b k))
    subst ab
    refine congrArg _ (ascending_ext ha.2 hb.2 fun i => ⟨fun h => ?_, fun h => ?_⟩)
    · rcases List.mem_cons.1 ((e i).1 (.tail _ h)) with rfl | k
      · exact absurd (ha.1 _ h) (Nat.lt_irrefl _)
      · exact k
    · rcases List.mem_cons.1 ((e i).2 (.tail _ h)) with rfl | k
      · exact absurd (hb.1 _ h) (Nat.lt_irrefl _)
      · exact k

theorem length_le_of_subset {α : Type} [DecidableEq α] : ∀ {as bs : List α}, as.Nodup →
    (∀ a ∈ as, a ∈ bs) → as.length ≤ bs.length
  | [], _, _, _ => Nat.zero_le _
  | a :: as, bs, d, s => by
    have m : a ∈ bs := s a (.head _)
    have ⟨n, d⟩ := List.nodup_cons.1 d
    have := length_le_of_subset (bs := bs.erase a) d fun x mx =>
      (List.mem_erase_of_ne fun (e : x = a) => n (e ▸ mx)).2 (s x (.tail _ mx))
    have := List.length_pos_of_mem m
    rw [List.length_erase_of_mem m] at *
    simp only [List.length_cons]
    omega

/-! ### The algebra -/

/-- The cell of a key under a column. -/
def cell : List String → Key → String → Option Term
  | c :: cs, t :: ts, name => if c = name then some t else cell cs ts name
  | _, _, _ => none

/-- The cells under some columns, or nothing if one is missing. -/
def pick (columns names : List String) (k : Key) : Option Key := names.mapM (cell columns k)

def shared (a b : List String) : List String := b.filter (· ∈ a)
def extra (a b : List String) : List String := b.filter (· ∉ a)

/-- Whether two keys agree on every column that both have. -/
def agree (a b : List String) (k l : Key) : Bool :=
  (shared a b).all fun c => cell a k c = cell b l c

/-- An admitted key settles all definite rejections of that key. If several
rejections project to the same key, retain the first reason in input order,
then expose the rejected keys in canonical order. -/
private def settleRejected (bag : List Key) (rejections : List RejectedRow) : List RejectedRow :=
  let unique : List RejectedRow := rejections.foldl (init := []) fun kept row =>
    if bag.contains row.key || kept.any (fun old => old.key == row.key) then kept
    else kept ++ [row]
  (sorted (unique.map RejectedRow.key)).filterMap fun key =>
    unique.find? (fun row => row.key == key)

private def projectedRejections (a : Rows) (names : List String) : List RejectedRow :=
  a.rejected.filterMap fun row =>
    (pick a.columns names row.key).map fun key => { row with key := key }

/-- Absence of a candidate key has the row algebra's fallback reason.
A grouped relation, for example, has an implicit count of zero. -/
private def reasonFor (r : Rows) (key : Key) : Option RowReason :=
  if r.bag.contains key then none
  else some (((r.rejected.find? fun row => row.key == key).map (·.reason)).getD r.fallback)

def Rows.join (a b : Rows) : Rows :=
  let names := a.columns ++ extra a.columns b.columns
  let bag := a.bag.flatMap fun k => b.bag.filterMap fun l =>
    if agree a.columns b.columns k l then
      (pick b.columns (extra a.columns b.columns) l).map (k ++ ·)
    else none
  let unmatched : List RejectedRow :=
    if (extra a.columns b.columns).isEmpty then a.keys.filterMap fun key => do
      let partner ← pick a.columns b.columns key
      let reason ← reasonFor b partner
      return ⟨key, reason⟩
    else []
  let inherited := a.rejected.flatMap fun row =>
    let partners := b.keys.filter (agree a.columns b.columns row.key)
    if partners.isEmpty && (extra a.columns b.columns).isEmpty then [row]
    else partners.filterMap fun partner => do
      let fresh ← pick b.columns (extra a.columns b.columns) partner
      return { row with key := row.key ++ fresh }
  -- The right input can enumerate candidates omitted by the left input.
  let candidates : List RejectedRow :=
    if (shared a.columns b.columns).length == a.columns.length then
      b.keys.filterMap fun partner => do
        let key ← pick b.columns a.columns partner
        let reason ← reasonFor a key
        let result ← pick b.columns names partner
        return ⟨result, reason⟩
    else []
  ⟨names, bag, settleRejected bag (unmatched ++ inherited ++ candidates), .missing⟩

def Rows.union (a b : Rows) : Rows :=
  let bag := a.bag ++ b.bag.filterMap (pick b.columns a.columns)
  ⟨a.columns, bag, settleRejected bag (a.rejected ++ projectedRejections b a.columns), .missing⟩

def Rows.minus (a b : Rows) : Rows :=
  let bag := a.bag.filter fun k => !b.bag.any (agree a.columns b.columns k)
  let denied : List RejectedRow := a.keys.filterMap fun key =>
    let witnesses := b.bag.filter (agree a.columns b.columns key)
    if witnesses.isEmpty then none else some ⟨key, .excluded b.columns witnesses⟩
  ⟨a.columns, bag, settleRejected bag (denied ++ a.rejected), .missing⟩

def Rows.project (names : List String) (a : Rows) : Rows :=
  let bag := a.bag.filterMap (pick a.columns names)
  ⟨names, bag, settleRejected bag (projectedRejections a names), .missing⟩

/-- One key for each group with at least `n` different values in a column.
Rejected groups retain every observed distinct value and its witness bag. -/
def Rows.atLeast (n : Nat) (by_ : List String) (column : String) (a : Rows) : Rows :=
  let bag := (distinct (a.bag.filterMap (pick a.columns by_))).filter fun group =>
    decide (n ≤ (distinct (a.bag.filterMap fun k =>
      if pick a.columns by_ k = some group then pick a.columns [column] k else none)).length)
  let denied : List RejectedRow := (distinct (a.bag.filterMap (pick a.columns by_))).filterMap fun group =>
    let values := distinct (a.bag.filterMap fun k =>
      if pick a.columns by_ k = some group then pick a.columns [column] k else none)
    if n ≤ values.length then none else
      let groups : List (Term × List Key) := values.filterMap fun value => match value with
        | [term] => some (term, a.bag.filter fun k =>
            decide (pick a.columns by_ k = some group ∧ pick a.columns [column] k = some value))
        | _ => none
      some ⟨group, .insufficient a.columns column n groups⟩
  ⟨by_, bag, settleRejected bag denied, .insufficient a.columns column n []⟩

theorem Rows.mem_join {a b : Rows} {k : Key} : k ∈ (a.join b).bag ↔
    ∃ l ∈ a.bag, ∃ r ∈ b.bag, agree a.columns b.columns l r = true ∧
      ∃ e, pick b.columns (extra a.columns b.columns) r = some e ∧ k = l ++ e := by
  simp only [join, List.mem_flatMap, List.mem_filterMap]
  refine exists_congr fun l => and_congr_right fun _ => exists_congr fun r =>
    and_congr_right fun _ => ?_
  split
  · simp only [Option.map_eq_some', *, true_and]
    exact exists_congr fun e => and_congr_right fun _ => eq_comm
  · simp [*]

theorem Rows.mem_union {a b : Rows} {k : Key} : k ∈ (a.union b).bag ↔
    k ∈ a.bag ∨ ∃ r ∈ b.bag, pick b.columns a.columns r = some k := by
  simp [union]

theorem Rows.mem_minus {a b : Rows} {k : Key} : k ∈ (a.minus b).bag ↔
    k ∈ a.bag ∧ ∀ r ∈ b.bag, agree a.columns b.columns k r = false := by
  simp [minus]

theorem Rows.mem_project {a : Rows} {names : List String} {k : Key} :
    k ∈ (a.project names).bag ↔ ∃ l ∈ a.bag, pick a.columns names l = some k := by
  simp [project]

theorem Rows.mem_atLeast {a : Rows} {n : Nat} {by_ : List String} {column : String} {k : Key} :
    k ∈ (a.atLeast n by_ column).bag ↔ (∃ l ∈ a.bag, pick a.columns by_ l = some k) ∧
      ∃ vs : List Key, vs.Nodup ∧ n ≤ vs.length ∧ ∀ v, v ∈ vs ↔
        ∃ l ∈ a.bag, pick a.columns by_ l = some k ∧ pick a.columns [column] l = some v := by
  simp only [atLeast, List.mem_filter, mem_distinct, List.mem_filterMap, decide_eq_true_eq]
  refine and_congr_right fun _ => ?_
  let vs := distinct (a.bag.filterMap fun l =>
    if pick a.columns by_ l = some k then pick a.columns [column] l else none)
  have mem (v : Key) : v ∈ vs ↔
      ∃ l ∈ a.bag, pick a.columns by_ l = some k ∧ pick a.columns [column] l = some v := by
    simp only [vs, mem_distinct, List.mem_filterMap]
    exact exists_congr fun l => and_congr_right fun _ => by split <;> simp_all
  constructor
  · exact fun h => ⟨vs, distinct_nodup _, h, mem⟩
  · intro ⟨ws, d, h, m⟩
    exact Nat.le_trans h (length_le_of_subset d fun w x => (mem w).2 ((m w).1 x))

/-! The cells of a joined key are those of its two sides. -/

theorem cell_append (cs ds : List String) : ∀ (k l : Key) (name : String), cs.length = k.length →
    cell (cs ++ ds) (k ++ l) name = (cell cs k name).or (cell ds l name) := by
  induction cs with
  | nil => intro k l name h; cases k <;> simp_all [cell]
  | cons c cs ih =>
    intro k l name h
    cases k with
    | nil => simp at h
    | cons t k =>
      simp only [List.cons_append, cell]
      split
      · rfl
      · exact ih k l name (by simpa using h)

theorem agree_iff {a b : List String} {k l : Key} : agree a b k l = true ↔
    ∀ c, c ∈ a → c ∈ b → cell a k c = cell b l c := by
  simp only [agree, shared, List.all_eq_true, List.mem_filter, decide_eq_true_eq]
  exact ⟨fun h c x y => h c ⟨y, x⟩, fun h c ⟨y, x⟩ => h c x y⟩

/-! ### Composed patterns -/

inductive Plan where
  | body (p : Pattern)
  | project (names : List String) (p : Plan)
  | join (a b : Plan)
  | union (a b : Plan)
  | minus (a b : Plan)
  | atLeast (n : Nat) (by_ : List String) (column : String) (p : Plan)
  deriving DecidableEq, Repr

def Plan.columns : Plan → List String
  | .body p => p.columns
  | .project names _ => names
  | .join a b => a.columns ++ extra a.columns b.columns
  | .union a _ | .minus a _ => a.columns
  | .atLeast _ by_ _ _ => by_

def Plan.predicates : Plan → List String
  | .body p => p.atoms.map (·.p)
  | .project _ p | .atLeast _ _ _ p => p.predicates
  | .join a b | .union a b | .minus a b => a.predicates ++ b.predicates

/-- What the caller says about a snapshot: the graph has every true triple, or
every true triple of some predicates. -/
inductive Coverage where
  | all
  | only (predicates : List String)
  deriving DecidableEq, Repr

def Coverage.has : Coverage → String → Bool
  | .all, _ => true
  | .only ps, p => p ∈ ps

/-- Whether every right side of `-` reads only predicates that are covered.
Only then does this file say what a plan returns. -/
def Plan.settled (c : Coverage) : Plan → Bool
  | .body _ => true
  | .project _ p | .atLeast _ _ _ p => p.settled c
  | .join a b | .union a b => a.settled c && b.settled c
  | .minus a b => a.settled c && b.settled c && b.predicates.all c.has

def Plan.rows (g : Graph) : Plan → Rows
  | .body p => p.rows g
  | .project names p => (p.rows g).project names
  | .join a b => (a.rows g).join (b.rows g)
  | .union a b => (a.rows g).union (b.rows g)
  | .minus a b => (a.rows g).minus (b.rows g)
  | .atLeast n by_ column p => (p.rows g).atLeast n by_ column

/-- The meaning of a plan as a set of keys, without any order of evaluation. -/
def Plan.Key (g : Graph) : Plan → Rdf.Key → Prop
  | .body p, k => ∃ c, Solves g p.atoms (.replicate p.count none) c ∧ p.slots.mapM c.get = some k
  | .project names p, k => ∃ l, p.Key g l ∧ pick p.columns names l = some k
  | .join a b, k => ∃ l, a.Key g l ∧ ∃ r, b.Key g r ∧ agree a.columns b.columns l r = true ∧
      ∃ e, pick b.columns (extra a.columns b.columns) r = some e ∧ k = l ++ e
  | .union a b, k => a.Key g k ∨ ∃ r, b.Key g r ∧ pick b.columns a.columns r = some k
  | .minus a b, k => a.Key g k ∧ ∀ r, b.Key g r → agree a.columns b.columns k r = false
  | .atLeast n by_ column p, k => (∃ l, p.Key g l ∧ pick p.columns by_ l = some k) ∧
      ∃ vs : List Rdf.Key, vs.Nodup ∧ n ≤ vs.length ∧ ∀ v, v ∈ vs ↔
        ∃ l, p.Key g l ∧ pick p.columns by_ l = some k ∧ pick p.columns [column] l = some v

def Plan.Fits : Plan → Prop
  | .body p => p.Fits
  | .project _ p | .atLeast _ _ _ p => p.Fits
  | .join a b | .union a b | .minus a b => a.Fits ∧ b.Fits

theorem Plan.columns_rows (g : Graph) : ∀ p : Plan, (p.rows g).columns = p.columns
  | .body _ | .project .. | .atLeast .. => rfl
  | .join a b => by simp only [rows, Rows.join, columns, columns_rows g a, columns_rows g b]
  | .union a _ | .minus a _ => columns_rows g a

/-- Evaluating a plan gives the keys that it means, for every graph. -/
theorem Plan.mem_rows (g : Graph) : ∀ (p : Plan), p.Fits → ∀ k, k ∈ (p.rows g).bag ↔ p.Key g k
  | .body p, f, k => p.mem_rows f k
  | .project names p, f, k => by
    simp only [rows, Rows.mem_project, Key, mem_rows g p f, columns_rows]
  | .join a b, f, k => by
    simp only [rows, Rows.mem_join, Key, mem_rows g a f.1, mem_rows g b f.2, columns_rows]
  | .union a b, f, k => by
    simp only [rows, Rows.mem_union, Key, mem_rows g a f.1, mem_rows g b f.2, columns_rows]
  | .minus a b, f, k => by
    simp only [rows, Rows.mem_minus, Key, mem_rows g a f.1, mem_rows g b f.2, columns_rows]
  | .atLeast n by_ column p, f, k => by
    simp only [rows, Rows.mem_atLeast, Key, mem_rows g p f, columns_rows]

/-- Order and repeats in the list of triples do not change an answer. -/
theorem Plan.Key.same {g h : Graph} (e : g.Same h) : ∀ (p : Plan) (k : Rdf.Key),
    p.Key g k ↔ p.Key h k := by
  have solves (atoms : List Atom) (b c : Binding) : Solves g atoms b c ↔ Solves h atoms b c := by
    have (x : Atom) : x.holds g c ↔ x.holds h c :=
      ⟨fun ⟨t, m, r⟩ => ⟨t, (e t).1 m, r⟩, fun ⟨t, m, r⟩ => ⟨t, (e t).2 m, r⟩⟩
    exact ⟨fun ⟨l, o, s⟩ => ⟨l, o, fun a m => (this a).1 (s a m)⟩,
      fun ⟨l, o, s⟩ => ⟨l, o, fun a m => (this a).2 (s a m)⟩⟩
  intro p
  induction p with
  | body p => intro k; simp only [Key, solves]
  | project names p ih => intro k; simp only [Key, ih]
  | join a b ia ib | union a b ia ib | minus a b ia ib => intro k; simp only [Key, ia, ib]
  | atLeast n by_ column p ih => intro k; simp only [Key, ih]

end Ebo.Rdf
