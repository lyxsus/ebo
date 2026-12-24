/-
What a kernel must do to keep the meaning of a tensor operation. `Ebo/Tensor.lean`
defines that meaning with loops over single numbers. Real kernels take the terms in
blocks, compute several cells at once, share the work between threads or run on a
GPU.

There are two contracts.

* Equal bits. A kernel that gives each cell its terms in the order of the
  definition computes the same bits, whatever it does between them. This needs no
  law of arithmetic. It covers blocks, vector lanes, threads and fused steps.
* A bounded error. A kernel that adds in another order, or rounds a product and
  a sum in one step, may give other bits. The error of any order of additions is
  bounded by the number of roundings on the longest path and the sizes of the terms.

These are theorems about models of the kernels, written here. That the Rust, Metal
and WebGPU sources do what the models do is not proved. Each contract says what it
assumes about them and about the processor.
-/
import Ebo.Tensor

namespace Ebo.Backend
open Tensor (Ops every)
open Float (Format Num)

/-! ## Equal bits: the terms of each cell keep their order

A schedule is a list of steps, each with the cell that it changes and the term
that it adds. Threads that write to different cells also give a schedule: any one
in which the steps of each thread keep their order. -/

variable {β γ : Type}

abbrev Cell := Nat × Nat

/-- The terms that one cell gets, in order. -/
def terms (c : Cell) (steps : List (Cell × γ)) : List γ :=
  steps.flatMap fun s => if s.1 = c then [s.2] else []

/-- Run the steps on some memory. -/
def run (step : Cell → β → γ → β) : List (Cell × γ) → (Cell → β) → Cell → β
  | [], z => z
  | (c, x) :: rest, z => run step rest fun d => if d = c then step c (z c) x else z d

/-- A cell only depends on its own terms and their order. -/
theorem run_cell (step : Cell → β → γ → β) : ∀ (steps : List (Cell × γ)) (z : Cell → β) (c : Cell),
    run step steps z c = (terms c steps).foldl (step c) (z c)
  | [], _, _ => rfl
  | (d, x) :: rest, z, c => by
    rw [run, run_cell step rest]
    by_cases h : c = d
    · subst h; simp [terms]
    · simp [terms, h, Ne.symm h]

/-- Two schedules that give each cell the same terms in the same order compute the
same bits, for every operation. It need not be associative or commutative. -/
theorem same_order (step : Cell → β → γ → β) {a b : List (Cell × γ)}
    (h : ∀ c, terms c a = terms c b) (z : Cell → β) : run step a z = run step b z := by
  funext c; rw [run_cell, run_cell, h c]

theorem terms_flatMap {δ : Type} (c : Cell) (f : δ → List (Cell × γ)) (l : List δ) :
    terms c (l.flatMap f) = l.flatMap fun d => terms c (f d) := by
  simp only [terms, List.flatMap_assoc]

theorem flatMap_same {δ : Type} {f g : δ → List γ} : ∀ {l : List δ}, (∀ d ∈ l, f d = g d) →
    l.flatMap f = l.flatMap g
  | [], _ => rfl
  | d :: rest, h => by
    rw [List.flatMap_cons, List.flatMap_cons, h d (by simp),
      flatMap_same fun e m => h e (List.mem_cons_of_mem _ m)]

theorem flatMap_none {δ : Type} : ∀ l : List δ, l.flatMap (fun _ => ([] : List γ)) = []
  | [] => rfl
  | _ :: rest => by rw [List.flatMap_cons, flatMap_none rest]; rfl

/-- A loop that meets a number once does its work once. -/
theorem once {b : Nat} (x : List γ) : ∀ {l : List Nat}, l.Nodup →
    l.flatMap (fun a => if a = b then x else []) = if b ∈ l then x else []
  | [], _ => rfl
  | a :: rest, h => by
    have ⟨out, h⟩ := List.nodup_cons.1 h
    rw [List.flatMap_cons, once x h]
    by_cases e : a = b
    · subst e; simp [out]
    · simp [e, Ne.symm e]

/-- The same for a loop over parts of a range. -/
theorem once_part {b : Nat} (x : List γ) : ∀ {parts : List (List Nat)}, parts.flatten.Nodup →
    parts.flatMap (fun l => if b ∈ l then x else []) = if b ∈ parts.flatten then x else []
  | [], _ => rfl
  | l :: rest, h => by
    rw [List.flatten_cons] at h
    have ⟨_, h, apart⟩ := List.pairwise_append.1 h
    rw [List.flatMap_cons, once_part x h, List.flatten_cons]
    by_cases e : b ∈ l
    · have : b ∉ rest.flatten := fun m => apart _ e _ m rfl
      simp only [e, this, if_true, if_false, List.append_nil, List.mem_append, true_or]
    · simp only [e, if_false, List.nil_append, List.mem_append, false_or]

/-- The innermost loops of a matrix product on the CPU: for each term of a block,
for each row of a group, for each column of a panel. -/
def tile (hs is js : List Nat) : List (Cell × Nat) :=
  hs.flatMap fun h => is.flatMap fun i => js.map fun j => ((i, j), h)

