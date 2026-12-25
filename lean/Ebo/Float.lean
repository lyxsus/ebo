/-
Floating point numbers as Ebo uses them: finite IEEE 754 numbers of the formats
binary32 and binary64, whose operations round the exact result to the nearest
number, and to an even last digit when two are equally near.

A number is a sign, a whole number `man` and an exponent, and its value is
`± man · 2^exp`. Ebo keeps no infinity and no NaN in a tensor or a scalar: an
operation whose result is not finite is an error. Here it gives `none`.

The proofs below are about whole numbers only. A number of a format is a multiple
of its smallest one, and `Num.units` says how many times.
-/
namespace Ebo.Float

/-- A format: how many binary digits a number has, and the least and the greatest
exponent of its last digit. -/
structure Format where
  digits : Nat
  low : Int
  high : Int
  deriving DecidableEq, Repr

def binary32 : Format := ⟨24, -149, 104⟩
def binary64 : Format := ⟨53, -1074, 971⟩

/-- `± man · 2^exp`. Zero has a sign too. -/
structure Num where
  neg : Bool
  man : Nat
  exp : Int
  deriving DecidableEq, Repr, Inhabited

/-! ## The nearest whole number -/

/-- The whole number nearest to `n / d`, and the even one of two. -/
def nearest (n d : Nat) : Nat :=
  let q := n / d
  let r := n % d
  bif (2 * r).blt d then q
  else bif d.blt (2 * r) then q + 1
  else q + q % 2

/-- `n / d` rounded, where a half goes away from zero. -/
def nearestAway (n d : Nat) : Nat :=
  bif (2 * (n % d)).blt d then n / d else n / d + 1

theorem blt_true {a b : Nat} : a.blt b = true ↔ a < b := by
  simp only [Nat.blt, Nat.ble_eq]; exact Iff.rfl

theorem blt_false {a b : Nat} : a.blt b = false ↔ b ≤ a := by
  rw [← Bool.not_eq_true, blt_true]; omega

/-- The rounded number is at most half a unit away. -/
theorem nearest_close (n d : Nat) (h : 0 < d) :
    2 * (d * nearest n d) ≤ 2 * n + d ∧ 2 * n ≤ 2 * (d * nearest n d) + d := by
  have split := Nat.div_add_mod n d
  have small := Nat.mod_lt n h
  simp only [nearest]
  cases a : (2 * (n % d)).blt d
  · have a := blt_false.1 a
    cases b : d.blt (2 * (n % d))
    · have b := blt_false.1 b
      simp only [cond_false]
      rcases Nat.mod_two_eq_zero_or_one (n / d) with e | e <;>
        rw [e] <;> simp only [Nat.mul_add, Nat.mul_one, Nat.mul_zero] <;> omega
    · simp only [cond_false, cond_true, Nat.mul_add, Nat.mul_one]; omega
  · have a := blt_true.1 a
    simp only [cond_true]; omega

theorem nearestAway_close (n d : Nat) (h : 0 < d) :
    2 * (d * nearestAway n d) ≤ 2 * n + d ∧ 2 * n ≤ 2 * (d * nearestAway n d) + d := by
  have split := Nat.div_add_mod n d
  have small := Nat.mod_lt n h
  simp only [nearestAway]
  cases a : (2 * (n % d)).blt d
  · have a := blt_false.1 a
    simp only [cond_false, Nat.mul_add, Nat.mul_one]; omega
  · have a := blt_true.1 a
    simp only [cond_true]; omega

/-- No whole number is nearer to `n / d` than one that is half a unit away. -/
theorem closest {n d q : Nat} (h : 2 * (d * q) ≤ 2 * n + d ∧ 2 * n ≤ 2 * (d * q) + d) (k : Nat) :
    ((d * q : Nat) - (n : Int)).natAbs ≤ ((d * k : Nat) - (n : Int)).natAbs := by
  rcases Nat.lt_trichotomy k q with l | l | l
  · have := Nat.mul_le_mul_left d (show k + 1 ≤ q from l)
    rw [Nat.mul_add, Nat.mul_one] at this; omega
  · rw [l]; exact Nat.le_refl _
  · have := Nat.mul_le_mul_left d (show q + 1 ≤ k from l)
    rw [Nat.mul_add, Nat.mul_one] at this; omega

theorem nearest_best (n d : Nat) (h : 0 < d) (k : Nat) :
    ((d * nearest n d : Nat) - (n : Int)).natAbs ≤ ((d * k : Nat) - (n : Int)).natAbs :=
  closest (nearest_close n d h) k

