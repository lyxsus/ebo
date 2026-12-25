import Ebo.Float

/-! The Float32 functions of Ebo's dense operations: `ebo-runtime/src/program/math32.rs`
and the `libm` crate that it uses. Every operation here rounds as theirs does, so the
bits are the same. -/

namespace Ebo.Math32

open Ebo.Float (Num binary32 binary64)

/-- The bits of a Float32 number without its sign. -/
def bits (x : Num) : Nat :=
  bif x.man.blt 8388608 then x.man else (x.exp + 150).toNat * 8388608 + x.man - 8388608

def add := Float.add binary32
def sub := Float.sub binary32
def mul := Float.mul binary32
def div := Float.div binary32
def wide := Float.Num.to binary64
def narrow := Float.Num.to binary32
def add64 := Float.add binary64
def sub64 := Float.sub binary64
def mul64 := Float.mul binary64

def zero : Num := ⟨false, 0, -149⟩
def one : Num := ⟨false, 8388608, -23⟩
def two : Num := ⟨false, 8388608, -22⟩
def half : Num := ⟨false, 8388608, -24⟩

/-! ## exp -/

/-- The digits of `2^(i/32)` in Float64. -/
def powers : List Nat :=
  [4503599627370496, 4602215617889652, 4702991017412879, 4805973110840145,
    4911210218475899, 5018751718701482, 5128648071143992, 5240950840352481,
    5355712719992597, 5472987557571019, 5592830379701282, 5715297417922861,
    5840446135085607, 5968335252311938, 6099024776549417, 6232576028726661,
    6369051672525773, 6508515743784820, 6651033680544135, 6796672353750547,
    6945500098633947, 7097586746770917, 7253003658850448, 7411823758157149,
    7574121564787629, 7739973230616135, 7909456575025820, 8082651121422441,
    8259638134547591, 8440500658608991, 8625323556245722, 8814193548346688]

def shift : Num := ⟨false, 6755399441055744, 0⟩

/-- `e^x`, or nothing if that is too large for Float32. -/
def exp (x : Num) : Option Num :=
  bif !x.neg && !(bits x).blt 1118925336 then none else
  bif x.neg && !(bits x).blt 1120924074 then some zero else do
  let z ← mul64 ⟨false, 6497320848556798, -47⟩ x
  let shifted ← add64 z shift
  let whole ← sub64 shifted shift
  let k : Int := (bif whole.neg then -1 else 1) * ((whole.man * Float.pow whole.exp) / Float.pow (-whole.exp) : Nat)
  let r ← sub64 z whole
  let high ← (mul64 ⟨false, 7998914000135060, -72⟩ r).bind (add64 · ⟨false, 8655142144099571, -65⟩)
  let low ← (mul64 ⟨false, 6243314769351382, -58⟩ r).bind (add64 · ⟨false, 4503599627370496, -52⟩)
  let square ← mul64 r r
  let sum ← (mul64 high square).bind (add64 · low)
  let digits ← powers[(k % 32).toNat]?
  (mul64 sum ⟨false, digits, k / 32 - 52⟩).bind narrow

/-! ## tanh -/

def ln2High : Num := ⟨false, 11628928, -24⟩
def ln2Low : Num := ⟨false, 9959377, -40⟩
def invLn2 : Num := ⟨false, 12102203, -23⟩
def q1 : Num := ⟨true, 8947816, -28⟩
def q2 : Num := ⟨false, 13578256, -33⟩

