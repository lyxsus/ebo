/-!
A model of the certificate check behind `ebo-reflect --prove`, in
`crates/ebo-cli/src/bin/ebo-reflect/open.rs`, and a proof that it is sound.

The Rust code evaluates two integer polynomials on a grid that has more points
along every axis than the degree along that axis, and concludes that they agree
on all integers. This file proves that conclusion.
-/

namespace Ebo.Polynomial

/-! ## Expressions as rows

Each row names earlier rows by position. The last row is the result. -/

inductive Row where
  | input (k : Nat)
  | literal (n : Int)
  | add (left right : Nat)
  | mul (left right : Nat)
  | copy (left : Nat)
deriving DecidableEq, Repr

/-- One way to interpret the rows. `none` means that it gave up. -/
structure Ops (α : Type u) where
  input : Nat → Option α
  literal : Int → Option α
  add : α → α → Option α
  mul : α → α → Option α

def Ops.row (O : Ops α) (values : List α) : Row → Option α
  | .input k => O.input k
  | .literal n => O.literal n
  | .add l r => values[l]?.bind fun x => values[r]?.bind (O.add x)
  | .mul l r => values[l]?.bind fun x => values[r]?.bind (O.mul x)
  | .copy l => values[l]?

def Ops.run (O : Ops α) (values : List α) : List Row → Option α
  | [] => values.getLast?
  | row :: rest => (O.row values row).bind fun v => O.run (values ++ [v]) rest

abbrev Point := Nat → Int

/-- What an expression means: a function of its inputs over all integers. -/
def meaning : Ops (Point → Int) where
  input k := some fun p => p k
  literal n := some fun _ => n
  add f g := some fun p => f p + g p
  mul f g := some fun p => f p * g p

def denote (rows : List Row) : Option (Point → Int) := meaning.run [] rows

/-- Rust stops when an `i64` overflows. -/
def fits (n : Int) : Option Int :=
  if -9223372036854775808 ≤ n ∧ n ≤ 9223372036854775807 then some n else none

def evaluation (point : List Int) : Ops Int where
  input k := point[k]?
  literal n := some n
  add x y := fits (x + y)
  mul x y := fits (x * y)

def degree (axis : Nat) : Ops Nat where
  input k := some (if k = axis then 1 else 0)
  literal _ := some 0
  add x y := some (max x y)
  mul x y := if x + y ≤ 9223372036854775807 then some (x + y) else none

/-! ## The checker -/

structure Sample where
  point : List Int
  lhs : Int
  rhs : Int
deriving DecidableEq, Repr

/-- The grid point with number `i`. Axis values start at zero. -/
def gridPoint : List Nat → Nat → List Int
  | [], _ => []
  | d :: ds, i => ((i % (d + 1) : Nat) : Int) :: gridPoint ds (i / (d + 1))

def gridSize (degrees : List Nat) : Nat := degrees.foldr (fun d n => (d + 1) * n) 1

def checkDegree (a b : List Row) (axis d : Nat) : Bool :=
  match (degree axis).run [] a, (degree axis).run [] b with
  | some x, some y => d ≤ 32 && d == max x y
  | _, _ => false

def checkSample (a b : List Row) (degrees : List Nat) (i : Nat) (s : Sample) : Bool :=
  s.point == gridPoint degrees i
    && (evaluation s.point).run [] a == some s.lhs
    && (evaluation s.point).run [] b == some s.rhs
    && s.lhs == s.rhs

def check (a b : List Row) (degrees : List Nat) (samples : List Sample) : Bool :=
  (degrees.mapIdx (checkDegree a b)).all id
    && gridSize degrees ≤ 256
    && samples.length == gridSize degrees
    && (samples.mapIdx (checkSample a b degrees)).all id

/-! ## Degree by repeated differences

`Deg d f` says that taking the difference `f (x + 1) - f x` one time more than
`d` gives zero. This avoids coefficients. -/

def Deg : Nat → (Int → Int) → Prop
  | 0, f => ∀ x, f x = f 0
  | d + 1, f => Deg d fun x => f (x + 1) - f x

theorem Deg.const (c : Int) : ∀ d, Deg d fun _ => c
  | 0 => fun _ => rfl
  | d + 1 => by simpa [Deg] using Deg.const 0 d

theorem Deg.succ : ∀ {d f}, Deg d f → Deg (d + 1) f
  | 0, _, h => fun x => by simp only [h (x + 1), h x, h (0 + 1)]
  | d + 1, _, h => Deg.succ (d := d) h