theorem terms_tile (i j : Nat) (hs : List Nat) {is js : List Nat} (hi : is.Nodup) (hj : js.Nodup) :
    terms (i, j) (tile hs is js) = if j ∈ js then if i ∈ is then hs else [] else [] := by
  have column : ∀ h i' : Nat, terms (i, j) (js.map fun j' => ((i', j'), h))
      = if i' = i then if j ∈ js then [h] else [] else [] := by
    intro h i'
    simp only [terms, List.flatMap_map, Prod.mk.injEq]
    by_cases e : i' = i
    · simp only [e, true_and, if_true]; exact once [h] hj
    · simp only [e, false_and, if_false]; exact flatMap_none _
  simp only [tile, terms_flatMap, column, once _ hi]
  by_cases a : i ∈ is <;> by_cases b : j ∈ js <;>
    simp only [a, b, if_true, if_false, flatMap_none]
  exact List.flatMap_singleton' hs

/-- The product over blocks of terms, then panels of columns, then groups of rows. -/
def tiled (blocks panels groups : List (List Nat)) : List (Cell × Nat) :=
  blocks.flatMap fun hs => panels.flatMap fun js => groups.flatMap fun is => tile hs is js

/-- The product for weights stored by column: panels first, then blocks. -/
def byPanel (blocks panels groups : List (List Nat)) : List (Cell × Nat) :=
  panels.flatMap fun js => blocks.flatMap fun hs => groups.flatMap fun is => tile hs is js

/-- `parts` cuts the numbers below `n` into pieces, in any way that keeps their order. -/
def Cuts (parts : List (List Nat)) (n : Nat) : Prop := parts.flatten = List.range n

theorem Cuts.nodup {parts : List (List Nat)} {n : Nat} (h : Cuts parts n) : parts.flatten.Nodup :=
  h ▸ List.nodup_range

theorem Cuts.part {parts : List (List Nat)} {n : Nat} (h : Cuts parts n) {l : List Nat}
    (m : l ∈ parts) : l.Nodup :=
  (List.sublist_flatten_of_mem m).nodup h.nodup

theorem Cuts.mem {parts : List (List Nat)} {n i : Nat} (h : Cuts parts n) :
    i ∈ parts.flatten ↔ i < n := by rw [h, List.mem_range]

theorem terms_groups {i j m : Nat} (hs : List Nat) {groups : List (List Nat)} {js : List Nat}
    (hg : Cuts groups m) (hj : js.Nodup) (hi : i < m) :
    terms (i, j) (groups.flatMap fun is => tile hs is js) = if j ∈ js then hs else [] := by
  rw [terms_flatMap, flatMap_same fun is mem => terms_tile i j hs (hg.part mem) hj]
  by_cases b : j ∈ js <;> simp only [b, if_true, if_false, flatMap_none]
  rw [once_part hs hg.nodup, if_pos (hg.mem.2 hi)]