/-- Between two equally near numbers, the result is the even one. -/
theorem nearest_even (n d : Nat) (tie : 2 * (n % d) = d) :
    nearest n d % 2 = 0 := by
  have a : (2 * (n % d)).blt d = false := blt_false.2 (by omega)
  have b : d.blt (2 * (n % d)) = false := blt_false.2 (by omega)
  simp only [nearest, a, b, cond_false]
  omega

theorem nearest_zero (d : Nat) : nearest 0 d = 0 := by
  cases d with
  | zero => rfl
  | succ d =>
    simp only [nearest, Nat.zero_div, Nat.zero_mod, blt_true.2 (show 2 * 0 < d + 1 by omega), cond_true]

theorem nearest_one (n : Nat) : nearest n 1 = n := by
  have := nearest_close n 1 (by decide)
  omega

/-! ## The number of digits -/

/-- `Nat.log2` counts by halving, which Lean's kernel can follow. -/
def halving : (fuel : Nat) → Nat → Nat
  | 0, _ => 0
  | k + 1, n => bif n.blt 2 then 0 else halving k (n / 2) + 1

/-- `Nat.log2` in few steps: first ask for 2^i digits at once. -/
def digits : Nat → Nat → Nat
  | 0, n => halving n n
  | i + 1, n => bif n.blt (2 ^ 2 ^ i) then digits i n else 2 ^ i + digits i (n / 2 ^ 2 ^ i)

def log (n : Nat) : Nat := digits 12 n

theorem log_unique {n k : Nat} (h : 2 ^ k ≤ n) (l : n < 2 ^ (k + 1)) : n.log2 = k := by
  have z : n ≠ 0 := by have := Nat.two_pow_pos k; omega
  have := (Nat.log2_lt z).2 l
  have := (Nat.le_log2 z).2 h
  omega

theorem log_shift {n k : Nat} (h : 2 ^ k ≤ n) : n.log2 = k + (n / 2 ^ k).log2 := by
  have pos := Nat.two_pow_pos k
  have some_ : n / 2 ^ k ≠ 0 := by
    have := Nat.div_pos h pos; omega
  apply log_unique
  · rw [Nat.pow_add, Nat.mul_comm]
    exact (Nat.le_div_iff_mul_le pos).1 (Nat.log2_self_le some_)
  · rw [Nat.add_assoc, Nat.pow_add, Nat.mul_comm]
    exact (Nat.div_lt_iff_lt_mul pos).1 ((Nat.log2_lt some_).1 (Nat.lt_succ_self _))

theorem halving_eq : ∀ k n, n ≤ k → halving k n = n.log2
  | 0, n, h => by obtain rfl : n = 0 := by omega
                  simp [halving, Nat.log2]
  | k + 1, n, h => by
    unfold halving
    cases c : n.blt 2
    · have c := blt_false.1 c
      rw [cond_false, halving_eq k (n / 2) (by omega), log_shift (k := 1) c, Nat.add_comm]
    · have c := blt_true.1 c
      rw [Nat.log2, if_neg (by omega)]; rfl

theorem digits_eq : ∀ i n, digits i n = n.log2
  | 0, n => halving_eq n n (Nat.le_refl n)
  | i + 1, n => by
    unfold digits
    cases c : n.blt (2 ^ 2 ^ i)
    · rw [cond_false, digits_eq i, ← log_shift (blt_false.1 c)]
    · rw [cond_true, digits_eq i]

theorem log_eq (n : Nat) : log n = n.log2 := digits_eq 12 n

/-! ## Rounding to a format -/

/-- `2^e` for an exponent that is not negative, and 1 otherwise. -/
def pow (e : Int) : Nat := 2 ^ e.toNat

/-- `n · 2^s / d` rounded to a whole number. -/
def scaled (n d : Nat) (s : Int) : Nat := nearest (n * pow s) (d * pow (-s))

/-- The exponent of the first binary digit of `n / d`. -/
def leading (n d : Nat) : Int :=
  let g := (log n : Int) - log d
  bif (n * pow (-g)).blt (d * pow g) then g - 1 else g

