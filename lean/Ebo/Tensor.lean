/-
Tensors as Ebo has them: a dtype, a shape and the cells in row-major order.

Ebo separates the two kinds of numbers strictly. A tensor of whole numbers holds
exact numbers that must fit its dtype, and Ebo has no arithmetic on it. A tensor
of `Float32` or `Float64` computes, and each step rounds as in `Ebo/Float.lean`.

The definitions of broadcasting, products and sums do not say what a cell is.
Instantiated with whole numbers they are the exact operations, and
instantiated with floating point numbers they are Ebo's.
-/
import Ebo.Float

namespace Ebo.Tensor
open Float (Format Num)

/-! ## Shapes and places -/

abbrev Shape := List Nat

/-- How many cells a tensor of a shape has. -/
def size : Shape → Nat
  | [] => 1
  | d :: ds => d * size ds

/-- The position of a cell in row-major order: the last axis moves fastest. -/
def offset : Shape → List Nat → Option Nat
  | [], [] => some 0
  | d :: ds, i :: is =>
    bif i.blt d then (offset ds is).map (i * size ds + ·) else none
  | _, _ => none

/-- The index of the cell at a position. -/
def place : Shape → Nat → List Nat
  | [], _ => []
  | _ :: ds, k => k / size ds :: place ds (k % size ds)

theorem place_length : ∀ s k, (place s k).length = s.length
  | [], _ => rfl
  | _ :: ds, k => by simp [place, place_length ds]