theorem Deg.mono {d e : Nat} {f} (h : Deg d f) (le : d ≤ e) : Deg e f := by
  induction le with
  | refl => exact h
  | step _ ih => exact ih.succ

theorem Deg.add : ∀ {d f g}, Deg d f → Deg d g → Deg d fun x => f x + g x
  | 0, f, g, hf, hg => fun x => by have := hf x; have := hg x; simp only; omega
  | d + 1, f, g, hf, hg => by
    have := Deg.add (d := d) hf hg
    unfold Deg
    refine cast (congrArg (Deg d) (funext fun x => ?_)) this
    simp only; omega

theorem Deg.scale (c : Int) : ∀ {d f}, Deg d f → Deg d fun x => c * f x
  | 0, _, h => fun x => by simp only [h x]
  | d + 1, f, h => by
    have := Deg.scale c (d := d) h
    unfold Deg
    refine cast (congrArg (Deg d) (funext fun x => ?_)) this
    simp only [Int.mul_sub]

theorem Deg.shift : ∀ {d f}, Deg d f → Deg d fun x => f (x + 1)
  | 0, _, h => fun x => by simp only [h (x + 1), h (0 + 1)]
  | d + 1, _, h => Deg.shift (d := d) h

theorem Deg.mul : ∀ {a b f g}, Deg a f → Deg b g → Deg (a + b) fun x => f x * g x
  | 0, b, f, g, hf, hg => by
    have := Deg.scale (f 0) hg
    rw [Nat.zero_add]
    exact cast (congrArg (Deg b) (funext fun x => by rw [hf x])) this
  | a + 1, 0, f, g, hf, hg => by
    have := Deg.scale (g 0) hf
    exact cast (congrArg (Deg (a + 1)) (funext fun x => by rw [hg x, Int.mul_comm])) this
  | a + 1, b + 1, f, g, hf, hg => by
    have h₁ := Deg.mul (a := a) (b := b + 1) hf hg.shift
    have h₂ := Deg.mul (a := a + 1) (b := b) hf hg
    have e : a + 1 + b = a + (b + 1) := by omega
    rw [e] at h₂
    have := h₁.add h₂
    show Deg (a + 1 + b) _
    rw [e]
    refine cast (congrArg (Deg _) (funext fun x => ?_)) this
    simp only [Int.sub_mul, Int.mul_sub]; omega

/-- A function of degree `d` that is zero at `0, …, d` is zero everywhere. -/
theorem Deg.zero : ∀ {d f}, Deg d f → (∀ i : Nat, i ≤ d → f i = 0) → ∀ x, f x = 0
  | 0, _, h, z => fun x => by rw [h x]; exact z 0 (Nat.le_refl 0)
  | d + 1, f, h, z => by
    have flat := Deg.zero (d := d) h fun i hi => by
      have h₁ := z (i + 1) (by omega)
      have h₀ := z i (by omega)
      simp only [Int.natCast_add, Int.natCast_one] at h₁
      omega
    have z₀ : f 0 = 0 := z 0 (by omega)
    have up : ∀ n : Nat, f n = 0 := by
      intro n
      induction n with
      | zero => exact z₀
      | succ n ih =>
        have := flat n
        simp only [Int.natCast_add, Int.natCast_one]; omega
    have down : ∀ n : Nat, f (-n) = 0 := by
      intro n
      induction n with
      | zero => exact z₀
      | succ n ih =>
        have := flat (-((n + 1 : Nat) : Int))
        have e : -((n + 1 : Nat) : Int) + 1 = -(n : Int) := by omega
        rw [e] at this; omega
    intro x
    obtain ⟨n, rfl | rfl⟩ := Int.eq_nat_or_neg x
    · exact up n
    · exact down n

/-! ## Two interpretations of the same rows agree -/

def Related (R : α → β → Prop) (xs : List α) (ys : List β) : Prop :=
  xs.length = ys.length ∧ ∀ (i : Nat) (x : α) (y : β), xs[i]? = some x → ys[i]? = some y → R x y

theorem Related.nil (R : α → β → Prop) : Related R [] [] := ⟨rfl, by simp⟩