/-- `± (n / d) · 2^e` rounded to a format, or nothing if that is too large. -/
def round (f : Format) (neg : Bool) (n d : Nat) (e : Int) : Option Num :=
  bif n == 0 then some ⟨neg, 0, f.low⟩ else
  let t := max f.low (e + leading n d - (f.digits - 1 : Nat))
  let q := scaled n d (e - t)
  let (q, t) := bif q == 2 ^ f.digits then (2 ^ (f.digits - 1), t + 1) else (q, t)
  bif decide (t ≤ f.high) then some ⟨neg, q, bif q == 0 then f.low else t⟩ else none

/-- How many times a number is the smallest one of its format, with its sign. -/
def Num.units (f : Format) (x : Num) : Int :=
  let n : Int := x.man * pow (x.exp - f.low)
  bif x.neg then -n else n

/-- Round a whole number of units. An exact zero is not negative, unless `zero`
says so. -/
def ofUnits (f : Format) (zero : Bool) (n : Int) : Option Num :=
  round f (bif n == 0 then zero else decide (n < 0)) n.natAbs 1 f.low

/-! ## The operations -/

def Num.negate (x : Num) : Num := { x with neg := !x.neg }

/-- The exact sum, rounded once. -/
def add (f : Format) (x y : Num) : Option Num := ofUnits f (x.neg && y.neg) (x.units f + y.units f)

def sub (f : Format) (x y : Num) : Option Num := add f x y.negate

/-- The exact product, rounded once. -/
def mul (f : Format) (x y : Num) : Option Num :=
  round f (x.neg != y.neg) (x.man * y.man) 1 (x.exp + y.exp)

/-- The exact quotient, rounded once. Division by zero has no finite result. -/
def div (f : Format) (x y : Num) : Option Num :=
  bif y.man == 0 then none else round f (x.neg != y.neg) x.man y.man (x.exp - y.exp)

/-- The largest whole number whose square is at most `n`, for `n` below `2^120`. -/
def isqrt (n : Nat) : Nat :=
  (List.range 60).reverse.foldl (fun s i => bif decide ((s + 2 ^ i) * (s + 2 ^ i) ≤ n)
    then s + 2 ^ i else s) 0

/-- The square root, rounded once. A negative number other than zero has none. The root
is taken with at least 40 binary digits, and a last digit says whether it is exact. -/
def sqrt (f : Format) (x : Num) : Option Num :=
  bif x.man == 0 then some ⟨x.neg, 0, f.low⟩ else bif x.neg then none else
  let k : Nat := bif (x.exp - 80) % 2 == 0 then 80 else 81
  let n := x.man * 2 ^ k
  let s := isqrt n
  round f false (bif s * s == n then 2 * s else 2 * s + 1) 1 ((x.exp - k) / 2 - 1)

/-- `x · y + z`, rounded once. Ebo's products on the CPU never use it. -/
def fma (f : Format) (x y z : Num) : Option Num :=
  let low := min (x.exp + y.exp) z.exp
  let part (neg : Bool) (n : Nat) (e : Int) : Int :=
    let n : Int := n * pow (e - low)
    bif neg then -n else n
  let n := part (x.neg != y.neg) (x.man * y.man) (x.exp + y.exp) + part z.neg z.man z.exp
  round f (bif n == 0 then (x.neg != y.neg) && z.neg else decide (n < 0)) n.natAbs 1 low

/-- The same number in another format, rounded if it has too many digits. -/
def Num.to (f : Format) (x : Num) : Option Num := round f x.neg x.man 1 x.exp

/-- An exact fraction as a number. Ebo goes through binary64, so a number of
binary32 is rounded twice. -/
def ofFraction (f : Format) (n : Int) (d : Nat) : Option Num :=
  (round binary64 (decide (n < 0)) n.natAbs d 0).bind (Num.to f)

/-- Whether two numbers have the same value. Both zeros do. -/
def Num.same (x y : Num) : Bool := x.units binary64 == y.units binary64

def Num.below (x y : Num) : Bool := decide (x.units binary64 < y.units binary64)

/-! ## How far rounding goes -/

/-- A whole number rounded to `p` binary digits. -/
def shorten (p : Nat) (n : Nat) : Nat :=
  bif (log n).blt p then n
  else nearest n (2 ^ (log n + 1 - p)) * 2 ^ (log n + 1 - p)

def rounded (p : Nat) (x : Int) : Int :=
  bif decide (x < 0) then -(shorten p x.natAbs : Int) else shorten p x.natAbs

