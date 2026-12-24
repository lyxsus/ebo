/-
Ebobo's rule programs, and why they find what the reference matcher finds.

Ebobo compiles graph transformations to rules over tables of small whole numbers
(`src/ebobo/graph-rule-ir.ebo` in its own repository, read at commit 196cb8f). The
first part of this file repeats the functions `value`, `unify`, `lower`, `join`,
`derive`, `distinctRows` and `round` from there. A limit that is exceeded gives `none`.

`derive_pattern` says: if RDF terms are numbered, and a table holds the triples of its
predicate, then a rule made from a pattern gives the rows of `Match.lean`, each as often
as it has witnesses and in the same order, or it refuses. `mem_round` says that one round
adds exactly the keys of the patterns to the tables.

Assumed: Ebo's `sortOrder` is a stable sort and `uniqueKeys` keeps each number once
(`Runtime.Right`), the definitions here say what the Ebo module does, and Ebo's
arithmetic is exact on numbers this small. Not covered: the repetition of rounds until
nothing changes, guards on rows with more than equality of terms, and everything that
reads a grid or paints one.
-/
import Ebo.Match

namespace Ebo.RuleIr
open Rdf (Term Triple Graph Port Binding Pattern Solves solve step ascending_ext)

/-! ## The module -/

abbrev Row := List Int
/-- Twelve cells, with `free` in those without a value. -/
abbrev Env := List Int
abbrev Tables := List (List Row)

def free : Int := -999

/-- A relation with its arguments. A number from 0 on is itself, and `-1` to `-12` are
the variables. -/
structure Atom where
  rel : Nat
  args : List Int

structure Guard where
  op : String
  left : Int
  right : Int

structure Rule where
  head : Atom
  body : List Atom
  guards : List Guard := []

/-- What the module takes from Ebo's standard library. -/
structure Runtime where
  sortOrder : List Int → List Nat
  uniqueKeys : List Int → List Int

def value (t : Int) (e : Env) : Int := if 0 ≤ t then t else e.getD (-t - 1).toNat free

def fits (t v : Int) (e : Env) : Bool :=
  if 0 ≤ t then t == v
  else if e.getD (-t - 1).toNat free = free then true else e.getD (-t - 1).toNat free == v

def assign (t v : Int) (e : Env) : Env :=
  if 0 ≤ t then e else (List.range 12).map fun (i : Nat) =>
    if (i : Int) = -t - 1 then v else e.getD i free

def unify : List Int → Row → Env → Option Env
  | t :: ts, v :: vs, e => if fits t v e then unify ts vs (assign t v e) else none
  | _, _, e => some e

def powers : List Int := [1, 32, 1024, 32768]

def joinKey (row : Row) (ps : List Nat) : Int :=
  (ps.zipIdx.map fun (p, i) => row.getD p 0 * powers.getD i 0).sum

def lowerStep (keys : List Int) (k : Int) (s : Nat × Nat) : Nat × Nat :=
  if s.2 ≤ s.1 then s else
    let m := (s.1 + s.2) / 2
    if keys.getD m 0 < k then (m + 1, s.2) else (s.1, m)

def iterate {α : Type} (f : α → α) : Nat → α → α
  | 0, a => a
  | n + 1, a => iterate f n (f a)

/-- The first place in a sorted list whose number is not below `k`. -/
def lower (keys : List Int) (k : Int) : Nat := (iterate (lowerStep keys k) 14 (0, keys.length)).1

/-- The rows whose columns `ps` agree with `e`, found by two searches. -/
def matched (R : Runtime) (rows : List Row) (ps : List Nat) (args : List Int) (e : Env) :
    List Row :=
  let ks := rows.map (joinKey · ps)
  let order := R.sortOrder ks
  let sk := order.map (ks.getD · 0)
  let q := joinKey (args.map (value · e)) ps
  let l := lower sk q
  let h := lower sk (q + 1)
  (List.range (h - l)).map fun i => rows.getD (order.getD (l + i) 0) []

def boundColumns (args : List Int) (e : Env) : List Nat :=
  (List.range args.length).filter fun i => value (args.getD i 0) e != free

def join (R : Runtime) (db : Tables) (envs : List Env) (a : Atom) : Option (List Env) :=
  match envs with
  | [] => some []
  | first :: _ =>
    let ps := boundColumns a.args first
    let sets := envs.map fun e => (e, matched R (db.getD a.rel []) ps a.args e)
    if (sets.map (·.2.length)).sum ≤ 200000 then
      let ys := sets.flatMap fun (e, rows) => rows.filterMap (unify a.args · e)
      if ys.length ≤ 4096 then some ys else none
    else none

def Guard.holds (g : Guard) (e : Env) : Bool :=
  let (a, b) := (value g.left e, value g.right e)
  match g.op with
  | "eq" => a == b
  | "ne" => a != b
  | "lt" => a < b
  | "le" => a ≤ b
  | "gt" => a > b
  | _ => a ≥ b

def derive (R : Runtime) (r : Rule) (db : Tables) : Option (List Row) :=
  (r.body.foldlM (join R db) [List.replicate 12 free]).map fun envs =>
    (envs.filter fun e => r.guards.all (·.holds e)).map fun e => r.head.args.map (value · e)

def rowKey (row : Row) : Int := joinKey row (List.range row.length)

/-- A row again from its key. -/
def digits (n : Nat) (k : Int) : Row :=
  (List.range n).map fun i => k / powers.getD i 0 - 32 * (k / (32 * powers.getD i 0))