/-- `e^x - 1` for the arguments that `tanh` gives it: from -0.6 to 20. -/
def expm1 (x : Num) : Option Num :=
  let h := bits x
  bif h.blt 0x33000000 && !(0x3eb17218).blt h then some x else do
  let (k, x, c) ← (bif (0x3eb17218).blt h then do
      let (k, high, low) ← bif h.blt 0x3F851592 then
          bif x.neg then (add x ln2High).map fun high => ((-1 : Int), high, ln2Low.negate)
          else (sub x ln2High).map fun high => ((1 : Int), high, ln2Low)
        else do
          let q ← (mul invLn2 x).bind (add · (bif x.neg then half.negate else half))
          let n : Nat := (q.man * Float.pow q.exp) / Float.pow (-q.exp)
          let k : Int := bif q.neg then -(n : Int) else n
          let t ← Float.round binary32 (decide (k < 0)) k.natAbs 1 0
          let high ← (mul t ln2High).bind (sub x ·)
          let low ← mul t ln2Low
          some (k, high, low)
      let y ← sub high low
      let c ← (sub high y).bind (sub · low)
      some (k, y, c)
    else some ((0 : Int), x, zero) : Option (Int × Num × Num))
  let hfx ← mul half x
  let hxs ← mul x hfx
  let r1 ← (mul hxs q2).bind fun a => (add q1 a).bind fun b => (mul hxs b).bind (add one ·)
  let t ← (mul r1 hfx).bind (sub ⟨false, 12582912, -22⟩ ·)
  let top ← sub r1 t
  let bottom ← (mul x t).bind (sub ⟨false, 12582912, -21⟩ ·)
  let e ← (div top bottom).bind (mul hxs ·)
  bif k == 0 then (mul x e).bind fun a => (sub a hxs).bind (sub x ·) else do
  let e ← (sub e c).bind fun a => (mul x a).bind fun b => (sub b c).bind (sub · hxs)
  bif k == -1 then (sub x e).bind fun a => (mul half a).bind (sub · half) else
  bif k == 1 then
    bif x.neg && (bits ⟨false, 8388608, -25⟩).blt (bits x) then
      (add x half).bind fun a => (sub e a).bind (mul two.negate ·)
    else (sub x e).bind fun a => (mul two a).bind (add one ·)
  else
    let twopk : Num := ⟨false, 8388608, k - 23⟩
    let uf : Num := ⟨false, 8388608, -k - 23⟩
    bif decide (k < 0 ∨ k > 56) then
      (sub x e).bind fun a => (add a one).bind fun y => (mul y twopk).bind (sub · one)
    else bif decide (k < 23) then
      (sub one uf).bind fun u => (sub x e).bind fun a => (add a u).bind (mul · twopk)
    else (add e uf).bind fun a => (sub x a).bind fun b => (add b one).bind (mul · twopk)

def tanh (x : Num) : Option Num := do
  let a : Num := { x with neg := false }
  let w := bits a
  let value ← bif (0x3f0c9f54).blt w then
      bif (0x41200000).blt w then some one
      else (mul two a).bind expm1 |>.bind fun t =>
        (add t two).bind fun d => (div two d).bind (sub one ·)
    else bif (0x3e82c578).blt w then
      (mul two a).bind expm1 |>.bind fun t => (add t two).bind (div t ·)
    else bif !w.blt 0x00800000 then
      (mul two.negate a).bind expm1 |>.bind fun t => (add t two).bind (div t.negate ·)
    else some a
  some (bif x.neg then value.negate else value)

/-! ## sin and cos -/

def quarter : Num := ⟨false, 7074237752028440, -52⟩

def kernelSin (x : Num) : Option Num := do
  let z ← mul64 x x
  let w ← mul64 z z
  let r ← (mul64 z ⟨false, 6418431544608423, -71⟩).bind (add64 ⟨true, 7319422646282100, -65⟩ ·)
  let s ← mul64 z x
  let inner ← (mul64 z ⟨false, 4803837326982066, -59⟩).bind (add64 ⟨true, 6004799494138999, -55⟩ ·)
  let first ← (mul64 s inner).bind (add64 x ·)
  let second ← (mul64 s w).bind (mul64 · r)
  (add64 first second).bind narrow

def kernelCos (x : Num) : Option Num := do
  let z ← mul64 x x
  let w ← mul64 z z
  let r ← (mul64 z ⟨false, 7198789868605545, -68⟩).bind (add64 ⟨true, 6404139434057255, -62⟩ ·)
  let a ← (mul64 z ⟨true, 9007199205219969, -54⟩).bind (add64 ⟨false, 4503599627370496, -52⟩ ·)
  let b ← (mul64 w ⟨false, 6004793256786498, -57⟩).bind (add64 a ·)
  let c ← (mul64 w z).bind (mul64 · r)
  (add64 b c).bind narrow

/-- Above this many bits `sin` and `cos` reduce their argument in a way that is not
defined here. -/
def reducible (x : Num) : Bool := (bits x).blt 0x4dc90fdb