/-- Rounding changes a number by at most the share `2^-p` of it. -/
theorem shorten_close (p n : Nat) :
    2 ^ p * shorten p n ≤ 2 ^ p * n + n ∧ 2 ^ p * n ≤ 2 ^ p * shorten p n + n := by
  unfold shorten
  rw [log_eq]
  cases h : n.log2.blt p
  · simp only [cond_false]
    have h := blt_false.1 h
    by_cases zero : n = 0
    · subst zero
      simp only [log_eq, nearest_zero]
      omega
    have large : 2 ^ n.log2 ≤ n := Nat.log2_self_le zero
    generalize hd : 2 ^ (n.log2 + 1 - p) = d
    have dp : 2 ^ p * d = 2 * 2 ^ n.log2 := by
      rw [← hd, ← Nat.pow_add, show p + (n.log2 + 1 - p) = n.log2 + 1 by omega, Nat.pow_succ,
        Nat.mul_comm]
    have pos : 0 < d := hd ▸ Nat.two_pow_pos _
    obtain ⟨up, down⟩ := nearest_close n d pos
    rw [Nat.mul_comm (nearest n d) d]
    generalize d * nearest n d = m at up down ⊢
    have up := Nat.mul_le_mul_left (2 ^ p) up
    have down := Nat.mul_le_mul_left (2 ^ p) down
    simp only [Nat.mul_add, dp, Nat.mul_left_comm (2 ^ p) 2] at up down
    omega
  · simp only [cond_true]; omega

theorem shorten_zero (p : Nat) : shorten p 0 = 0 := by
  have := (shorten_close p 0).1
  rcases Nat.mul_eq_zero.1 (show 2 ^ p * shorten p 0 = 0 by omega) with h | h
  · have := Nat.two_pow_pos p; omega
  · exact h

/-- The share of `|x|` that rounding may add or take away, for whole numbers. -/
theorem rounded_close (p : Nat) (x : Int) :
    2 ^ p * (rounded p x - x).natAbs ≤ x.natAbs := by
  obtain ⟨up, down⟩ := shorten_close p x.natAbs
  have key : ∀ m n : Nat, 2 ^ p * m ≤ 2 ^ p * n + n → 2 ^ p * n ≤ 2 ^ p * m + n →
      2 ^ p * ((m : Int) - n).natAbs ≤ n := by
    intro m n up down
    rcases Nat.le_total m n with l | l
    · rw [show ((m : Int) - n).natAbs = n - m by omega, Nat.mul_sub]; omega
    · rw [show ((m : Int) - n).natAbs = m - n by omega, Nat.mul_sub]; omega
  have := key _ _ up down
  unfold rounded
  by_cases h : x < 0
  · simp only [h, decide_true, cond_true]
    rwa [show (-(shorten p x.natAbs : Int) - x).natAbs
      = ((shorten p x.natAbs : Int) - x.natAbs).natAbs by omega]
  · simp only [h, decide_false, cond_false]
    rwa [show ((shorten p x.natAbs : Int) - x).natAbs
      = ((shorten p x.natAbs : Int) - x.natAbs).natAbs by omega]

theorem pow_nat (k : Nat) : pow (k : Int) = 2 ^ k := rfl

theorem pow_neg (k : Nat) : pow (-(k : Int)) = 1 := by
  simp [pow]

theorem leading_one (n : Nat) (h : n ≠ 0) : leading n 1 = n.log2 := by
  have one : (1 : Nat).log2 = 0 := log_unique (by decide) (by decide)
  have large := Nat.log2_self_le h
  simp only [leading, log_eq, one, Int.ofNat_zero, Int.sub_zero, pow_neg, Nat.mul_one, Nat.one_mul,
    pow_nat, blt_false.2 large, cond_false]