def distinctRows (R : Runtime) (rows : List Row) : List Row :=
  match rows with
  | [] => []
  | row :: _ => (R.uniqueKeys (rows.map rowKey)).map (digits row.length)

/-- One round: every rule reads the old tables. The first four are never written. -/
def round (R : Runtime) (rules : List Rule) (db : Tables) : Option Tables := do
  let rs ← rules.mapM fun r => (derive R r db).map fun rows => (r.head.rel, rows)
  let next := (List.range 11).map fun i =>
    if i < 4 then db.getD i [] else
      distinctRows R (db.getD i [] ++ (rs.filter (·.1 = i)).flatMap (·.2))
  if next.all (·.length ≤ 4096) then some next else none

/-- What is assumed about Ebo's standard library. -/
structure Runtime.Right (R : Runtime) : Prop where
  perm : ∀ ks, (R.sortOrder ks).Perm (List.range ks.length)
  /-- Equal keys keep their order. -/
  stable : ∀ ks, (R.sortOrder ks).Pairwise fun a b =>
    ks.getD a 0 < ks.getD b 0 ∨ ks.getD a 0 = ks.getD b 0 ∧ a < b
  mem_unique : ∀ ks k, k ∈ R.uniqueKeys ks ↔ k ∈ ks
  nodup_unique : ∀ ks, (R.uniqueKeys ks).Nodup

/-! ## The search -/

/-- What stays true while `lower` halves its range. -/
structure Halving (keys : List Int) (k : Int) (s : Nat × Nat) : Prop where
  order : s.1 ≤ s.2
  most : s.2 ≤ keys.length
  below : ∀ i < s.1, keys.getD i 0 < k
  above : ∀ i, s.2 ≤ i → i < keys.length → k ≤ keys.getD i 0

theorem lowerStep_halves {keys : List Int} {k : Int} {s : Nat × Nat}
    (up : ∀ i j, i ≤ j → j < keys.length → keys.getD i 0 ≤ keys.getD j 0)
    (h : Halving keys k s) : Halving keys k (lowerStep keys k s) ∧
      (lowerStep keys k s).2 - (lowerStep keys k s).1 ≤ (s.2 - s.1) / 2 := by
  obtain ⟨lo, hi⟩ := s
  have ⟨o, m, b, a⟩ := h
  simp only at o m b a
  unfold lowerStep
  simp only
  split
  · exact ⟨h, by simp only; omega⟩
  · split
    · rename_i c
      refine ⟨⟨by simp only; omega, m, fun i l => ?_, a⟩, by simp only; omega⟩
      exact Int.lt_of_le_of_lt (up i _ (by simp only at l; omega) (by omega)) c
    · rename_i c
      refine ⟨⟨by simp only; omega, by simp only; omega, b, fun i l n => ?_⟩, by simp only; omega⟩
      exact Int.le_trans (Int.not_lt.1 c) (up _ i l n)

theorem iterate_halves {keys : List Int} {k : Int}
    (up : ∀ i j, i ≤ j → j < keys.length → keys.getD i 0 ≤ keys.getD j 0) :
    ∀ (n : Nat) (s : Nat × Nat), Halving keys k s → s.2 - s.1 < 2 ^ n →
      Halving keys k (iterate (lowerStep keys k) n s) ∧
        (iterate (lowerStep keys k) n s).2 = (iterate (lowerStep keys k) n s).1
  | 0, s, h, l => ⟨h, by have := h.order; simp only [iterate]; omega⟩
  | n + 1, s, h, l => by
    have ⟨a, b⟩ := lowerStep_halves up h
    exact iterate_halves up n _ a (by rw [Nat.pow_succ] at l; omega)

/-- `lower` splits a sorted list where the numbers stop to be below `k`. -/
theorem lower_spec {keys : List Int} {k : Int} (few : keys.length < 2 ^ 14)
    (up : ∀ i j, i ≤ j → j < keys.length → keys.getD i 0 ≤ keys.getD j 0) :
    lower keys k ≤ keys.length ∧ (∀ i < lower keys k, keys.getD i 0 < k) ∧
      ∀ i, lower keys k ≤ i → i < keys.length → k ≤ keys.getD i 0 := by
  have ⟨h, e⟩ := iterate_halves (k := k) up 14 (0, keys.length)
    ⟨Nat.zero_le _, Nat.le_refl _, fun i l => absurd l (Nat.not_lt_zero _),
      fun i l n => absurd n (Nat.not_lt.2 l)⟩ (by simpa using few)
  unfold lower
  exact ⟨e ▸ h.most, h.below, e ▸ h.above⟩

attribute [local irreducible] lower

theorem range_map_getD {α : Type} (l : List α) (d : α) :
    (List.range l.length).map (l.getD · d) = l :=
  List.ext_getElem (by simp) fun i _ h => by simp [h]