/-- The quarter turns in `x`, modulo 4, and what is left. -/
def reduce (x : Num) : Option (Int × Num) := do
  let toInt : Num := ⟨false, 6755399441055744, 0⟩
  let product ← mul64 x ⟨false, 5734161139222659, -53⟩
  let tmp ← add64 product toInt
  let n ← sub64 tmp toInt
  let k : Int := (bif n.neg then -1 else 1) * ((n.man * Float.pow n.exp) / Float.pow (-n.exp) : Nat)
  let first ← (mul64 n ⟨false, 7074237680451584, -52⟩).bind (sub64 x ·)
  let y ← (mul64 n ⟨false, 4803441513357923, -78⟩).bind (sub64 first ·)
  some (k % 4, y)

/-- `k · π/2` in Float64. -/
def turns (k : Nat) : Option Num := (Float.round binary64 false k 1 0).bind (mul64 · quarter)

def sin (x : Num) : Option Num :=
  let ix := bits x
  bif !(0x3f490fda).blt ix then
    bif ix.blt 0x39800000 then some x else kernelSin x
  else bif !(0x407b53d1).blt ix then
    bif !(0x4016cbe3).blt ix then
      bif x.neg then (turns 1).bind (add64 x ·) |>.bind kernelCos |>.map Float.Num.negate
      else (turns 1).bind (sub64 x ·) |>.bind kernelCos
    else (turns 2).bind (fun p => bif x.neg then add64 x p else sub64 x p) |>.bind
      fun y => kernelSin y.negate
  else bif !(0x40e231d5).blt ix then
    bif !(0x40afeddf).blt ix then
      bif x.neg then (turns 3).bind (add64 x ·) |>.bind kernelCos
      else (turns 3).bind (sub64 x ·) |>.bind kernelCos |>.map Float.Num.negate
    else (turns 4).bind (fun p => bif x.neg then add64 x p else sub64 x p) |>.bind kernelSin
  else (reduce x).bind fun (n, y) =>
    bif n == 0 then kernelSin y else bif n == 1 then kernelCos y
    else bif n == 2 then kernelSin y.negate else (kernelCos y).map Float.Num.negate

def cos (x : Num) : Option Num :=
  let ix := bits x
  bif !(0x3f490fda).blt ix then
    bif ix.blt 0x39800000 then some one else kernelCos x
  else bif !(0x407b53d1).blt ix then
    bif (0x4016cbe3).blt ix then
      (turns 2).bind (fun p => bif x.neg then add64 x p else sub64 x p) |>.bind kernelCos
        |>.map Float.Num.negate
    else bif x.neg then (turns 1).bind (add64 x ·) |>.bind kernelSin
    else (turns 1).bind (sub64 · x) |>.bind kernelSin
  else bif !(0x40e231d5).blt ix then
    bif (0x40afeddf).blt ix then
      (turns 4).bind (fun p => bif x.neg then add64 x p else sub64 x p) |>.bind kernelCos
    else bif x.neg then (turns 3).bind (sub64 x.negate ·) |>.bind kernelSin
    else (turns 3).bind (sub64 x ·) |>.bind kernelSin
  else (reduce x).bind fun (n, y) =>
    bif n == 0 then kernelCos y else bif n == 1 then kernelSin y.negate
    else bif n == 2 then (kernelCos y).map Float.Num.negate else kernelSin y

/-! ## The operations -/

/-- `x / (1 + e^-x)`. An exponential that is too large leaves a zero of the sign of `x`. -/
def silu (x : Num) : Option Num := match exp x.negate with
  | none => some { zero with neg := x.neg }
  | some e => (add one e).bind (div x ·)

/-- `x/2 · (1 + tanh(c · (x + 0.044715 x³)))`. A cube that is too large has a `tanh` of
one, with the sign of `x`. -/
def geluNew (x : Num) : Option Num := do
  let inner := (mul ⟨false, 12003091, -28⟩ x).bind (mul · x) |>.bind (mul · x) |>.bind (add x ·)
    |>.bind (mul ⟨false, 13386282, -24⟩ ·)
  let t ← match inner with
    | some v => tanh v
    | none => some { one with neg := x.neg }
  let factor ← add one t
  (mul half x).bind (mul · factor)

/-- One row of `softmax`. -/
def softmax (row : List Num) : Option (List Num) := do
  let units := fun x : Num => Float.Num.units binary32 x
  let top ← match row with
    | [] => none
    | x :: rest => some (rest.foldl (fun m y => bif decide (units m < units y) then y else m) x)
  let raised ← row.mapM fun x => (sub x top).bind exp
  let total ← raised.foldlM add zero
  raised.mapM (div · total)

end Ebo.Math32