/-- Every cell gets the terms 0, 1, … of its sum in this order, however the loops
are cut. -/
theorem terms_tiled {blocks panels groups : List (List Nat)} {m k n i j : Nat}
    (hb : Cuts blocks k) (hp : Cuts panels n) (hg : Cuts groups m) (hi : i < m) (hj : j < n) :
    terms (i, j) (tiled blocks panels groups) = List.range k := by
  rw [tiled, terms_flatMap]
  have : ∀ hs ∈ blocks, terms (i, j)
      (panels.flatMap fun js => groups.flatMap fun is => tile hs is js) = hs := by
    intro hs _
    rw [terms_flatMap, flatMap_same fun js mem => terms_groups hs hg (hp.part mem) hi,
      once_part hs hp.nodup, if_pos (hp.mem.2 hj)]
  rw [flatMap_same this, ← hb, List.flatMap_id']

theorem terms_byPanel {blocks panels groups : List (List Nat)} {m k n i j : Nat}
    (hb : Cuts blocks k) (hp : Cuts panels n) (hg : Cuts groups m) (hi : i < m) (hj : j < n) :
    terms (i, j) (byPanel blocks panels groups) = List.range k := by
  have inner : ∀ js ∈ panels, terms (i, j)
      (blocks.flatMap fun hs => groups.flatMap fun is => tile hs is js)
        = if j ∈ js then List.range k else [] := by
    intro js mem
    rw [terms_flatMap, flatMap_same fun hs _ => terms_groups hs hg (hp.part mem) hi]
    by_cases b : j ∈ js <;> simp only [b, if_true, if_false, flatMap_none]
    rw [List.flatMap_id', hb]
  rw [byPanel, terms_flatMap, flatMap_same inner, once_part _ hp.nodup, if_pos (hp.mem.2 hj)]

/-- One step of a sum of products that may already have failed. -/
def continued {α : Type} (o : Ops α) (acc : Option α) (x y : α) : Option α :=
  acc.bind fun a => (o.mul x y).bind (o.add a)

theorem dotFrom_foldl {α : Type} (o : Ops α) : ∀ (ps : List (α × α)) (a : Option α),
    ps.foldl (fun acc p => continued o acc p.1 p.2) a = a.bind (Tensor.dotFrom o · ps)
  | [], a => by cases a <;> rfl
  | (x, y) :: rest, a => by
    rw [List.foldl_cons, dotFrom_foldl o rest]
    cases a with
    | none => rfl
    | some a =>
      simp only [continued, Tensor.dotFrom, Option.some_bind]
      cases o.mul x y with
      | none => rfl
      | some p => rfl

/-- **The CPU product.** `x i h` and `w h j` are the cells of the two matrices. In
each cell the blocked loops compute exactly the `dot` of the definition, including a
failure. It holds for every cut into blocks, panels and groups, and for any
operations `o`.

Assumed of the kernel: it is a `tiled` or `byPanel` schedule, or one with the same
terms in each cell (`same_order`), its arithmetic is `o` in every vector lane, and it
does not fuse a product with a sum. -/
theorem tiled_product {α : Type} (o : Ops α) (x w : Nat → Nat → α)
    {blocks panels groups : List (List Nat)} {m k n i j : Nat}
    (hb : Cuts blocks k) (hp : Cuts panels n) (hg : Cuts groups m) (hi : i < m) (hj : j < n) :
    run (fun c acc h => continued o acc (x c.1 h) (w h c.2)) (tiled blocks panels groups)
      (fun _ => some o.zero) (i, j)
      = Tensor.dot o ((List.range k).map (x i)) ((List.range k).map (w · j)) := by
  rw [run_cell, terms_tiled hb hp hg hi hj, Tensor.dot, List.zip_map']
  have := dotFrom_foldl o ((List.range k).map fun h => (x i h, w h j)) (some o.zero)
  rw [List.foldl_map] at this
  exact this

theorem byPanel_product {α : Type} (o : Ops α) (x w : Nat → Nat → α)
    {blocks panels groups : List (List Nat)} {m k n i j : Nat}
    (hb : Cuts blocks k) (hp : Cuts panels n) (hg : Cuts groups m) (hi : i < m) (hj : j < n) :
    run (fun c acc h => continued o acc (x c.1 h) (w h c.2)) (byPanel blocks panels groups)
      (fun _ => some o.zero) (i, j)
      = Tensor.dot o ((List.range k).map (x i)) ((List.range k).map (w · j)) := by
  rw [← tiled_product o x w hb hp hg hi hj, run_cell, run_cell, terms_tiled hb hp hg hi hj,
    terms_byPanel hb hp hg hi hj]

/-! ## Equal bits: fused steps and vector lanes -/

/-- Arithmetic on arrays such as `a * b + c`. A step may fail in a cell. -/
inductive Steps (α : Type) where
  | input (i : Nat)
  | step (op : α → α → Option α) (a b : Steps α)

/-- Each step makes an array of its own. -/
def Steps.apart {α : Type} (inputs : Nat → List α) : Steps α → Option (List α)
  | .input i => some (inputs i)
  | .step op a b => (a.apart inputs).bind fun xs => (b.apart inputs).bind fun ys =>
    every (fun (x, y) => op x y) (xs.zip ys)

/-- All steps for one cell. -/
def Steps.at {α : Type} (inputs : Nat → List α) (k : Nat) : Steps α → Option α
  | .input i => (inputs i)[k]?
  | .step op a b => (a.at inputs k).bind fun x => (b.at inputs k).bind fun y => op x y

theorem every_pair {α δ : Type} (op : α → α → Option α) (f g : δ → Option α) : ∀ l : List δ,
    ((every f l).bind fun xs => (every g l).bind fun ys => every (fun (x, y) => op x y) (xs.zip ys))
      = every (fun k => (f k).bind fun x => (g k).bind fun y => op x y) l
  | [] => rfl
  | k :: rest => by
    have ih := every_pair op f g rest
    simp only [every, ← ih]
    cases f k <;> cases g k <;> cases every f rest <;> cases every g rest <;>
      simp [every]
    all_goals split <;> simp_all

theorem every_cells {α : Type} : ∀ xs : List α, every (xs[·]?) (List.range xs.length) = some xs
  | [] => rfl
  | x :: rest => by
    rw [List.length_cons, List.range_succ_eq_map, every, Tensor.every_map]
    simp only [List.getElem?_cons_zero, List.getElem?_cons_succ, every_cells rest]

/-- **Fused steps.** One pass that does all steps for a cell before the next cell gives
the bits of the separate steps, and fails exactly when one of them fails. Assumed: the
arrays have one shape already, and each step rounds to the dtype. -/
theorem fused {α : Type} (inputs : Nat → List α) (n : Nat) (h : ∀ i, (inputs i).length = n) :
    ∀ t : Steps α, t.apart inputs = every (fun k => t.at inputs k) (List.range n)
  | .input i => by
    have := every_cells (inputs i)
    rw [h i] at this
    exact this.symm
  | .step op a b => by
    simp only [Steps.apart, fused inputs n h a, fused inputs n h b, Steps.at]
    exact every_pair op _ _ _

/-- **Vector lanes, blocks and threads of a pass.** Work on parts of a range, joined in
order, is the work on the range. A vector instruction is a part of one step: assumed
is that each lane gives what the scalar instruction gives. -/
theorem in_parts {δ α : Type} (f : δ → Option α) : ∀ parts : List (List δ),
    (every (every f) parts).map List.flatten = every f parts.flatten
  | [] => rfl
  | p :: rest => by
    rw [List.flatten_cons, Tensor.every_append, ← in_parts f rest]
    simp only [every]
    cases every f p <;> cases every (every f) rest <;> rfl

/-- **Compiled code.** A machine whose operations give the bits of the format, and
report every result that is not finite, computes every product and sum as defined. The
assumption covers the instructions, the code generator and the rounding mode. -/
structure Faithful (f : Format) (machine : Ops Num) : Prop where
  zero : machine.zero = ⟨false, 0, f.low⟩
  add : ∀ x y, machine.add x y = Float.add f x y
  mul : ∀ x y, machine.mul x y = Float.mul f x y

theorem Faithful.same {f : Format} {machine : Ops Num} (h : Faithful f machine) :
    machine = Tensor.floating f := by
  obtain ⟨zero, add, mul⟩ := machine
  have a : add = Float.add f := funext fun x => funext (h.add x)
  have m : mul = Float.mul f := funext fun x => funext (h.mul x)
  have z : zero = ⟨false, 0, f.low⟩ := h.zero
  rw [a, m, z]; rfl

/-! ## A bounded error: any order of additions -/

/-- A way to compute a sum. All numbers are whole, in some common unit. -/
inductive Order where
  | term (x : Int)
  | add (a b : Order)
  | times (c : Int) (a : Order)
  /-- Round what was computed so far. -/
  | round (a : Order)

namespace Order

/-- What a machine with the rounding `fl` computes. -/
def value (fl : Int → Int) : Order → Int
  | term x => x
  | add a b => a.value fl + b.value fl
  | times c a => c * a.value fl
  | round a => fl (a.value fl)

/-- The result without rounding. -/
def exact : Order → Int
  | term x => x
  | add a b => a.exact + b.exact
  | times c a => c * a.exact
  | round a => a.exact

/-- The sum of the sizes of the terms. -/
def weight : Order → Nat
  | term x => x.natAbs
  | add a b => a.weight + b.weight
  | times c a => c.natAbs * a.weight
  | round a => a.weight

/-- The number of roundings on the longest path. -/
def depth : Order → Nat
  | term _ => 0
  | add a b => max a.depth b.depth
  | times _ a => a.depth
  | round a => a.depth + 1

/-- Each rounding moves its number by at most the share `2^-p`. For sums of numbers of
one format that is a theorem, `Float.rounded_close`. For products it says that
none of them is so small that it loses digits. -/
def Near (p : Nat) (fl : Int → Int) : Order → Prop
  | term _ => True
  | add a b => a.Near p fl ∧ b.Near p fl
  | times _ a => a.Near p fl
  | round a => a.Near p fl ∧
      2 ^ p * (fl (a.value fl) - a.value fl).natAbs ≤ (a.value fl).natAbs

theorem exact_small : ∀ o : Order, o.exact.natAbs ≤ o.weight
  | term _ => Nat.le_refl _
  | add a b => Nat.le_trans (Int.natAbs_add_le _ _)
      (Nat.add_le_add (exact_small a) (exact_small b))
  | times c a => by
    rw [exact, weight, Int.natAbs_mul]; exact Nat.mul_le_mul_left _ (exact_small a)
  | round a => exact_small a

/-- **The error certificate.** With `u = 2^-p`, the error of a sum is at most
`((1 + u)^d - 1)` times the sum of the sizes of its terms, where `d` is at least the
number of roundings on each path. This is that statement without fractions. -/
theorem certificate (p : Nat) (fl : Int → Int) : ∀ (o : Order) (d : Nat), o.Near p fl → o.depth ≤ d →
    (2 ^ p) ^ d * ((o.value fl - o.exact).natAbs + o.weight) ≤ (2 ^ p + 1) ^ d * o.weight
  | term x, d, _, _ => by
    simp only [value, exact, Int.sub_self, Int.natAbs_zero, Nat.zero_add]
    exact Nat.mul_le_mul_right _ (Nat.pow_le_pow_left (Nat.le_succ _) _)
  | add a b, d, ⟨na, nb⟩, h => by
    simp only [depth, Nat.max_le] at h
    have ha := certificate p fl a d na h.1
    have hb := certificate p fl b d nb h.2
    have split : (value fl (add a b) - exact (add a b)).natAbs
        ≤ (a.value fl - a.exact).natAbs + (b.value fl - b.exact).natAbs := by
      simp only [value, exact]; omega
    simp only [weight, Nat.mul_add] at ha hb ⊢
    have := Nat.mul_le_mul_left ((2 ^ p) ^ d) split
    rw [Nat.mul_add] at this
    omega
  | times c a, d, na, h => by
    have ha := Nat.mul_le_mul_left c.natAbs (certificate p fl a d na h)
    simp only [value, exact, weight, ← Int.mul_sub, Int.natAbs_mul, ← Nat.mul_add]
    rwa [Nat.mul_left_comm, Nat.mul_left_comm ((2 ^ p + 1) ^ d)]
  | round a, 0, _, h => by simp [depth] at h
  | round a, d + 1, ⟨na, close⟩, h => by
    have ha := certificate p fl a d na (Nat.le_of_succ_le_succ h)
    simp only [value, exact, weight]
    have small := exact_small a
    generalize a.value fl = v at *
    generalize fl v = r at *
    generalize a.exact = e at *
    generalize a.weight = s at *
    have split : (r - e).natAbs ≤ (r - v).natAbs + (v - e).natAbs := by omega
    have size : v.natAbs ≤ (v - e).natAbs + s := by omega
    generalize (v - e).natAbs = q at *
    generalize (r - v).natAbs = t at *
    generalize (r - e).natAbs = w at *
    generalize 2 ^ p = u at *
    calc u ^ (d + 1) * (w + s) = u ^ d * (u * (w + s)) := by rw [Nat.pow_succ, Nat.mul_assoc]
      _ ≤ u ^ d * ((u + 1) * (q + s)) := Nat.mul_le_mul_left _ (by
          have := Nat.mul_le_mul_left u split
          simp only [Nat.mul_add, Nat.add_mul, Nat.one_mul] at this ⊢
          omega)
      _ = (u + 1) * (u ^ d * (q + s)) := Nat.mul_left_comm _ _ _
      _ ≤ (u + 1) * ((u + 1) ^ d * s) := Nat.mul_le_mul_left _ ha
      _ = (u + 1) ^ (d + 1) * s := by rw [Nat.pow_succ, Nat.mul_comm _ (u + 1), Nat.mul_assoc]

/-- **Two backends.** Two ways to compute one exact sum differ by at most the sum of
their two errors, whatever their orders, lanes and fused steps are. The machines
may round differently as long as both are `Near`. -/
theorem two_backends (p : Nat) {fl fl' : Int → Int} {a b : Order} (d : Nat)
    (same : a.exact = b.exact) (na : a.Near p fl) (nb : b.Near p fl')
    (ha : a.depth ≤ d) (hb : b.depth ≤ d) :
    (2 ^ p) ^ d * ((a.value fl - b.value fl').natAbs + (a.weight + b.weight))
      ≤ (2 ^ p + 1) ^ d * (a.weight + b.weight) := by
  have ca := certificate p fl a d na ha
  have cb := certificate p fl' b d nb hb
  have split : (a.value fl - b.value fl').natAbs
      ≤ (a.value fl - a.exact).natAbs + (b.value fl' - b.exact).natAbs := by omega
  have := Nat.mul_le_mul_left ((2 ^ p) ^ d) split
  simp only [Nat.mul_add] at *
  omega

/-! ### The orders that Ebo uses -/

/-- A sum of two numbers, rounded once. -/
def plus (a b : Order) : Order := round (add a b)

/-- From left to right, as on the CPU. -/
def left (a : Order) (l : List Order) : Order := l.foldl plus a

def exacts (l : List Order) : Int := (l.map exact).sum
def weights (l : List Order) : Nat := (l.map weight).sum

theorem exacts_append (a b : List Order) : exacts (a ++ b) = exacts a + exacts b := by
  induction a with
  | nil => simp [exacts]
  | cons x a ih =>
    simp only [exacts, List.cons_append, List.map_cons, List.sum_cons] at *; omega

theorem weights_append (a b : List Order) : weights (a ++ b) = weights a + weights b := by
  induction a with
  | nil => simp [weights]
  | cons x a ih =>
    simp only [weights, List.cons_append, List.map_cons, List.sum_cons] at *; omega

/-- Moving terms changes neither the exact sum nor the sizes. -/
theorem sums_perm {a b : List Order} (h : a.Perm b) :
    exacts a = exacts b ∧ weights a = weights b := by
  induction h with
  | nil => exact ⟨rfl, rfl⟩
  | cons x _ ih => simp only [exacts, weights, List.map_cons, List.sum_cons] at *; omega
  | swap x y l => simp only [exacts, weights, List.map_cons, List.sum_cons]; omega
  | trans _ _ a b => exact ⟨a.1.trans b.1, a.2.trans b.2⟩

theorem left_exact : ∀ (l : List Order) (a : Order), (left a l).exact = a.exact + exacts l
  | [], a => by simp [left, exacts]
  | b :: rest, a => by
    have := left_exact rest (plus a b)
    simp only [left, List.foldl_cons, exacts, List.map_cons, List.sum_cons, plus, exact] at *
    omega

theorem left_weight : ∀ (l : List Order) (a : Order), (left a l).weight = a.weight + weights l
  | [], a => by simp [left, weights]
  | b :: rest, a => by
    have := left_weight rest (plus a b)
    simp only [left, List.foldl_cons, weights, List.map_cons, List.sum_cons, plus, weight] at *
    omega

theorem left_depth (e : Nat) : ∀ (l : List Order) (a : Order), (∀ b ∈ l, b.depth ≤ e) →
    (left a l).depth ≤ max a.depth e + l.length
  | [], a, _ => by simp only [left, List.foldl_nil, List.length_nil]; omega
  | b :: rest, a, h => by
    have := left_depth e rest (plus a b) fun c m => h c (List.mem_cons_of_mem _ m)
    have := h b (by simp)
    simp only [left, List.foldl_cons, List.length_cons, plus, depth] at *
    omega

/-- Add a list of lanes to another one, lane by lane. -/
def lanewise (a b : List Order) : List Order := a.zipWith plus b

theorem lanewise_exact : ∀ {a b : List Order}, a.length = b.length →
    exacts (lanewise a b) = exacts a + exacts b
  | [], [], _ => rfl
  | [], _ :: _, h | _ :: _, [], h => by simp at h
  | x :: a, y :: b, h => by
    have := lanewise_exact (a := a) (b := b) (by simpa using h)
    simp only [lanewise, exacts, List.zipWith_cons_cons, List.map_cons, List.sum_cons, plus,
      exact] at *
    omega

theorem lanewise_weight : ∀ {a b : List Order}, a.length = b.length →
    weights (lanewise a b) = weights a + weights b
  | [], [], _ => rfl
  | [], _ :: _, h | _ :: _, [], h => by simp at h
  | x :: a, y :: b, h => by
    have := lanewise_weight (a := a) (b := b) (by simpa using h)
    simp only [lanewise, weights, List.zipWith_cons_cons, List.map_cons, List.sum_cons, plus,
      weight] at *
    omega

theorem lanewise_depth {d e : Nat} : ∀ {a b : List Order}, (∀ x ∈ a, x.depth ≤ d) →
    (∀ x ∈ b, x.depth ≤ e) → ∀ x ∈ lanewise a b, x.depth ≤ max d e + 1
  | [], _, _, _, _, m => by simp [lanewise] at m
  | _ :: _, [], _, _, _, m => by simp [lanewise] at m
  | x :: a, y :: b, ha, hb, z, m => by
    simp only [lanewise, List.zipWith_cons_cons, List.mem_cons] at m
    rcases m with rfl | m
    · have := ha x (by simp)
      have := hb y (by simp)
      simp only [plus, depth]; omega
    · exact lanewise_depth (fun x m => ha x (List.mem_cons_of_mem _ m))
        (fun x m => hb x (List.mem_cons_of_mem _ m)) z m

/-- One partial total for each lane. Each chunk has a term for each lane. -/
def lanes (start : List Order) (chunks : List (List Order)) : List Order :=
  chunks.foldl lanewise start

theorem lanes_sum {n : Nat} : ∀ {chunks : List (List Order)} {start : List Order},
    start.length = n → (∀ c ∈ chunks, c.length = n) →
      (lanes start chunks).length = n ∧
      exacts (lanes start chunks) = exacts start + exacts chunks.flatten ∧
      weights (lanes start chunks) = weights start + weights chunks.flatten
  | [], start, h, _ => ⟨h, by simp [lanes, exacts], by simp [lanes, weights]⟩
  | c :: rest, start, h, all => by
    have hc := all c (by simp)
    have eq : start.length = c.length := h.trans hc.symm
    have ⟨l, e, w⟩ := lanes_sum (chunks := rest) (start := lanewise start c)
      (by simp [lanewise, h, hc]) fun c m => all c (List.mem_cons_of_mem _ m)
    refine ⟨l, ?_, ?_⟩
    · rw [lanes, List.foldl_cons, ← lanes, e, lanewise_exact eq]
      rw [List.flatten_cons, exacts_append]
      omega
    · rw [lanes, List.foldl_cons, ← lanes, w, lanewise_weight eq]
      rw [List.flatten_cons, weights_append]
      omega

theorem lanes_depth (e : Nat) : ∀ {chunks : List (List Order)} {start : List Order} {d : Nat},
    (∀ x ∈ start, x.depth ≤ d) → (∀ x ∈ chunks.flatten, x.depth ≤ e) →
      ∀ x ∈ lanes start chunks, x.depth ≤ max d e + chunks.length
  | [], _, d, h, _, x, m => by have := h x m; simp only [List.length_nil]; omega
  | c :: rest, start, d, h, all, x, m => by
    have := lanes_depth e (chunks := rest) (start := lanewise start c) (d := max d e + 1)
      (lanewise_depth h fun x m => all x (by simp [m]))
      (fun x m => all x (by simp only [List.flatten_cons, List.mem_append]; exact .inr m)) x m
    simp only [List.length_cons]; omega

/-- `(x + y) + (z + w)`, as the Metal kernels end. -/
def four : List Order → Order
  | [x, y, z, w] => plus (plus x y) (plus z w)
  | _ => term 0

theorem four_sum {l : List Order} (h : l.length = 4) (d : Nat) (all : ∀ x ∈ l, x.depth ≤ d) :
    (four l).exact = exacts l ∧ (four l).weight = weights l ∧ (four l).depth ≤ d + 2 := by
  match l, h with
  | [x, y, z, w], _ =>
    simp only [List.mem_cons, List.not_mem_nil, or_false, forall_eq_or_imp, forall_eq] at all
    simp only [four, plus, exact, weight, depth, exacts, weights, List.map_cons, List.map_nil,
      List.sum_cons, List.sum_nil]
    omega

def zeros (n : Nat) : List Order := List.replicate n (term 0)

theorem zeros_sum (n : Nat) : exacts (zeros n) = 0 ∧ weights (zeros n) = 0 := by
  induction n with
  | zero => exact ⟨rfl, rfl⟩
  | succ n ih =>
    simp only [zeros, exacts, weights, List.replicate_succ, List.map_cons, List.sum_cons, exact,
      weight] at *
    omega

/-- Four partial totals, then the terms that are left over. This is how the Metal
kernel `project_block` adds. -/
def metal4 (chunks : List (List Order)) (rest : List Order) : Order :=
  left (four (lanes (zeros 4) chunks)) rest

/-- Sixteen partial totals in four registers, as in `project_row`. The registers are added
in pairs, and then the lanes of what is left. -/
def metal16 (a b c d : List (List Order)) (rest : List Order) : Order :=
  let r (chunks : List (List Order)) := lanes (zeros 4) chunks
  left (four (lanewise (lanewise (r a) (r b)) (lanewise (r c) (r d)))) rest

theorem register {chunks : List (List Order)} (h : ∀ c ∈ chunks, c.length = 4) {e : Nat}
    (all : ∀ x ∈ chunks.flatten, x.depth ≤ e) :
    let r := lanes (zeros 4) chunks
    r.length = 4 ∧ exacts r = exacts chunks.flatten ∧ weights r = weights chunks.flatten ∧
      ∀ x ∈ r, x.depth ≤ e + chunks.length := by
  have ⟨l, ex, we⟩ := lanes_sum (start := zeros 4) (n := 4) rfl h
  have ⟨z, y⟩ := zeros_sum 4
  refine ⟨l, by rw [ex, z, Int.zero_add], by rw [we, y, Nat.zero_add], fun x m => ?_⟩
  have := lanes_depth e (start := zeros 4) (d := 0)
    (fun x m => by rw [(List.mem_replicate.1 m).2]; exact Nat.le_refl _) all x m
  omega

theorem metal4_sum {chunks : List (List Order)} {rest : List Order} {e : Nat}
    (h : ∀ c ∈ chunks, c.length = 4) (all : ∀ x ∈ chunks.flatten ++ rest, x.depth ≤ e) :
    (metal4 chunks rest).exact = exacts (chunks.flatten ++ rest) ∧
    (metal4 chunks rest).weight = weights (chunks.flatten ++ rest) ∧
    (metal4 chunks rest).depth ≤ e + chunks.length + 2 + rest.length := by
  have ⟨l, ex, we, de⟩ := register h fun x m => all x (List.mem_append_left _ m)
  have ⟨fe, fw, fd⟩ := four_sum l _ de
  refine ⟨?_, ?_, ?_⟩
  · rw [metal4, left_exact, fe, ex, exacts_append]
  · rw [metal4, left_weight, fw, we, weights_append]
  · have := left_depth e rest (four (lanes (zeros 4) chunks))
      fun x m => all x (List.mem_append_right _ m)
    simp only [metal4]; omega

/-- **Four partial totals against the CPU.** The terms are products, each rounded or not
(`e` is 1 or 0). The two results differ by at most `2((1 + u)^d - 1)` times the sum of
the sizes of the terms, with `d` two more than the number of terms and `e`. -/
theorem metal4_close (p : Nat) {fl fl' : Int → Int} {chunks : List (List Order)}
    {rest : List Order} {e : Nat} (h : ∀ c ∈ chunks, c.length = 4)
    (all : ∀ x ∈ chunks.flatten ++ rest, x.depth ≤ e)
    (gpu : (metal4 chunks rest).Near p fl)
    (cpu : (left (term 0) (chunks.flatten ++ rest)).Near p fl') :
    let d := e + (chunks.flatten ++ rest).length + 2
    let s := 2 * weights (chunks.flatten ++ rest)
    (2 ^ p) ^ d * (((metal4 chunks rest).value fl
        - (left (term 0) (chunks.flatten ++ rest)).value fl').natAbs + s) ≤ (2 ^ p + 1) ^ d * s := by
  have ⟨ex, we, de⟩ := metal4_sum h all
  have cd := left_depth e _ (term 0) all
  have long : ∀ {l : List (List Order)}, (∀ c ∈ l, c.length = 4) → l.length ≤ l.flatten.length := by
    intro l h
    induction l with
    | nil => exact Nat.le_refl _
    | cons c rest ih =>
      have := ih fun c m => h c (List.mem_cons_of_mem _ m)
      have := h c (by simp)
      simp only [List.length_cons, List.flatten_cons, List.length_append]; omega
  have long := long h
  simp only [depth, List.length_append] at cd ⊢
  have := two_backends p (e + (chunks.flatten.length + rest.length) + 2)
    (by rw [ex, left_exact]; simp [exact]) gpu cpu (by omega) (by omega)
  have w : (metal4 chunks rest).weight + (left (term 0) (chunks.flatten ++ rest)).weight
      = 2 * weights (chunks.flatten ++ rest) := by
    rw [we, left_weight]; simp only [weight, Int.natAbs_zero]; omega
  rwa [w] at this

/-- The same facts for sixteen partial totals, so `certificate` and `two_backends`
bound their error too. -/
theorem metal16_sum {a b c d : List (List Order)} {rest : List Order} {e n : Nat}
    (ha : ∀ x ∈ a, x.length = 4) (hb : ∀ x ∈ b, x.length = 4) (hc : ∀ x ∈ c, x.length = 4)
    (hd : ∀ x ∈ d, x.length = 4) (la : a.length = n) (lb : b.length = n) (lc : c.length = n)
    (ld : d.length = n)
    (all : ∀ x ∈ a.flatten ++ b.flatten ++ c.flatten ++ d.flatten ++ rest, x.depth ≤ e) :
    (metal16 a b c d rest).exact
      = exacts (a.flatten ++ b.flatten ++ c.flatten ++ d.flatten ++ rest) ∧
    (metal16 a b c d rest).weight
      = weights (a.flatten ++ b.flatten ++ c.flatten ++ d.flatten ++ rest) ∧
    (metal16 a b c d rest).depth ≤ e + n + 4 + rest.length := by
  simp only [List.mem_append, or_assoc] at all
  have ⟨l1, e1, w1, d1⟩ := register ha fun x m => all x (.inl m)
  have ⟨l2, e2, w2, d2⟩ := register hb fun x m => all x (.inr (.inl m))
  have ⟨l3, e3, w3, d3⟩ := register hc fun x m => all x (.inr (.inr (.inl m)))
  have ⟨l4, e4, w4, d4⟩ := register hd fun x m => all x (.inr (.inr (.inr (.inl m))))
  have ab : (lanewise (lanes (zeros 4) a) (lanes (zeros 4) b)).length = 4 := by
    simp [lanewise, l1, l2]
  have cd : (lanewise (lanes (zeros 4) c) (lanes (zeros 4) d)).length = 4 := by
    simp [lanewise, l3, l4]
  have both : (lanewise (lanewise (lanes (zeros 4) a) (lanes (zeros 4) b))
      (lanewise (lanes (zeros 4) c) (lanes (zeros 4) d))).length = 4 := by
    simp only [lanewise, List.length_zipWith] at *; omega
  have deep := lanewise_depth (lanewise_depth d1 d2) (lanewise_depth d3 d4)
  have ⟨fe, fw, fd⟩ := four_sum both _ deep
  refine ⟨?_, ?_, ?_⟩
  · simp only [metal16, left_exact, fe, lanewise_exact (ab.trans cd.symm),
      lanewise_exact (l1.trans l2.symm), lanewise_exact (l3.trans l4.symm), e1, e2, e3, e4,
      exacts_append]
    omega
  · simp only [metal16, left_weight, fw, lanewise_weight (ab.trans cd.symm),
      lanewise_weight (l1.trans l2.symm), lanewise_weight (l3.trans l4.symm), w1, w2, w3, w4,
      weights_append]
    omega
  · refine Nat.le_trans (left_depth e rest _ fun x m => all x (.inr (.inr (.inr (.inr m))))) ?_
    show max (four (lanewise (lanewise (lanes (zeros 4) a) (lanes (zeros 4) b))
      (lanewise (lanes (zeros 4) c) (lanes (zeros 4) d)))).depth e + rest.length ≤ _
    omega

end Order

/-! ### Ebo's own sums are such orders -/

/-- A finite sum from left to right is the order `left` with the rounding of the format,
so the certificates are about the numbers that Ebo computes. -/
theorem sumFrom_order {f : Format} (digits : 0 < f.digits) : ∀ (xs : List Num) {a z : Num} {o : Order},
    o.value (Float.rounded f.digits) = a.units f →
    Tensor.sumFrom (Tensor.floating f) a xs = some z →
      z.units f = (Order.left o (xs.map (.term <| ·.units f))).value (Float.rounded f.digits)
  | [], a, z, o, h, e => by
    simp only [Tensor.sumFrom, Option.some.injEq] at e
    subst e; exact h.symm
  | x :: rest, a, z, o, h, e => by
    simp only [Tensor.sumFrom, Option.bind_eq_some] at e
    obtain ⟨b, hb, e⟩ := e
    have := sumFrom_order digits rest (o := .plus o (.term (x.units f)))
      (by simp only [Order.plus, Order.value, h]; exact (Float.add_units digits hb).symm) e
    simpa only [List.map_cons, Order.left, List.foldl_cons] using this

/-- Sums never need the assumption `Near`. -/
theorem left_near (p : Nat) : ∀ (xs : List Int) (o : Order), o.Near p (Float.rounded p) →
    (Order.left o (xs.map .term)).Near p (Float.rounded p)
  | [], _, h => h
  | x :: rest, o, h =>
    left_near p rest (.plus o (.term x)) ⟨⟨h, trivial⟩, Float.rounded_close p _⟩

/-- **The error of `sum`.** For numbers of any format, `n` of them, the finite result is
within `((1 + 2^-digits)^n - 1) · Σ|x|` of the exact sum. In units of the smallest
number of the format, and without fractions: -/
theorem sum_close {f : Format} (digits : 0 < f.digits) (xs : List Num) {z : Num}
    (h : Tensor.sum (Tensor.floating f) xs = some z) :
    let u := 2 ^ f.digits
    let total := (xs.map (·.units f)).sum
    let sizes := (xs.map fun x => (x.units f).natAbs).sum
    u ^ xs.length * ((z.units f - total).natAbs + sizes) ≤ (u + 1) ^ xs.length * sizes := by
  have value := sumFrom_order digits xs (o := .term 0) (by simp [Order.value, Tensor.floating,
    Num.units]) h
  have near := left_near f.digits (xs.map (·.units f)) (.term 0) trivial
  rw [List.map_map] at near
  have deep := Order.left_depth 0 (xs.map (.term <| ·.units f)) (.term 0)
    (by simp [Order.depth])
  have := Order.certificate f.digits _ _ xs.length near
    (by simpa [Order.depth] using deep)
  rw [Order.left_exact, Order.left_weight] at this
  simpa [value, Order.exacts, Order.weights, Order.exact, Order.weight, List.map_map,
    Function.comp_def] using this

/-- A `dot` is the sum of its rounded products, so `sum_close` bounds what its
additions do. -/
theorem dotFrom_sum {α : Type} (o : Ops α) : ∀ (ps : List (α × α)) (a z : α),
    Tensor.dotFrom o a ps = some z →
      ∃ qs, every (fun p => o.mul p.1 p.2) ps = some qs ∧ Tensor.sumFrom o a qs = some z
  | [], a, z, h => ⟨[], rfl, h⟩
  | (x, y) :: rest, a, z, h => by
    simp only [Tensor.dotFrom, Option.bind_eq_some] at h
    obtain ⟨p, hp, b, hb, h⟩ := h
    obtain ⟨qs, hq, h⟩ := dotFrom_sum o rest b z h
    exact ⟨p :: qs, by simp [every, hp, hq], by simp [Tensor.sumFrom, hb, h]⟩

end Ebo.Backend