/-- Every index inside the shape has a position below the size. -/
theorem offset_lt : ∀ {s : Shape} {i : List Nat} {k : Nat}, offset s i = some k → k < size s
  | [], [], k, h => by simp only [offset, Option.some.injEq] at h; subst h; exact Nat.one_pos
  | [], _ :: _, _, h | _ :: _, [], _, h => by simp [offset] at h
  | d :: ds, i :: is, k, h => by
    unfold offset at h
    cases c : i.blt d
    · simp [c] at h
    · simp only [c, cond_true, Option.map_eq_some'] at h
      obtain ⟨r, hr, rfl⟩ := h
      have := offset_lt hr
      have c := Nat.mul_le_mul_right (size ds) (Nat.succ_le_of_lt (Float.blt_true.1 c))
      simp only [size, Nat.succ_mul] at c ⊢
      omega

/-- The index at a position leads back to the position. -/
theorem offset_place : ∀ {s : Shape} {k : Nat}, k < size s → offset s (place s k) = some k
  | [], k, h => by
    have : k = 0 := by simp only [size] at h; omega
    subst this; rfl
  | d :: ds, k, h => by
    simp only [size] at h
    have pos : 0 < size ds := by
      rcases Nat.eq_zero_or_pos (size ds) with z | z
      · rw [z] at h; omega
      · exact z
    have c : (k / size ds).blt d = true :=
      Float.blt_true.2 ((Nat.div_lt_iff_lt_mul pos).2 h)
    simp only [place, offset, c, cond_true, offset_place (Nat.mod_lt k pos), Option.map_some']
    rw [Nat.mul_comm, Nat.div_add_mod]

/-- The position of an index leads back to the index, so no two indices share a
cell. -/
theorem place_offset : ∀ {s : Shape} {i : List Nat} {k : Nat}, offset s i = some k → place s k = i
  | [], [], _, _ => rfl
  | [], _ :: _, _, h | _ :: _, [], _, h => by simp [offset] at h
  | d :: ds, i :: is, k, h => by
    unfold offset at h
    cases c : i.blt d
    · simp [c] at h
    · simp only [c, cond_true, Option.map_eq_some'] at h
      obtain ⟨r, hr, rfl⟩ := h
      have low := offset_lt hr
      have pos : 0 < size ds := by omega
      simp only [place, Nat.mul_comm i, Nat.mul_add_div pos, Nat.div_eq_of_lt low, Nat.mul_add_mod,
        Nat.mod_eq_of_lt low, place_offset hr, Nat.add_zero]

/-! ## Lists of results that may fail -/

/-- Compute each item, or nothing if one of them fails. -/
def every {α β : Type} (f : α → Option β) : List α → Option (List β)
  | [] => some []
  | a :: rest => match f a, every f rest with
    | some b, some bs => some (b :: bs)
    | _, _ => none

theorem every_some {α β : Type} {f : α → Option β} {g : α → β} :
    ∀ {l : List α}, (∀ a ∈ l, f a = some (g a)) → every f l = some (l.map g)
  | [], _ => rfl
  | a :: rest, h => by
    simp [every, h a (by simp), every_some fun b m => h b (List.mem_cons_of_mem _ m)]

theorem every_length {α β : Type} {f : α → Option β} :
    ∀ {l : List α} {r : List β}, every f l = some r → r.length = l.length
  | [], _, h => by simp only [every, Option.some.injEq] at h; subst h; rfl
  | a :: rest, r, h => by
    unfold every at h
    split at h
    · next bs e => simp only [Option.some.injEq] at h; subst h; simp [every_length e]
    · cases h

theorem every_map {α β γ : Type} (f : β → Option γ) (g : α → β) :
    ∀ l : List α, every f (l.map g) = every (fun a => f (g a)) l
  | [] => rfl
  | a :: rest => by simp only [List.map_cons, every, every_map f g rest]

theorem every_append {α β : Type} (f : α → Option β) : ∀ a b : List α,
    every f (a ++ b) = (every f a).bind fun x => (every f b).map (x ++ ·)
  | [], b => by simp only [List.nil_append, every, Option.some_bind]; cases every f b <;> rfl
  | a :: rest, b => by
    simp only [List.cons_append, every, every_append f rest b]
    cases f a <;> cases every f rest <;> cases every f b <;> rfl

/-! ## Broadcasting -/

/-- A shape with axes of extent one in front, up to a rank. -/
def pad (rank : Nat) (s : Shape) : Shape := List.replicate (rank - s.length) 1 ++ s

/-- The common shape of two shapes of one rank. An axis of extent one stretches
to the other extent. Any other difference is an error. -/
def joint : Shape → Shape → Option Shape
  | [], [] => some []
  | a :: as, b :: bs => match joint as bs with
    | some rest =>
      bif a == b || b == 1 then some (a :: rest)
      else bif a == 1 then some (b :: rest)
      else none
    | none => none
  | _, _ => none

/-- The shape of an elementwise operation. Shapes meet at their last axes. -/
def broadcast (a b : Shape) : Option Shape :=
  let rank := max a.length b.length
  joint (pad rank a) (pad rank b)

/-- Where a cell of the result comes from: a stretched axis has one index. -/
def route (s : Shape) (i : List Nat) : List Nat :=
  s.zipWith (fun d i => bif d == 1 then 0 else i) i

/-- The cells of a tensor of shape `s`, repeated to fill the shape `out`. -/
def expand {α : Type} (s out : Shape) (cells : List α) : Option (List α) :=
  let s := pad out.length s
  every (fun k => (offset s (route s (place out k))).bind (cells[·]?)) (List.range (size out))

theorem joint_comm : ∀ a b, joint a b = joint b a
  | [], [] | [], _ :: _ | _ :: _, [] => rfl
  | a :: as, b :: bs => by
    simp only [joint, joint_comm as bs]
    cases joint bs as with
    | none => rfl
    | some rest =>
      by_cases e : a = b
      · subst e; simp
      · have e' : b ≠ a := Ne.symm e
        have x : (a == b) = false := by simpa using e
        have y : (b == a) = false := by simpa using e'
        simp only [x, y, Bool.false_or]
        cases a1 : a == 1 <;> cases b1 : b == 1 <;> simp only [cond_true, cond_false]
        have : a = b := (beq_iff_eq.1 a1).trans (beq_iff_eq.1 b1).symm
        exact absurd this e

/-- Both sides of an elementwise operation have the same say. -/
theorem broadcast_comm (a b : Shape) : broadcast a b = broadcast b a := by
  unfold broadcast; rw [Nat.max_comm, joint_comm]

/-- An axis fits the result if it has the extent of the result, or extent one. -/
def Fits : Shape → Shape → Prop
  | [], [] => True
  | d :: s, n :: out => (d = n ∨ d = 1) ∧ Fits s out
  | _, _ => False

theorem joint_fits : ∀ {a b out : Shape}, joint a b = some out → Fits a out
  | [], [], _, h => by simp only [joint, Option.some.injEq] at h; subst h; trivial
  | [], _ :: _, _, h | _ :: _, [], _, h => by simp [joint] at h
  | a :: as, b :: bs, out, h => by
    unfold joint at h
    cases e : joint as bs with
    | none => simp [e] at h
    | some rest =>
      have ih := joint_fits e
      simp only [e] at h
      cases c : (a == b || b == 1)
      · cases o : a == 1 <;> simp only [c, o, cond_true, cond_false, Option.some.injEq] at h
        · cases h
        · subst h; exact ⟨.inr (by simpa using o), ih⟩
      · simp only [c, cond_true, Option.some.injEq] at h
        subst h; exact ⟨.inl rfl, ih⟩

theorem fits_length : ∀ {s out : Shape}, Fits s out → s.length = out.length
  | [], [], _ => rfl
  | _ :: _, _ :: _, h => by simp [fits_length h.2]
  | [], _ :: _, h | _ :: _, [], h => h.elim

theorem size_pad (r : Nat) (s : Shape) : size (pad r s) = size s := by
  unfold pad
  induction r - s.length with
  | zero => rfl
  | succ n ih => simp [List.replicate_succ, size, ih]

/-- The place that a cell of the result comes from exists. -/
theorem route_inside : ∀ {s out : Shape} {k : Nat}, Fits s out → k < size out →
    ∃ j, offset s (route s (place out k)) = some j ∧ j < size s
  | [], [], _, _, _ => ⟨0, rfl, Nat.one_pos⟩
  | [], _ :: _, _, h, _ | _ :: _, [], _, h, _ => h.elim
  | d :: s, n :: out, k, h, l => by
    simp only [size] at l
    have pos : 0 < size out := by
      rcases Nat.eq_zero_or_pos (size out) with z | z
      · rw [z] at l; omega
      · exact z
    obtain ⟨j, hj, _⟩ := route_inside h.2 (Nat.mod_lt k pos)
    have first : (bif d == 1 then 0 else k / size out).blt d = true := by
      apply Float.blt_true.2
      by_cases one : d = 1
      · simp [one]
      · have : d = n := h.1.resolve_right one
        rw [show (d == 1) = false by simpa using one, cond_false, this]
        exact (Nat.div_lt_iff_lt_mul pos).2 l
    have all : offset (d :: s) (route (d :: s) (place (n :: out) k))
        = some ((bif d == 1 then 0 else k / size out) * size s + j) := by
      simp only [place, route, List.zipWith_cons_cons, offset, first, cond_true]
      rw [show (s.zipWith (fun d i => bif d == 1 then 0 else i) (place out (k % size out)))
        = route s (place out (k % size out)) from rfl, hj]
      rfl
    exact ⟨_, all, offset_lt all⟩

/-- Broadcasting never fails once the shapes have a common shape, and it fills that
shape. -/
theorem expand_total {α : Type} {a b out : Shape} {cells : List α}
    (h : broadcast a b = some out) (full : cells.length = size a) :
    ∃ r, expand a out cells = some r ∧ r.length = size out := by
  have fits := joint_fits h
  have rank : pad out.length a = pad (max a.length b.length) a := by
    have := fits_length fits
    rw [← this]
    simp only [pad, List.length_append, List.length_replicate]
    congr 2; omega
  have : ∀ k ∈ List.range (size out), ∃ c,
      (offset (pad out.length a) (route (pad out.length a) (place out k))).bind (cells[·]?)
        = some c := by
    intro k m
    obtain ⟨j, hj, l⟩ := route_inside (rank ▸ fits) (List.mem_range.1 m)
    rw [size_pad] at l
    exact ⟨cells[j], by rw [hj]; exact List.getElem?_eq_getElem (full ▸ l)⟩
  have total : ∀ {l : List Nat} {f : Nat → Option α}, (∀ k ∈ l, ∃ c, f k = some c) →
      ∃ r, every f l = some r := by
    intro l f h
    induction l with
    | nil => exact ⟨[], rfl⟩
    | cons k rest ih =>
      obtain ⟨c, hc⟩ := h k (by simp)
      obtain ⟨r, hr⟩ := ih fun k m => h k (List.mem_cons_of_mem _ m)
      exact ⟨c :: r, by simp [every, hc, hr]⟩
  obtain ⟨r, hr⟩ := total this
  exact ⟨r, hr, by simpa using every_length hr⟩

/-! ## Arithmetic on cells -/

/-- The operations that products and sums need. They may fail. -/
structure Ops (α : Type) where
  zero : α
  add : α → α → Option α
  mul : α → α → Option α

/-- Whole numbers. Nothing is rounded and nothing overflows. -/
def exact : Ops Int := ⟨0, (some <| · + ·), (some <| · * ·)⟩

/-- Numbers of a format. A result that is not finite is a failure. -/
def floating (f : Format) : Ops Num := ⟨⟨false, 0, f.low⟩, Float.add f, Float.mul f⟩

variable {α : Type}

/-- Add a list to a number from left to right. -/
def sumFrom (o : Ops α) : α → List α → Option α
  | acc, [] => some acc
  | acc, x :: rest => (o.add acc x).bind (sumFrom o · rest)

/-- `reduceSum(…, "left")`, `sum` and the sums in a matrix product. -/
def sum (o : Ops α) (xs : List α) : Option α := sumFrom o o.zero xs

/-- `reduceSum(…, "pairwise")`: add the sums of the two halves. -/
def pairwise (o : Ops α) : (depth : Nat) → List α → Option α
  | _, [] => some o.zero
  | _, [x] => some x
  | 0, _ => none
  | d + 1, xs =>
    let half := xs.length / 2
    (pairwise o d (xs.take half)).bind fun a =>
      (pairwise o d (xs.drop half)).bind fun b => o.add a b

/-- Add the products of two lists from left to right. Each product and each sum is
a step of its own. -/
def dotFrom (o : Ops α) : α → List (α × α) → Option α
  | acc, [] => some acc
  | acc, (x, y) :: rest => (o.mul x y).bind fun p => (o.add acc p).bind (dotFrom o · rest)

def dot (o : Ops α) (xs ys : List α) : Option α := dotFrom o o.zero (xs.zip ys)

/-- An operation on each pair of cells of two tensors, after broadcasting. -/
def elementwise (op : α → α → Option α) (a b : Shape) (xs ys : List α) :
    Option (Shape × List α) := do
  let out ← broadcast a b
  let xs ← expand a out xs
  let ys ← expand b out ys
  return (out, ← every (fun (x, y) => op x y) (xs.zip ys))

/-- The `m × n` cells of the product of an `m × k` and a `k × n` matrix. -/
def matrix (o : Ops α) (m k n : Nat) (xs ys : List α) : Option (List α) :=
  every (fun c =>
    let (i, j) := (c / n, c % n)
    (every (fun h => xs[i * k + h]?) (List.range k)).bind fun row =>
    (every (fun h => ys[h * n + j]?) (List.range k)).bind fun column => dot o row column)
    (List.range (m * n))

/-- What a product needs to know about the shapes: the common axes in front, the
rows, the terms of each sum, the columns, and the shape of the result. -/
structure Product where
  batch : Shape
  rows : Nat
  terms : Nat
  columns : Nat
  out : Shape

/-- A vector on the left is one row, and one on the right is one column. The result
does not have the axis of such a vector. The axes before the last two broadcast. -/
def product (a b : Shape) : Option Product :=
  match a.reverse, b.reverse with
  | [], _ | _, [] => none
  | k :: as, l :: bs =>
    let (m, front, left) := match as with
      | [] => (1, [], [])
      | m :: rest => (m, rest.reverse, [m])
    let (l, n, back, right) := match bs with
      | [] => (l, 1, [], [])
      | h :: rest => (h, l, rest.reverse, [l])
    bif k == l then (broadcast front back).map fun batch =>
      ⟨batch, m, k, n, batch ++ left ++ right⟩
    else none

def matmul (o : Ops α) (a b : Shape) (xs ys : List α) : Option (List α) := do
  let p ← product a b
  let one := [p.rows, p.terms]
  let two := [p.terms, p.columns]
  let xs ← expand (a.take (a.length - 2) ++ one) (p.batch ++ one) xs
  let ys ← expand (b.take (b.length - 2) ++ two) (p.batch ++ two) ys
  let parts ← every (fun g =>
      matrix o p.rows p.terms p.columns (xs.drop (g * size one)) (ys.drop (g * size two)))
    (List.range (size p.batch))
  return parts.flatten

/-- Exchange two axes. -/
def swap (i j : Nat) (l : List Nat) : Option (List Nat) := do
  let a ← l[i]?
  let b ← l[j]?
  return (l.set i b).set j a

def transpose (i j : Nat) (s : Shape) (cells : List α) : Option (Shape × List α) := do
  let out ← swap i j s
  let cells ← every (fun k => ((swap i j (place out k)).bind (offset s)).bind (cells[·]?))
    (List.range (size out))
  return (out, cells)

/-! ### Exact sums do not depend on the order -/

theorem exact_sumFrom : ∀ (xs : List Int) (a : Int), sumFrom exact a xs = some (a + xs.sum)
  | [], a => by simp [sumFrom]
  | x :: rest, a => by
    simp only [sumFrom, exact, Option.some_bind, List.sum_cons]
    rw [show Ops.mk (0 : Int) (some <| · + ·) (some <| · * ·) = exact from rfl, exact_sumFrom rest]
    simp only [Int.add_assoc]

/-- With whole numbers a sum always exists. -/
theorem exact_sum (xs : List Int) : sum exact xs = some xs.sum := by
  rw [sum, exact_sumFrom, show exact.zero = 0 from rfl, Int.zero_add]

theorem sum_perm {xs ys : List Int} (h : xs.Perm ys) : xs.sum = ys.sum := by
  induction h with
  | nil => rfl
  | cons x _ ih => simp [ih]
  | swap x y l => simp only [List.sum_cons]; omega
  | trans _ _ a b => exact a.trans b

/-- Any order of the terms gives the same exact sum. This is false for floating
point numbers, by `Float.add_not_associative`. -/
theorem exact_sum_perm {xs ys : List Int} (h : xs.Perm ys) : sum exact xs = sum exact ys := by
  rw [exact_sum, exact_sum, sum_perm h]

theorem exact_dotFrom : ∀ (ps : List (Int × Int)) (a : Int),
    dotFrom exact a ps = some (a + (ps.map fun p => p.1 * p.2).sum)
  | [], a => by simp [dotFrom]
  | (x, y) :: rest, a => by
    have := exact_dotFrom rest
    simp only [exact] at this
    simp only [dotFrom, exact, Option.some_bind, List.map_cons, List.sum_cons, this,
      Int.add_assoc]

/-- The exact product of two vectors is the sum of the products of their cells. -/
theorem exact_dot (xs ys : List Int) :
    dot exact xs ys = some ((xs.zip ys).map fun p => p.1 * p.2).sum := by
  rw [dot, exact_dotFrom, show exact.zero = 0 from rfl, Int.zero_add]

/-! ## Quantization

`quantize(w, "Int8")` keeps a whole number from -127 to 127 for each weight and one
scale for each row. The scale is the greatest size in the row, divided by 127.
`"Int4"` has 7 in place of 127. -/

/-- The nearest whole number. A half goes away from zero. -/
def whole (x : Num) : Int :=
  let n : Int := Float.nearestAway (x.man * Float.pow x.exp) (Float.pow (-x.exp))
  bif x.neg then -n else n

def ofWhole (n : Int) : Num := ⟨decide (n < 0), n.natAbs, 0⟩

/-- The scale of a row. It is never zero. -/
def scale (f : Format) (max : Nat) (row : List Num) : Option Num :=
  let peak : Num := row.foldl (init := ⟨false, 0, f.low⟩) fun p x =>
    bif p.below { x with neg := false } then { x with neg := false } else p
  bif peak.man == 0 then (ofWhole 1).to f
  else ((Float.div Float.binary64 peak (ofWhole max)).bind (Num.to f)).map fun s =>
    bif s.man == 0 then ⟨false, 1, f.low⟩ else s

/-- The code of a weight. -/
def code (f : Format) (max : Nat) (scale x : Num) : Option Int :=
  ((Float.div Float.binary64 x scale).bind (Num.to f)).map fun q =>
    let n := whole q
    bif decide (n > max) then max else bif decide (n < -max) then -max else n

/-- The weight that a code stands for, rounded once. -/
def weight (f : Format) (scale : Num) (code : Int) : Option Num :=
  Float.mul f (ofWhole code) scale

/-- How far a code is from its weight, for any scale above zero and a quotient `a / d`
that rounding moved by at most the share `1 / u` of the exact one. If the code
was not cut off at the greatest one, `code · s` is at most `s / 2 + |x| / u` away
from the weight `x`. All numbers are whole, in some common unit. -/
theorem quantize_close {x s : Int} {a : Int} {d u : Nat} {c : Int} (hd : 0 < d)
    (quotient : u * (a * s - x * d).natAbs ≤ x.natAbs * d)
    (near : 2 * (c * d - a).natAbs ≤ d) :
    2 * u * (c * s - x).natAbs ≤ u * s.natAbs + 2 * x.natAbs := by
  -- d (c s - x) = (c d - a) s + (a s - x d)
  have split : (d : Int) * (c * s - x) = (c * d - a) * s + (a * s - x * d) := by
    simp only [Int.mul_sub, Int.sub_mul, Int.mul_assoc]
    rw [Int.mul_left_comm (d : Int) c s, Int.mul_comm (d : Int) x]
    omega
  have both : d * (c * s - x).natAbs ≤ (c * d - a).natAbs * s.natAbs + (a * s - x * d).natAbs := by
    have := Int.natAbs_add_le ((c * d - a) * s) (a * s - x * d)
    rwa [← split, Int.natAbs_mul, Int.natAbs_mul, Int.natAbs_ofNat] at this
  generalize (c * s - x).natAbs = e at both ⊢
  generalize (a * s - x * d).natAbs = r at both quotient
  generalize (c * d - a).natAbs = h at both near
  apply Nat.le_of_mul_le_mul_left _ hd
  calc d * (2 * u * e) = 2 * u * (d * e) := by rw [Nat.mul_left_comm]
    _ ≤ 2 * u * (h * s.natAbs + r) := Nat.mul_le_mul_left _ both
    _ = u * (2 * h * s.natAbs) + 2 * (u * r) := by
      rw [Nat.mul_add, Nat.mul_assoc 2 h, Nat.mul_left_comm u 2, Nat.mul_assoc 2 u, Nat.mul_assoc 2 u]
    _ ≤ u * (d * s.natAbs) + 2 * (x.natAbs * d) :=
      Nat.add_le_add (Nat.mul_le_mul_left _ (Nat.mul_le_mul_right _ near))
        (Nat.mul_le_mul_left _ quotient)
    _ = d * (u * s.natAbs + 2 * x.natAbs) := by
      simp only [Nat.mul_add, Nat.mul_assoc, Nat.mul_left_comm, Nat.mul_comm]

/-- An affine group stores `c` for the weight `c · s + b`. A kernel may sum the
codes and the inputs apart and scale once. With exact numbers that is the same. -/
theorem affine_factor (s b : Int) : ∀ ps : List (Int × Int),
    (ps.map fun (x, c) => x * (c * s + b)).sum
      = (ps.map fun (x, c) => x * c).sum * s + (ps.map (·.1)).sum * b
  | [] => by simp
  | (x, c) :: rest => by
    have := affine_factor s b rest
    simp only [List.map_cons, List.sum_cons] at this ⊢
    rw [this, Int.add_mul, Int.add_mul, Int.mul_add, Int.mul_assoc x c s]
    omega

/-! ## Tensors -/

inductive Precision where
  | float32 | float64
  deriving DecidableEq, Repr

def Precision.format : Precision → Format
  | .float32 => Float.binary32
  | .float64 => Float.binary64

/-- The dtypes that this file defines. Ebo also has `Bool`, `Bit`, `Float16` and
`BFloat16`. -/
inductive Dtype where
  | int (bits : Nat)
  | uint (bits : Nat)
  | float (p : Precision)
  deriving DecidableEq, Repr

def Dtype.name : Dtype → String
  | .int b => s!"Int{b}"
  | .uint b => s!"UInt{b}"
  | .float .float32 => "Float32"
  | .float .float64 => "Float64"

/-- The number of a width from 1 to 64. -/
def width : List Char → Option Nat
  | [a] => bif a.isDigit && a != '0' then some (a.toNat - 48) else none
  | [a, b] =>
    let n := 10 * (a.toNat - 48) + (b.toNat - 48)
    bif a.isDigit && a != '0' && b.isDigit && n.ble 64 then some n else none
  | _ => none

/-- The dtype with a name, if this file defines it. -/
def named : List Char → Option Dtype
  | 'I' :: 'n' :: 't' :: cs => (width cs).map .int
  | 'U' :: 'I' :: 'n' :: 't' :: cs => (width cs).map .uint
  | ['F', 'l', 'o', 'a', 't', '3', '2'] => some (.float .float32)
  | ['F', 'l', 'o', 'a', 't', '6', '4'] => some (.float .float64)
  | _ => none

/-- Whether a whole number fits a dtype. -/
def Dtype.holds : Dtype → Int → Bool
  | .int b, n => decide (-(2 ^ (b - 1) : Nat) ≤ n) && decide (n < (2 ^ (b - 1) : Nat))
  | .uint b, n => decide (0 ≤ n) && decide (n < (2 ^ b : Nat))
  | .float _, _ => false

inductive Cells where
  | whole (cells : List Int)
  | real (p : Precision) (cells : List Num)
  deriving DecidableEq, Repr

end Tensor

structure Tensor where
  dtype : Tensor.Dtype
  shape : Tensor.Shape
  /-- Whole numbers, or numbers of the format of the dtype. -/
  cells : Tensor.Cells
  deriving DecidableEq, Repr

/-- What `quantize` makes. -/
structure Weights where
  codes : Tensor
  scales : Tensor
  deriving DecidableEq, Repr

end Ebo