theorem Related.get {R : α → β → Prop} {xs : List α} {ys : List β} (h : Related R xs ys)
    {i : Nat} {x : α} (hx : xs[i]? = some x) : ∃ y, ys[i]? = some y ∧ R x y := by
  obtain ⟨hi, _⟩ := List.getElem?_eq_some_iff.mp hx
  have hy : ys[i]? = some (ys[i]'(h.1 ▸ hi)) := List.getElem?_eq_getElem _
  exact ⟨_, hy, h.2 i _ _ hx hy⟩

theorem Related.push {R : α → β → Prop} {xs : List α} {ys : List β} (h : Related R xs ys)
    {x : α} {y : β} (hxy : R x y) : Related R (xs ++ [x]) (ys ++ [y]) := by
  refine ⟨by simp [h.1], fun i a b ha hb => ?_⟩
  by_cases hi : i < xs.length
  · rw [List.getElem?_append_left hi] at ha
    rw [List.getElem?_append_left (h.1 ▸ hi)] at hb
    exact h.2 i a b ha hb
  · rw [List.getElem?_append_right (by omega)] at ha
    rw [List.getElem?_append_right (by have := h.1; omega), ← h.1] at hb
    have e : i - xs.length = 0 := by
      have := (List.getElem?_eq_some_iff.mp ha).1
      simp at this; omega
    simp [e] at ha hb
    subst ha hb; exact hxy

/-- Whenever `O` succeeds on an operation, `P` does too, with related results. -/
structure Simulates (R : α → β → Prop) (O : Ops α) (P : Ops β) : Prop where
  input : ∀ k x, O.input k = some x → ∃ y, P.input k = some y ∧ R x y
  literal : ∀ n x, O.literal n = some x → ∃ y, P.literal n = some y ∧ R x y
  add : ∀ a b x y z, R a x → R b y → O.add a b = some z →
    ∃ w, P.add x y = some w ∧ R z w
  mul : ∀ a b x y z, R a x → R b y → O.mul a b = some z →
    ∃ w, P.mul x y = some w ∧ R z w

theorem Simulates.row {R : α → β → Prop} {O : Ops α} {P : Ops β} (S : Simulates R O P)
    {xs : List α} {ys : List β} (h : Related R xs ys) (r : Row) {x : α}
    (hx : O.row xs r = some x) : ∃ y, P.row ys r = some y ∧ R x y := by
  cases r with
  | input k => exact S.input k x hx
  | literal n => exact S.literal n x hx
  | copy l => exact h.get hx
  | add l r =>
    simp only [Ops.row, Option.bind_eq_some] at hx
    obtain ⟨a, ha, b, hb, hz⟩ := hx
    obtain ⟨u, hu, ru⟩ := h.get ha
    obtain ⟨w, hw, rw'⟩ := h.get hb
    simpa [Ops.row, hu, hw] using S.add a b u w x ru rw' hz
  | mul l r =>
    simp only [Ops.row, Option.bind_eq_some] at hx
    obtain ⟨a, ha, b, hb, hz⟩ := hx
    obtain ⟨u, hu, ru⟩ := h.get ha
    obtain ⟨w, hw, rw'⟩ := h.get hb
    simpa [Ops.row, hu, hw] using S.mul a b u w x ru rw' hz

theorem Simulates.run {R : α → β → Prop} {O : Ops α} {P : Ops β} (S : Simulates R O P) :
    ∀ (rows : List Row) (xs : List α) (ys : List β) (x : α), Related R xs ys →
      O.run xs rows = some x → ∃ y, P.run ys rows = some y ∧ R x y
  | [], xs, ys, x, h, hx => by
    simp only [Ops.run, List.getLast?_eq_getElem?] at hx ⊢
    rw [← h.1]; exact h.get hx
  | r :: rest, xs, ys, x, h, hx => by
    simp only [Ops.run, Option.bind_eq_some] at hx
    obtain ⟨a, ha, hrest⟩ := hx
    obtain ⟨b, hb, rab⟩ := S.row h r ha
    simp only [Ops.run, hb, Option.some_bind]
    exact S.run rest _ _ x (h.push rab) hrest

/-- The point that a list of coordinates stands for. -/
def pointOf (xs : List Int) : Point := fun k => xs[k]?.getD 0

theorem fits_eq {n m : Int} (h : fits n = some m) : m = n := by
  unfold fits at h; split at h <;> simp_all

theorem evaluation_sound (point : List Int) :
    Simulates (fun n f => f (pointOf point) = n) (evaluation point) meaning where
  input k x h := ⟨_, rfl, by simp only [evaluation] at h; simp [pointOf, h]⟩
  literal n x h := ⟨_, rfl, by simp [evaluation] at h; exact h⟩
  add a b f g z hf hg h := ⟨_, rfl, by simp only [hf, hg]; exact (fits_eq h).symm⟩
  mul a b f g z hf hg h := ⟨_, rfl, by simp only [hf, hg]; exact (fits_eq h).symm⟩

def Point.set (p : Point) (axis : Nat) (x : Int) : Point :=
  fun k => if k = axis then x else p k

/-- Degree along one axis, whatever the other inputs are. -/
def DegIn (axis d : Nat) (f : Point → Int) : Prop :=
  ∀ p : Point, Deg d fun x => f (p.set axis x)

theorem degree_sound (axis : Nat) : Simulates (DegIn axis) (degree axis) meaning where
  input k d h := by
    refine ⟨_, rfl, fun p => ?_⟩
    simp only [degree, Option.some.injEq] at h
    subst h
    by_cases e : k = axis
    · simp only [e, if_true, Point.set]
      intro x; simp only; omega
    · simp only [e, if_false, Point.set]
      exact Deg.const _ _
  literal n d h := ⟨_, rfl, fun _ => Deg.const _ _⟩
  add a b f g d hf hg h := by
    refine ⟨_, rfl, fun p => ?_⟩
    simp only [degree, Option.some.injEq] at h
    subst h
    exact ((hf p).mono (Nat.le_max_left _ _)).add ((hg p).mono (Nat.le_max_right _ _))
  mul a b f g d hf hg h := by
    refine ⟨_, rfl, fun p => ?_⟩
    simp only [degree] at h
    split at h
    · cases h; exact (hf p).mul (hg p)
    · cases h

/-! ## From the grid to all integers -/

/-- `x` is a coordinate of the grid along an axis of degree `d`. -/
def OnAxis (d : Nat) (x : Int) : Prop := ∃ n : Nat, n ≤ d ∧ x = n

theorem gridPoint_surjective : ∀ (degrees : List Nat) (p : Point),
    (∀ i d, degrees[i]? = some d → OnAxis d (p i)) →
    ∃ i, i < gridSize degrees ∧
      ∀ k, k < degrees.length → pointOf (gridPoint degrees i) k = p k
  | [], _, _ => ⟨0, by simp [gridSize], by simp⟩
  | d :: ds, p, h => by
    obtain ⟨j, hj, hp⟩ := gridPoint_surjective ds (fun k => p (k + 1))
      fun i e he => h (i + 1) e (by simpa using he)
    obtain ⟨n, hn, hx⟩ := h 0 d rfl
    have pos : 0 < d + 1 := by omega
    refine ⟨n + (d + 1) * j, ?_, fun k hk => ?_⟩
    · have : (d + 1) * (j + 1) ≤ (d + 1) * gridSize ds := Nat.mul_le_mul_left _ hj
      rw [Nat.mul_add] at this
      show _ < (d + 1) * gridSize ds
      omega
    · have m : (n + (d + 1) * j) % (d + 1) = n := by
        rw [Nat.add_mul_mod_self_left]; exact Nat.mod_eq_of_lt (by omega)
      have q : (n + (d + 1) * j) / (d + 1) = j := by
        rw [Nat.add_mul_div_left _ _ pos, Nat.div_eq_of_lt (by omega)]; omega
      cases k with
      | zero => simp [pointOf, gridPoint, m, hx]
      | succ k =>
        have := hp k (by simpa using hk)
        simpa [pointOf, gridPoint, q] using this

/-- If `f` has degree at most `degrees[i]` along each axis `i` and is zero on
the grid, it is zero on every integer point. -/
theorem zero_of_grid (f : Point → Int) (degrees : List Nat)
    (hd : ∀ i d, degrees[i]? = some d → DegIn i d f)
    (hz : ∀ p : Point, (∀ i, degrees.length ≤ i → p i = 0) →
      (∀ i d, degrees[i]? = some d → OnAxis d (p i)) → f p = 0) :
    ∀ (k : Nat) (p : Point), k ≤ degrees.length →
      (∀ i, degrees.length ≤ i → p i = 0) →
      (∀ i d, k ≤ i → degrees[i]? = some d → OnAxis d (p i)) → f p = 0
  | 0, p, _, h₀, h => hz p h₀ fun i d => h i d (Nat.zero_le i)
  | k + 1, p, hk, h₀, h => by
    have hget : degrees[k]? = some (degrees[k]'hk) := List.getElem?_eq_getElem hk
    have line := (hd k _ hget p).zero (fun n hn => by
      refine zero_of_grid f degrees hd hz k _ (by omega) (fun i hi => ?_) fun i d hi hdi => ?_
      · have : i ≠ k := by omega
        simp [Point.set, this, h₀ i hi]
      · by_cases e : i = k
        · subst e
          rw [hget] at hdi; cases hdi
          exact ⟨n, hn, by simp [Point.set]⟩
        · simpa [Point.set, e] using h i d (by omega) hdi) (p k)
    have : p.set k (p k) = p := by
      funext i; by_cases e : i = k <;> simp [Point.set, e]
    simpa [this] using line

/-- **An accepted certificate proves the identity.** Both expressions are well
formed, and they have the same value for every choice of integers, however
large. Overflow of the machine integers that Rust uses plays no part in it. -/
theorem check_sound {a b : List Row} {degrees : List Nat} {samples : List Sample}
    (h : check a b degrees samples = true) (positive : degrees ≠ []) :
    ∃ f g, denote a = some f ∧ denote b = some g ∧
      ∀ xs : List Int, xs.length = degrees.length → f (pointOf xs) = g (pointOf xs) := by
  simp only [check, Bool.and_eq_true, decide_eq_true_eq, beq_iff_eq, List.all_eq_true,
    List.mem_mapIdx, id] at h
  obtain ⟨⟨⟨hdeg, _⟩, hlen⟩, hsam⟩ := h
  have deg : ∀ i d, degrees[i]? = some d → ∃ x y, (degree i).run [] a = some x ∧
      (degree i).run [] b = some y ∧ d = max x y := by
    intro i d hi
    obtain ⟨hlt, rfl⟩ := List.getElem?_eq_some_iff.mp hi
    have := hdeg _ ⟨i, hlt, rfl⟩
    unfold checkDegree at this
    split at this
    · next x y hx hy =>
      simp only [Bool.and_eq_true, beq_iff_eq] at this
      exact ⟨x, y, hx, hy, this.2⟩
    · cases this
  obtain ⟨d₀, hd₀⟩ : ∃ d, degrees[0]? = some d := by
    cases degrees with
    | nil => exact absurd rfl positive
    | cons d _ => exact ⟨d, rfl⟩
  obtain ⟨_, _, hx, hy, _⟩ := deg 0 d₀ hd₀
  obtain ⟨f, hf, _⟩ := (degree_sound 0).run a [] [] _ (.nil _) hx
  obtain ⟨g, hg, _⟩ := (degree_sound 0).run b [] [] _ (.nil _) hy
  refine ⟨f, g, hf, hg, fun xs hxs => ?_⟩
  have bound : ∀ i d, degrees[i]? = some d → DegIn i d fun p => f p + -1 * g p := by
    intro i d hi p
    obtain ⟨x, y, hx, hy, rfl⟩ := deg i d hi
    obtain ⟨f', hf', df⟩ := (degree_sound i).run a [] [] _ (.nil _) hx
    obtain ⟨g', hg', dg⟩ := (degree_sound i).run b [] [] _ (.nil _) hy
    cases hf.symm.trans hf'
    cases hg.symm.trans hg'
    exact ((df p).mono (Nat.le_max_left _ _)).add
      (((dg p).mono (Nat.le_max_right _ _)).scale (-1))
  have grid : ∀ p : Point, (∀ i, degrees.length ≤ i → p i = 0) →
      (∀ i d, degrees[i]? = some d → OnAxis d (p i)) → f p + -1 * g p = 0 := by
    intro p h₀ hp
    obtain ⟨i, hi, hik⟩ := gridPoint_surjective degrees p hp
    have hlt : i < samples.length := hlen ▸ hi
    have := hsam _ ⟨i, hlt, rfl⟩
    simp only [checkSample, Bool.and_eq_true, beq_iff_eq] at this
    obtain ⟨⟨⟨hpt, hl⟩, hr⟩, heq⟩ := this
    have same : pointOf samples[i].point = p := by
      funext k
      rw [hpt]
      by_cases hk : k < degrees.length
      · exact hik k hk
      · have len : ∀ (ds : List Nat) (n : Nat), (gridPoint ds n).length = ds.length := by
          intro ds; induction ds with
          | nil => intro; rfl
          | cons d ds ih => intro n; simp [gridPoint, ih]
        rw [h₀ k (by omega)]
        have out : (gridPoint degrees i)[k]? = none :=
          List.getElem?_eq_none (by rw [len]; omega)
        simp [pointOf, out]
    obtain ⟨f', hf', vf⟩ := (evaluation_sound _).run a [] [] _ (.nil _) hl
    obtain ⟨g', hg', vg⟩ := (evaluation_sound _).run b [] [] _ (.nil _) hr
    cases hf.symm.trans hf'
    cases hg.symm.trans hg'
    rw [same] at vf vg
    omega
  have := zero_of_grid _ degrees bound grid degrees.length (pointOf xs) (Nat.le_refl _)
    (fun i hi => by simp [pointOf, List.getElem?_eq_none (hxs ▸ hi)])
    (fun i d hi hdi => by
      have := (List.getElem?_eq_some_iff.mp hdi).1
      omega)
  omega

end Ebo.Polynomial