/-- What `round` does to a whole number of units is what `rounded` does. So a
result of `add` is the exact sum with an error of at most the share `2^-digits`,
also where the numbers are so small that they lose digits. -/
theorem round_units {f : Format} (digits : 0 < f.digits) {neg : Bool} {n : Nat} {x : Num}
    (h : round f neg n 1 f.low = some x) :
    x.neg = neg ∧ (x.man * pow (x.exp - f.low) : Nat) = shorten f.digits n := by
  unfold round at h
  by_cases zero : n = 0
  · subst zero
    simp only [beq_self_eq_true, cond_true, Option.some.injEq] at h
    subst h
    refine ⟨rfl, ?_⟩
    simp only [Nat.zero_mul, shorten_zero]
  simp only [show (n == 0) = false by simpa using zero, cond_false, leading_one n zero] at h
  -- The number of digits to drop.
  let k := n.log2 + 1 - f.digits
  have top : max f.low (f.low + (n.log2 : Int) - (f.digits - 1 : Nat)) = f.low + (k : Nat) := by
    simp only [k]; omega
  rw [top] at h
  have q : scaled n 1 (f.low - (f.low + (k : Nat))) = nearest n (2 ^ k) := by
    rw [show f.low - (f.low + (k : Nat)) = -(k : Int) by omega]
    simp only [scaled, pow_neg, Nat.mul_one, Nat.one_mul, Int.neg_neg, pow_nat]
  rw [q] at h
  have value : nearest n (2 ^ k) * 2 ^ k = shorten f.digits n := by
    unfold shorten
    rw [log_eq]
    cases c : n.log2.blt f.digits
    · rfl
    · have : k = 0 := by have := blt_true.1 c; simp only [k]; omega
      simp [this, nearest_one]
  rw [← value]
  cases full : nearest n (2 ^ k) == 2 ^ f.digits
  · simp only [full, cond_false] at h
    cases fits : decide (f.low + (k : Nat) ≤ f.high) <;> simp only [fits, cond_false, cond_true] at h
    · cases h
    · simp only [Option.some.injEq] at h
      subst h
      refine ⟨rfl, ?_⟩
      cases z : nearest n (2 ^ k) == 0
      · simp only [cond_false]
        rw [show f.low + (k : Nat) - f.low = (k : Int) by omega, pow_nat]
      · have z : nearest n (2 ^ k) = 0 := by simpa using z
        simp [z]
  · have full : nearest n (2 ^ k) = 2 ^ f.digits := by simpa using full
    simp only [full, beq_self_eq_true, cond_true] at h
    have some_ : (2 ^ (f.digits - 1) == 0) = false := by
      have : 0 < 2 ^ (f.digits - 1) := Nat.two_pow_pos _
      simp; omega
    simp only [some_, cond_false] at h
    cases fits : decide (f.low + (k : Nat) + 1 ≤ f.high) <;>
      simp only [fits, cond_false, cond_true] at h
    · cases h
    · simp only [Option.some.injEq] at h
      subst h
      refine ⟨rfl, ?_⟩
      show 2 ^ (f.digits - 1) * pow (f.low + (k : Nat) + 1 - f.low) = _
      rw [show f.low + (k : Nat) + 1 - f.low = ((k + 1 : Nat) : Int) by omega, pow_nat, full,
        ← Nat.pow_add, ← Nat.pow_add]
      congr 1; omega

/-- A finite sum is the exact sum of the two numbers, rounded once. -/
theorem add_units {f : Format} (digits : 0 < f.digits) {x y z : Num} (h : add f x y = some z) :
    z.units f = rounded f.digits (x.units f + y.units f) := by
  unfold add ofUnits at h
  generalize x.units f + y.units f = n at h ⊢
  obtain ⟨sign, value⟩ := round_units digits h
  unfold Num.units rounded
  simp only [← Int.ofNat_mul, value, sign]
  by_cases zero : n = 0
  · subst zero
    simp [shorten_zero]
  · simp only [show (n == 0) = false by simpa using zero, cond_false]

/-- A sum of two finite numbers is off by at most the share `2^-digits`. -/
theorem add_close {f : Format} (digits : 0 < f.digits) {x y z : Num} (h : add f x y = some z) :
    2 ^ f.digits * (z.units f - (x.units f + y.units f)).natAbs ≤ (x.units f + y.units f).natAbs :=
  add_units digits h ▸ rounded_close _ _

/-- A sum does not depend on the order of its two parts. -/
theorem add_comm (f : Format) (x y : Num) : add f x y = add f y x := by
  simp only [add, Int.add_comm, Bool.and_comm]

theorem mul_comm (f : Format) (x y : Num) : mul f x y = mul f y x := by
  simp only [mul, Int.add_comm, Nat.mul_comm, bne_comm]

/-- But the order of several sums matters, so `add` is not associative. -/
theorem add_not_associative : ∃ x y z : Num,
    ((add binary32 x y).bind (add binary32 · z)) ≠ (add binary32 y z).bind (add binary32 x) :=
  ⟨⟨false, 2 ^ 23, 1⟩, ⟨false, 2 ^ 23, -23⟩, ⟨true, 2 ^ 23, 1⟩, by decide +kernel⟩

end Ebo.Float