/-- The two searches find the rows with the right key, in the order of the table. -/
theorem matched_eq {R : Runtime} (right : R.Right) {rows : List Row}
    (few : rows.length < 2 ^ 14) (ps : List Nat) (args : List Int) (e : Env) :
    matched R rows ps args e =
      rows.filter fun row => joinKey row ps == joinKey (args.map (value · e)) ps := by
  simp only [matched]
  generalize hq : joinKey (args.map (value · e)) ps = q
  generalize hk : rows.map (joinKey · ps) = ks
  have lk : ks.length = rows.length := by simp [← hk]
  have perm := right.perm ks
  have stable := right.stable ks
  generalize R.sortOrder ks = order at perm stable ⊢
  have lo : order.length = rows.length := by rw [perm.length_eq, List.length_range, lk]
  generalize hs : order.map (ks.getD · 0) = sk
  have ls : sk.length = rows.length := by simp [← hs, lo]
  have at_ : ∀ i, i < rows.length → sk.getD i 0 = ks.getD (order.getD i 0) 0 := fun i h => by
    simp [← hs, List.getD_eq_getElem?_getD, List.getElem?_map, lo ▸ h]
  have up : ∀ i j, i ≤ j → j < sk.length → sk.getD i 0 ≤ sk.getD j 0 := fun i j l h => by
    rcases Nat.lt_or_eq_of_le l with l | rfl
    · rw [ls] at h
      rw [at_ i (by omega), at_ j h]
      have := List.pairwise_iff_getElem.1 stable i j (by omega) (by omega) l
      simp only [List.getD_eq_getElem?_getD, List.getElem?_eq_getElem (lo ▸ h : j < order.length),
        List.getElem?_eq_getElem (by omega : i < order.length), Option.getD_some]
      simp only [List.getD_eq_getElem?_getD] at this
      omega
    · exact Int.le_refl _
  have ⟨la, lb, lc⟩ := lower_spec (k := q) (by omega) up
  have ⟨ha, hb, hc⟩ := lower_spec (k := q + 1) (by omega) up
  generalize lower sk q = l at la lb lc ⊢
  generalize lower sk (q + 1) = h at ha hb hc ⊢
  -- The places between the two searches are those with the key.
  have slice : (List.range (h - l)).map (fun i => order.getD (l + i) 0) =
      (List.range rows.length).filter fun i => ks.getD i 0 == q := by
    apply ascending_ext
    · rw [List.pairwise_iff_getElem]
      intro i j hi hj lt
      simp only [List.length_map, List.length_range] at hi hj
      simp only [List.getElem_map, List.getElem_range]
      have ki := at_ (l + i) (by omega)
      have kj := at_ (l + j) (by omega)
      have a := hb (l + i) (by omega)
      have b := lc (l + i) (by omega) (by omega)
      have c := hb (l + j) (by omega)
      have d := lc (l + j) (by omega) (by omega)
      have := List.pairwise_iff_getElem.1 stable (l + i) (l + j) (by omega) (by omega) (by omega)
      simp only [List.getD_eq_getElem?_getD,
        List.getElem?_eq_getElem (by omega : l + i < order.length),
        List.getElem?_eq_getElem (by omega : l + j < order.length), Option.getD_some]
        at this ki kj a b c d ⊢
      omega
    · exact List.pairwise_lt_range.filter _
    · intro n
      simp only [List.mem_map, List.mem_range, List.mem_filter, beq_iff_eq]
      constructor
      · rintro ⟨i, hi, rfl⟩
        have a := hb (l + i) (by omega)
        have b := lc (l + i) (by omega) (by omega)
        rw [at_ _ (by omega)] at a b
        refine ⟨?_, by omega⟩
        have : order.getD (l + i) 0 ∈ order := by
          simp [List.getD_eq_getElem?_getD, List.getElem?_eq_getElem (by omega : l + i < order.length)]
        simpa [lk] using perm.mem_iff.1 this
      · rintro ⟨hn, k⟩
        obtain ⟨i, hi, e⟩ := List.getElem_of_mem (perm.mem_iff.2 (by simpa [lk] using hn))
        have g : order.getD i 0 = n := by
          simp [List.getD_eq_getElem?_getD, List.getElem?_eq_getElem hi, e]
        have s := at_ i (by omega)
        rw [g, k] at s
        have a : l ≤ i := Nat.le_of_not_lt fun c => by have := lb i c; omega
        have b : i < h := Nat.lt_of_not_le fun c => by have := hc i c (by omega); omega
        exact ⟨i - l, by omega, by rw [Nat.add_sub_cancel' a]; exact g⟩
  have back : rows = (List.range rows.length).map (rows.getD · []) := (range_map_getD ..).symm
  calc (List.range (h - l)).map (fun i => rows.getD (order.getD (l + i) 0) [])
      = ((List.range (h - l)).map fun i => order.getD (l + i) 0).map (rows.getD · []) := by
        simp [Function.comp_def]
    _ = ((List.range rows.length).filter fun i => ks.getD i 0 == q).map (rows.getD · []) := by
        rw [slice]
    _ = _ := by
        conv => rhs; rw [back]
        rw [List.filter_map]
        congr 1
        apply List.filter_congr
        intro i m
        have m := List.mem_range.1 m
        simp [← hk, List.getD_eq_getElem?_getD, m]

/-! ## Numbers for terms -/

theorem flatMap_congr {α β : Type} {f g : α → List β} : ∀ {l : List α},
    (∀ a ∈ l, f a = g a) → l.flatMap f = l.flatMap g
  | [], _ => rfl
  | a :: l, h => by
    simp only [List.flatMap_cons, h a (.head _), flatMap_congr fun b m => h b (.tail _ m)]

theorem filterMap_congr {α β : Type} {f g : α → Option β} : ∀ {l : List α},
    (∀ a ∈ l, f a = g a) → l.filterMap f = l.filterMap g
  | [], _ => rfl
  | a :: l, h => by
    simp only [List.filterMap_cons, h a (.head _), filterMap_congr fun b m => h b (.tail _ m)]

/-- The terms that `S` holds of have numbers of their own that are not negative. -/
structure Codes (S : Term → Prop) (enc : Term → Int) : Prop where
  positive : ∀ t, S t → 0 ≤ enc t
  injective : ∀ t u, S t → S u → enc t = enc u → t = u

section
variable (enc : Term → Int) (rel : String → Nat)

def cellOf : Option Term → Int
  | some t => enc t
  | none => free

/-- A binding of at most 12 variables as an environment. -/
def envOf (b : Binding) : Env := (List.range 12).map fun i => cellOf enc (b.get i)

def portOf : Port → Int
  | .var i => -(i : Int) - 1
  | .const t => enc t

def atomOf (a : Rdf.Atom) : Atom := ⟨rel a.p, [portOf enc a.s, portOf enc a.o]⟩

/-- The rule of a pattern, which writes the public variables into `head`. -/
def ruleOf (head : Nat) (p : Pattern) : Rule :=
  ⟨⟨head, p.slots.map fun (i : Nat) => -(i : Int) - 1⟩, p.atoms.map (atomOf enc rel), []⟩

/-- The table of a predicate, in the order of the graph. -/
def tableOf (g : Graph) (p : String) : List Row :=
  g.filterMap fun t => if p = t.p then some [enc t.s, enc t.o] else none
end

section
variable {S : Term → Prop} {enc : Term → Int} {rel : String → Nat}

/-- A port that the environment has room for, with a term that has a number. -/
def Allowed (S : Term → Prop) : Port → Prop
  | .var i => i < 12
  | .const t => S t

def Held (S : Term → Prop) (b : Binding) : Prop := ∀ i t, b.get i = some t → S t

theorem getD_envOf (b : Binding) {i : Nat} (h : i < 12) :
    (envOf enc b).getD i free = cellOf enc (b.get i) := by
  simp [envOf, List.getD_eq_getElem?_getD, h]

theorem var_index (i : Nat) : (-(-(i : Int) - 1) - 1).toNat = i := by omega

theorem not_var (i : Nat) : ¬ 0 ≤ -(i : Int) - 1 := by omega

theorem cellOf_free (c : Codes S enc) {t : Term} (s : S t) : enc t ≠ free := by
  have := c.positive t s
  unfold free; omega

theorem value_portOf (c : Codes S enc) {p : Port} (a : Allowed S p) (b : Binding) :
    value (portOf enc p) (envOf enc b) = cellOf enc (p.eval b) := by
  cases p with
  | var i => simp only [value, portOf, not_var, if_false, var_index, getD_envOf b a, Port.eval]
  | const t => simp only [value, portOf, c.positive t a, if_true, Port.eval, cellOf]

/-- Matching one column does what `bind` does with a port. -/
theorem unify_port (c : Codes S enc) {p : Port} (a : Allowed S p) {b : Binding}
    (held : Held S b) (f : p.fits b.length) {t : Term} (s : S t) :
    (if fits (portOf enc p) (enc t) (envOf enc b) then
      some (assign (portOf enc p) (enc t) (envOf enc b)) else none) =
      (Rdf.bind p t b).map (envOf enc) := by
  cases p with
  | const u =>
    simp only [fits, assign, portOf, c.positive u a, if_true, Rdf.bind, beq_iff_eq]
    by_cases e : u = t
    · simp [e]
    · have : enc u ≠ enc t := fun h => e (c.injective u t a s h)
      simp [e, this]
  | var i =>
    simp only [fits, assign, portOf, not_var, if_false, var_index, getD_envOf b a, Rdf.bind]
    cases g : b.get i with
    | none =>
      simp only [cellOf, if_true, Option.map_some']
      congr 1
      unfold envOf
      apply List.map_congr_left
      intro j m
      have m := List.mem_range.1 m
      rw [Binding.get_set f]
      have : ((j : Int) = -(-(i : Int) - 1) - 1) ↔ i = j := by omega
      simp only [this]
      split
      · rename_i q; simp [q, cellOf]
      · rename_i q; simp [List.getD_eq_getElem?_getD, m, cellOf, Ne.symm q]
    | some u =>
      have su := held i u g
      simp only [cellOf, cellOf_free c su, if_false, beq_iff_eq]
      by_cases e : u = t
      · subst e
        simp only [if_true, Option.map_some', Option.some.injEq]
        unfold envOf
        apply List.map_congr_left
        intro j m
        have m := List.mem_range.1 m
        have : ((j : Int) = -(-(i : Int) - 1) - 1) ↔ i = j := by omega
        simp only [this]
        split
        · rename_i q; subst q; simp [g, cellOf]
        · simp [List.getD_eq_getElem?_getD, m]
      · have : enc u ≠ enc t := fun h => e (c.injective u t su s h)
        simp [e, this]

/-- Matching a row of a table does what `step` does with its triple. -/
theorem unify_atom (c : Codes S enc) {a : Rdf.Atom} (as_ : Allowed S a.s) (ao : Allowed S a.o)
    {b : Binding} (held : Held S b) (f : a.fits b.length) {t : Triple} (s : S t.s) (o : S t.o) :
    unify (atomOf enc rel a).args [enc t.s, enc t.o] (envOf enc b) =
      ((Rdf.bind a.s t.s b).bind (Rdf.bind a.o t.o)).map (envOf enc) := by
  have first := unify_port c as_ held f.1 s
  simp only [atomOf, unify]
  cases h : Rdf.bind a.s t.s b with
  | none =>
    rw [h] at first
    split
    · rename_i q; simp [q] at first
    · rfl
  | some d =>
    rw [h] at first
    split
    · rename_i q
      simp only [q, if_true, Option.map_some', Option.some.injEq] at first
      rw [first]
      have facts := Rdf.bind_facts f.1 h
      refine unify_port c ao (fun i u g => ?_) (facts.1.1 ▸ f.2) o
      rcases facts.2.2 i u g with g | g
      · exact held i u g
      · cases p : a.s with
        | const _ => simp [p, Port.has] at g
        | var j =>
          have e := facts.2.1
          simp only [p, Port.has] at g
          simp only [p, Port.eval, g] at e
          rename_i g'
          rw [g'] at e
          cases e; exact s
    · rename_i q; simp [q] at first

theorem getD_mem {l : List Row} {r : Row} (h : r ∈ l) : ∃ i < l.length, l.getD i [] = r := by
  obtain ⟨i, hi, e⟩ := List.getElem_of_mem h
  exact ⟨i, hi, by simp [List.getD_eq_getElem?_getD, hi, e]⟩

/-- A row that matches agrees with the environment on every bound column. -/
theorem key_of_match (c : Codes S enc) {a : Rdf.Atom} (as_ : Allowed S a.s)
    (ao : Allowed S a.o) {b d : Binding} (f : a.fits b.length) {t : Triple}
    (h : (Rdf.bind a.s t.s b).bind (Rdf.bind a.o t.o) = some d) {ps : List Nat}
    (bound : ∀ i ∈ ps, (i = 0 ∧ ∃ u, a.s.eval b = some u) ∨ i = 1 ∧ ∃ u, a.o.eval b = some u) :
    joinKey [enc t.s, enc t.o] ps =
      joinKey ((atomOf enc rel a).args.map (value · (envOf enc b))) ps := by
  obtain ⟨m, x, y⟩ := Option.bind_eq_some.1 h
  have p := Rdf.bind_facts f.1 x
  have q := Rdf.bind_facts (p.1.1 ▸ f.2) y
  unfold joinKey
  congr 1
  apply List.map_congr_left
  rintro ⟨i, k⟩ mem
  have mi : i ∈ ps := (List.mem_zipIdx mem).2.2 ▸ List.getElem_mem _
  congr 1
  simp only [atomOf, List.map_cons, List.map_nil, value_portOf c as_, value_portOf c ao]
  rcases bound i mi with ⟨rfl, u, e⟩ | ⟨rfl, u, e⟩
  · have := (Port.eval_mono p.1 e).symm.trans p.2.1
    cases this; simp [e, cellOf]
  · have := (Port.eval_mono (p.1.trans q.1) e).symm.trans q.2.1
    cases this; simp [e, cellOf]

/-- The relation of each predicate, and terms with numbers throughout. -/
structure Loaded (S : Term → Prop) (enc : Term → Int) (rel : String → Nat) (g : Graph)
    (db : Tables) (atoms : List Rdf.Atom) : Prop where
  codes : Codes S enc
  graph : ∀ t ∈ g, S t.s ∧ S t.o
  ports : ∀ a ∈ atoms, Allowed S a.s ∧ Allowed S a.o
  tables : ∀ a ∈ atoms, db.getD (rel a.p) [] = tableOf enc g a.p
  small : g.length < 2 ^ 14

theorem Loaded.mono {g : Graph} {db : Tables} {as bs : List Rdf.Atom}
    (h : Loaded S enc rel g db bs) (m : ∀ a ∈ as, a ∈ bs) : Loaded S enc rel g db as :=
  ⟨h.codes, h.graph, fun a x => h.ports a (m a x), fun a x => h.tables a (m a x), h.small⟩

theorem solve_append (g : Graph) (a : Rdf.Atom) : ∀ (atoms : List Rdf.Atom) (b : Binding),
    solve g (atoms ++ [a]) b = (solve g atoms b).flatMap (step g a)
  | [], b => by simp [solve, List.flatMap_singleton']
  | x :: rest, b => by
    simp only [List.cons_append, solve, List.flatMap_assoc]
    rw [show solve g (rest ++ [a]) = fun d => (solve g rest d).flatMap (step g a) from
      funext (solve_append g a rest)]

/-- Joining one more atom does to the environments what the reference matcher does to
the bindings. -/
theorem join_step {R : Runtime} (right : R.Right) {g : Graph} {db : Tables}
    {done : List Rdf.Atom} {a : Rdf.Atom} (ok : Loaded S enc rel g db (done ++ [a])) {n : Nat}
    (f : ∀ x ∈ done ++ [a], x.fits n) {ys : List Env}
    (h : join R db ((solve g done (.replicate n none)).map (envOf enc)) (atomOf enc rel a) =
      some ys) :
    ys = (solve g (done ++ [a]) (.replicate n none)).map (envOf enc) := by
  have fd : ∀ x ∈ done, x.fits n := fun x m => f x (List.mem_append_left _ m)
  have fa : a.fits n := f a (by simp)
  have ⟨as_, ao⟩ := ok.ports a (by simp)
  have total : ∀ b ∈ solve g done (.replicate n none),
      ∀ i, (∃ t, b.get i = some t) ↔ ∃ x ∈ done, x.has i :=
    fun b m i => Rdf.solve_total fd m i
  have solves : ∀ b ∈ solve g done (.replicate n none), Solves g done (.replicate n none) b :=
    fun b m => (Rdf.solve_iff g done _ b (by simpa using fd)).1 m
  have held : ∀ b ∈ solve g done (.replicate n none), Held S b := fun b m i t e => by
    obtain ⟨x, mx, hx⟩ := (total b m i).1 ⟨t, e⟩
    obtain ⟨u, mu, _, es, eo⟩ := (solves b m).holds x mx
    have ⟨ss, so⟩ := ok.graph u mu
    rcases hx with hx | hx
    · cases p : x.s with
      | const _ => simp [p, Port.has] at hx
      | var j =>
        simp only [p, Port.has] at hx
        subst hx
        simp only [p, Port.eval, e, Option.some.injEq] at es
        exact es ▸ ss
    · cases p : x.o with
      | const _ => simp [p, Port.has] at hx
      | var j =>
        simp only [p, Port.has] at hx
        subst hx
        simp only [p, Port.eval, e, Option.some.injEq] at eo
        exact eo ▸ so
  have len : ∀ b ∈ solve g done (.replicate n none), b.length = n := fun b m => by
    simpa using (solves b m).le.1.symm
  rw [solve_append]
  generalize solve g done (.replicate n none) = bs at h total held len
  cases bs with
  | nil => simpa [join] using h.symm
  | cons first rest =>
    have open_ : join R db ((first :: rest).map (envOf enc)) (atomOf enc rel a) =
        let ps := boundColumns (atomOf enc rel a).args (envOf enc first)
        let sets := ((first :: rest).map (envOf enc)).map fun e =>
          (e, matched R (db.getD (atomOf enc rel a).rel []) ps (atomOf enc rel a).args e)
        if (sets.map (·.2.length)).sum ≤ 200000 then
          let ys := sets.flatMap fun (e, rows) =>
            rows.filterMap (unify (atomOf enc rel a).args · e)
          if ys.length ≤ 4096 then some ys else none
        else none := rfl
    rw [open_] at h
    simp only at h
    split at h
    · split at h
      · simp only [Option.some.injEq] at h
        rw [← h, List.map_flatMap]
        simp only [List.flatMap_map]
        apply flatMap_congr
        intro b m
        have table : db.getD (atomOf enc rel a).rel [] = tableOf enc g a.p := ok.tables a (by simp)
        have fb : a.fits b.length := (len b m).symm ▸ fa
        have small : (tableOf enc g a.p).length < 2 ^ 14 :=
          Nat.lt_of_le_of_lt (List.length_filterMap_le ..) ok.small
        rw [table, matched_eq right small, List.filterMap_filter]
        simp only [tableOf, step, List.filterMap_filterMap, List.map_filterMap]
        apply filterMap_congr
        intro t mt
        have ⟨ss, so⟩ := ok.graph t mt
        by_cases e : a.p = t.p
        · simp only [e, if_true, Option.some_bind]
          rw [unify_atom ok.codes as_ ao (held b m) fb ss so]
          cases q : (Rdf.bind a.s t.s b).bind (Rdf.bind a.o t.o) with
          | none => simp
          | some d =>
            rw [key_of_match (rel := rel) ok.codes as_ ao fb q]
            · simp
            · intro i mi
              simp only [boundColumns, List.mem_filter, List.mem_range, bne_iff_ne] at mi
              have same : ∀ i, (∃ u, first.get i = some u) → ∃ u, b.get i = some u :=
                fun i x => (total b m i).2 ((total first (.head _) i).1 x)
              have port : ∀ p : Port, Allowed S p → value (portOf enc p) (envOf enc first) ≠ free →
                  ∃ u, p.eval b = some u := fun p al ne => by
                rw [value_portOf ok.codes al] at ne
                cases p with
                | const u => exact ⟨u, rfl⟩
                | var j =>
                  apply same
                  simp only [Port.eval] at ne
                  cases r : first.get j with
                  | none => simp [r, cellOf] at ne
                  | some u => exact ⟨u, rfl⟩
              have ⟨lt, ne⟩ := mi
              simp only [atomOf, List.length_cons, List.length_nil] at lt
              rcases (by omega : i = 0 ∨ i = 1) with rfl | rfl
              · exact .inl ⟨rfl, port _ as_ (by simpa [atomOf] using ne)⟩
              · exact .inr ⟨rfl, port _ ao (by simpa [atomOf] using ne)⟩
        · simp [e]
      · simp at h
    · simp at h

theorem joins {R : Runtime} (right : R.Right) {g : Graph} {db : Tables} {n : Nat} :
    ∀ (rest done : List Rdf.Atom), Loaded S enc rel g db (done ++ rest) →
      (∀ x ∈ done ++ rest, x.fits n) → ∀ ys,
      (rest.map (atomOf enc rel)).foldlM (join R db)
        ((solve g done (.replicate n none)).map (envOf enc)) = some ys →
      ys = (solve g (done ++ rest) (.replicate n none)).map (envOf enc)
  | [], done, _, _, ys, h => by simpa using h.symm
  | a :: rest, done, ok, f, ys, h => by
    simp only [List.map_cons, List.foldlM_cons, Option.bind_eq_bind, Option.bind_eq_some] at h
    obtain ⟨zs, first, more⟩ := h
    rw [List.append_cons] at ok f ⊢
    have part : ∀ x ∈ done ++ [a], x ∈ done ++ [a] ++ rest := fun x => List.mem_append_left _
    rw [join_step right (ok.mono part) (fun x m => f x (part x m)) first] at more
    exact joins right rest (done ++ [a]) ok f ys more

/-- Every public variable is in the body. -/
def Safe (p : Pattern) : Prop := ∀ i ∈ p.slots, i < 12 ∧ ∃ a ∈ p.atoms, a.has i

theorem empty_env (n : Nat) : envOf enc (.replicate n none) = List.replicate 12 free := by
  have : ∀ i, Binding.get (.replicate n none) i = none := fun i => by
    simp only [Binding.get, List.getElem?_replicate]
    split <;> rfl
  simp only [envOf, this, cellOf]
  rfl

/-- **The refinement.** Ebobo's rule for a pattern gives the rows of the reference
matcher as numbers, in the same order and each as often, or it refuses. -/
theorem derive_pattern {R : Runtime} (right : R.Right) {g : Graph} {db : Tables} {p : Pattern}
    {head : Nat} (fits : p.Fits) (safe : Safe p) (ok : Loaded S enc rel g db p.atoms)
    {rows : List Row} (h : derive R (ruleOf enc rel head p) db = some rows) :
    rows = (p.rows g).bag.map (·.map enc) := by
  simp only [derive, ruleOf, Option.map_eq_some'] at h
  obtain ⟨envs, found, h⟩ := h
  rw [← empty_env (enc := enc) p.count] at found
  have e := joins right (n := p.count) p.atoms [] (by simpa using ok) (by simpa using fits.2) envs
    (by simpa [solve] using found)
  simp only [List.nil_append] at e
  subst e
  rw [← h]
  simp only [List.all_nil, List.filter_eq_self.2 fun _ _ => rfl, Rdf.Pattern.rows, List.map_map, List.map_filterMap]
  rw [← List.filterMap_eq_map]
  apply filterMap_congr
  intro b m
  have cells : ∀ slots : List Nat, (∀ i ∈ slots, i < 12 ∧ ∃ t, b.get i = some t) →
      some (slots.map fun (i : Nat) => value (-(i : Int) - 1) (envOf enc b)) =
        (slots.mapM b.get).map (·.map enc) := by
    intro slots
    induction slots with
    | nil => intro _; rfl
    | cons i rest ih =>
      intro all
      have ⟨lt, t, e⟩ := all i (.head _)
      have ih := ih fun j m => all j (.tail _ m)
      cases r : rest.mapM b.get with
      | none => simp [r] at ih
      | some ts =>
        simp only [r, Option.map_some', Option.some.injEq] at ih
        have v : value (-(i : Int) - 1) (envOf enc b) = enc t := by
          have := value_portOf ok.codes (p := .var i) lt b
          simpa only [portOf, Port.eval, e, cellOf] using this
        simp only [List.map_cons, v, ih, List.mapM_cons, e, r]
        rfl
  simpa [Function.comp_def] using cells p.slots fun i mi =>
    ⟨(safe i mi).1, (Rdf.solve_total fits.2 m i).2 (safe i mi).2⟩
end

/-! ## Tables without repetition -/

/-- A row that a table can hold: at most four numbers from 0 to 31. -/
def Small (n : Nat) (row : Row) : Prop := row.length = n ∧ ∀ v ∈ row, 0 ≤ v ∧ v < 32

theorem digits_key {n : Nat} (few : n ≤ 4) {row : Row} (s : Small n row) :
    digits n (rowKey row) = row := by
  obtain ⟨rfl, all⟩ := s
  match row, few, all with
  | [], _, _ => rfl
  | [a], _, all =>
    have := all a (by simp)
    simp [digits, rowKey, joinKey, powers, List.range_succ, List.zipIdx]
    omega
  | [a, b], _, all =>
    have := all a (by simp); have := all b (by simp)
    simp [digits, rowKey, joinKey, powers, List.range_succ, List.zipIdx]
    omega
  | [a, b, c], _, all =>
    have := all a (by simp); have := all b (by simp); have := all c (by simp)
    simp [digits, rowKey, joinKey, powers, List.range_succ, List.zipIdx]
    omega
  | [a, b, c, d], _, all =>
    have := all a (by simp); have := all b (by simp); have := all c (by simp)
    have := all d (by simp)
    simp [digits, rowKey, joinKey, powers, List.range_succ, List.zipIdx]
    omega

/-- `distinctRows` keeps the rows and drops repetitions. -/
theorem distinctRows_spec {R : Runtime} (right : R.Right) {n : Nat} (few : n ≤ 4)
    {rows : List Row} (all : ∀ r ∈ rows, Small n r) :
    (∀ r, r ∈ distinctRows R rows ↔ r ∈ rows) ∧ (distinctRows R rows).Nodup := by
  cases rows with
  | nil => simp [distinctRows]
  | cons first rest =>
    have len : first.length = n := (all first (.head _)).1
    simp only [distinctRows, len]
    generalize first :: rest = rows at all
    have back : ∀ k ∈ R.uniqueKeys (rows.map rowKey), ∃ r ∈ rows, rowKey r = k ∧
        digits n k = r := fun k m => by
      obtain ⟨r, mr, rfl⟩ := List.mem_map.1 ((right.mem_unique ..).1 m)
      exact ⟨r, mr, rfl, digits_key few (all r mr)⟩
    constructor
    · intro r
      rw [List.mem_map]
      constructor
      · rintro ⟨k, m, rfl⟩
        obtain ⟨r, mr, _, e⟩ := back k m
        exact e ▸ mr
      · exact fun m => ⟨rowKey r, (right.mem_unique ..).2 (List.mem_map_of_mem m),
          digits_key few (all r m)⟩
    · have d := right.nodup_unique (rows.map rowKey)
      have inj : ∀ a ∈ R.uniqueKeys (rows.map rowKey), ∀ b ∈ R.uniqueKeys (rows.map rowKey),
          digits n a = digits n b → a = b := fun a ma b mb e => by
        obtain ⟨r, _, ra, da⟩ := back a ma
        obtain ⟨q, _, qb, db⟩ := back b mb
        rw [← ra, ← qb, ← da, ← db, e]
      exact List.pairwise_map.2 (d.imp_of_mem fun {a b} ma mb ne e => ne (inj a ma b mb e))

/-! ## A round -/

section
variable {S : Term → Prop} {enc : Term → Int} {rel : String → Nat}

theorem rule_results {R : Runtime} (right : R.Right) {g : Graph} {db : Tables} :
    ∀ (rules : List (Nat × Pattern)) (rs : List (Nat × List Row)),
      (∀ r ∈ rules, r.2.Fits ∧ Safe r.2 ∧ Loaded S enc rel g db r.2.atoms) →
      (rules.map fun r => ruleOf enc rel r.1 r.2).mapM (fun r =>
        (derive R r db).map fun rows => (r.head.rel, rows)) = some rs →
      rs = rules.map fun r => (r.1, (r.2.rows g).bag.map (·.map enc))
  | [], rs, _, found => by simpa using found.symm
  | r :: rest, rs, ok, found => by
    simp only [List.map_cons, List.mapM_cons, Option.pure_def, Option.bind_eq_bind,
      Option.bind_eq_some, Option.some.injEq, Option.map_eq_some'] at found
    obtain ⟨x, ⟨rows, d, rfl⟩, tail, t, rfl⟩ := found
    have ⟨a, b, c⟩ := ok r (.head _)
    rw [derive_pattern right a b c d,
      rule_results right rest tail (fun r m => ok r (.tail _ m)) t]
    rfl

/-- One round over rules made from patterns, each with the table that it writes. A table
from the fifth on then holds what it held before and, for each pattern that writes it, the
keys of the reference matcher. No key comes twice. -/
theorem mem_round {R : Runtime} (right : R.Right) {g : Graph} {db next : Tables}
    {rules : List (Nat × Pattern)}
    (ok : ∀ r ∈ rules, r.2.Fits ∧ Safe r.2 ∧ Loaded S enc rel g db r.2.atoms)
    (h : round R (rules.map fun r => ruleOf enc rel r.1 r.2) db = some next)
    {i n : Nat} (written : 4 ≤ i) (exists_ : i < 11) (few : n ≤ 4)
    (old : ∀ row ∈ db.getD i [], Small n row)
    (new : ∀ r ∈ rules, r.1 = i → ∀ k ∈ (r.2.rows g).keys, Small n (k.map enc)) :
    (∀ row, row ∈ next.getD i [] ↔ row ∈ db.getD i [] ∨
      ∃ r ∈ rules, r.1 = i ∧ ∃ k ∈ (r.2.rows g).keys, k.map enc = row) ∧
    (next.getD i []).Nodup := by
  simp only [round, Option.bind_eq_bind, Option.bind_eq_some] at h
  obtain ⟨rs, found, h⟩ := h
  split at h
  case isFalse => simp at h
  case isTrue =>
    simp only [Option.some.injEq] at h
    have results := rule_results right rules rs ok found
    have at_ : next.getD i [] = distinctRows R (db.getD i [] ++
        (rs.filter (·.1 = i)).flatMap (·.2)) := by
      rw [← h]
      simp [List.getD_eq_getElem?_getD, exists_, Nat.not_lt.2 written]
    have mem : ∀ row, row ∈ (rs.filter (·.1 = i)).flatMap (·.2) ↔
        ∃ r ∈ rules, r.1 = i ∧ ∃ k ∈ (r.2.rows g).keys, k.map enc = row := fun row => by
      rw [results]
      simp only [List.mem_flatMap, List.mem_filter, List.mem_map, decide_eq_true_eq,
        Rdf.Rows.mem_keys]
      constructor
      · rintro ⟨_, ⟨⟨r, m, rfl⟩, e⟩, q⟩
        obtain ⟨k, mk, q⟩ := List.mem_map.1 q
        exact ⟨r, m, e, k, mk, q⟩
      · rintro ⟨r, m, e, k, mk, q⟩
        exact ⟨_, ⟨⟨r, m, rfl⟩, e⟩, List.mem_map.2 ⟨k, mk, q⟩⟩
    rw [at_]
    have spec := distinctRows_spec right few (rows := db.getD i [] ++
        (rs.filter (·.1 = i)).flatMap (·.2)) fun row m => by
      rcases List.mem_append.1 m with m | m
      · exact old row m
      · obtain ⟨r, mr, e, k, mk, rfl⟩ := (mem row).1 m
        exact new r mr e k mk
    exact ⟨fun row => by rw [spec.1, List.mem_append, mem], spec.2⟩
end

end Ebo.RuleIr
