/-
What Ebo does with tensors, floating point numbers and quantized weights. The
mathematics is in `Ebo/Tensor.lean` and `Ebo/Float.lean`. This file says when an
operation is an error and when these definitions do not know, which is `ask`.

It is about the dtypes `Int1` to `Int64`, `UInt1` to `UInt64`, `Float32` and
`Float64`. It asks about labelled axes, gradients, arithmetic on tensors
without cells in floating point operations, and functions it does not name.
-/
import Ebo.Math32
import Ebo.IntegerTensor

namespace Ebo.Dense
open Tensor
open Float (Num)

/-! ## Decimal numbers -/

def number (cs : List Char) : Option Nat :=
  bif cs.isEmpty || !cs.all Char.isDigit then none
  else some (cs.foldl (fun n c => 10 * n + (c.toNat - 48)) 0)

def exponent : List Char → Option Int
  | [] => some 0
  | '-' :: cs => (number cs).map fun n => -(n : Int)
  | '+' :: cs | cs => (number cs).map Int.ofNat

/-- Read `12.50` or `1e-3`. -/
def decimal (text : String) : Option (Int × Nat) := do
  guard (text.utf8ByteSize ≤ 5000)
  let cs := text.toList
  let isE (c : Char) : Bool := c == 'e' || c == 'E'
  let front := cs.takeWhile (!isE ·)
  let e ← exponent ((cs.dropWhile (!isE ·)).drop 1)
  let left := front.takeWhile (· != '.')
  let right := (front.dropWhile (· != '.')).drop 1
  let n ← number (left ++ right)
  let e := e - right.length
  -- An exponent that no number of Ebo reaches stays open.
  if e.natAbs > 5000 then none
  let (n, d) := (n * 10 ^ e.toNat, 10 ^ (-e).toNat)
  let g := Nat.gcd n d
  let top := n / g
  let bottom := d / g
  guard (exactPartFits top && exactPartFits bottom)
  return (Int.ofNat top, bottom)

def literal (text : String) : Reply := match decimal text with
  | some (n, d) => .value (.decimal n d)
  | none => .ask

/-! ## Making tensors -/

inductive Got where
  | cells (shape : Shape) (leaves : List Value)
  | ragged
  | open_

def join : List Got → Got
  | [] => .cells [0] []
  | [.cells s vs] => .cells (1 :: s) vs
  | .cells s vs :: rest => match join rest with
    | .cells (n :: t) ws => bif s == t then .cells ((n + 1) :: t) (vs ++ ws) else .ragged
    | .cells [] _ => .ragged
    | g => g
  | g :: _ => g

def isList : Value → Bool
  | .list _ => true
  | _ => false

/-- The shape of nested lists, and what they hold in order. All lists on one level need
the same length. -/
def collect : Nat → List Value → Got
  | 0, _ => .open_
  | d + 1, vs =>
    bif vs.isEmpty then .cells [0] []
    else bif vs.all isList then
      join (vs.map fun | .list xs => collect d xs | _ => .open_)
    else bif vs.any isList then .ragged
    else .cells [vs.length] vs

/-- A cell of a new tensor. Nothing means that this file cannot tell. -/
inductive Leaf where
  | whole (n : Int)
  | real (x : Num)
  | bad
  | open_

def fraction (t : Dtype) (n : Int) (d : Nat) : Leaf :=
  match t with
  | .float p =>
    -- Ebo refuses a whole number of 128 bits, also where the dtype could hold it.
    bif d == 1 && decide (n.natAbs ≥ 2 ^ 127) then .open_
    else match Float.ofFraction p.format n d with
      | some x => .real x
      | none => .bad
  | t => bif d == 1 && t.holds n then .whole n else .bad

def leaf (t : Dtype) : Value → Leaf
  | .negativeZero => match t with
    | .float p => match Float.ofFraction p.format 0 1 with
      | some zero => .real zero.negate
      | none => .open_
    | _ => .open_
  | .int n => fraction t n 1
  | .frac n d | .decimal n d => fraction t n d
  | .float _ x => match t with
    | .float p => match x.to p.format with
      | some x => .real x
      | none => .bad
    | _ => .bad
  | .tensor _ => .bad
  | v => bif v.inert then .bad else .open_

def leaves (t : Dtype) (vs : List Value) : Option (Option Cells) :=
  let ls := vs.map (leaf t)
  bif ls.any (fun | .bad => true | _ => false) then some none
  else match t with
    | .float p => (every (fun | .real x => some x | _ => none) ls).map (some <| .real p ·)
    | _ => (every (fun | .whole n => some n | _ => none) ls).map (some <| .whole ·)

/-- `Float32[…]` and `tensor("Float32", […])`. -/
def build (t : Dtype) (vs : List Value) : Reply :=
  match collect 64 vs with
  | .ragged => .fails "ragged tensor"
  | .open_ => .ask
  | .cells shape vs => match leaves t vs with
    | some (some cells) => .value (.tensor ⟨t, shape, cells⟩)
    | some none => .fails "a cell is outside the dtype"
    | none => .ask

/-- The dtype with the name of a type in the standard library. -/
def dtype (iri : String) : Option Dtype :=
  let home := "urn:ebo:std:types#".toList
  let cs := iri.toList
  bif cs.take home.length == home then named (cs.drop home.length) else none

/-! ## Reading tensors -/

def Cells.map (f : {α : Type} → List α → List α) : Cells → Cells
  | .whole l => .whole (f l)
  | .real p l => .real p (f l)

def Cells.values : Cells → List Value
  | .whole l => l.map .int
  | .real p l => l.map (.float p)

/-- A tensor without axes is a number. -/
def number! (t : Tensor) : Value := match t.shape, Cells.values t.cells with
  | [], [v] => v
  | _, _ => .tensor t

/-- `t[i, j, …]`: one key for each axis from the first on. -/
def pick : Tensor → List Value → Reply
  | t, [] => .value (number! t)
  | ⟨_, [], _⟩, _ => .fails "a number has no axis"
  | ⟨t, d :: ds, cells⟩, .int n :: keys =>
    bif decide (n < 0) || decide (n ≥ d) then .fails "out of bounds"
    else pick ⟨t, ds, Cells.map (fun l => (l.drop (n.toNat * size ds)).take (size ds)) cells⟩ keys
  | _, .frac .. :: _ | _, .str _ :: _ | _, .bool _ :: _ | _, .decimal .. :: _ | _, .float .. :: _ =>
    .fails "expected a whole number"
  | _, _ => .ask

/-- `v[k, …]` for a value that is not a list. -/
def select (v : Value) (keys : List Value) : Reply := match v with
  | .std iri => match dtype iri with
    | some t => build t keys
    | none => .ask
  | .tensor t => pick t keys
  | _ => .ask

/-- Entries allocated by `toList`, including each intermediate sublist. This
is the sum of the products of the nonempty prefixes of the shape. -/
def listEntries : Shape → Nat
  | [] => 0
  | d :: ds => d * (1 + listEntries ds)

/-- Nested lists of the cells. -/
def nested : Shape → List Value → Value
  | [], vs => vs.headD (.list [])
  | d :: ds, vs =>
    .list ((List.range d).map fun i => nested ds ((vs.drop (i * size ds)).take (size ds)))

/-! ## Arithmetic -/

def nonfinite : Reply := .fails "the result is not finite"

/-- The operations that give a number. -/
def step (p : Precision) : Op → Option (Num → Num → Option Num)
  | .add => some (Float.add p.format)
  | .sub => some (Float.sub p.format)
  | .mul => some (Float.mul p.format)
  | .div => some (Float.div p.format)
  | _ => none

def compare (op : Op) (x y : Num) : Reply :=
  order op (x.units Float.binary64) (y.units Float.binary64)

/-- An operator on two numbers of one precision. -/
def scalars (p : Precision) (op : Op) (x y : Num) : Reply := match step p op with
  | some f => bif (match op with | .div => y.man == 0 | _ => false) then .fails "division by zero"
    else match f x y with
      | some z => .value (.float p z)
      | none => nonfinite
  | none => compare op x y

/-- A number that meets a tensor or a floating point number takes its precision. -/
def meet (p : Precision) : Value → Option (Option Num)
  | .float _ x => some (x.to p.format)
  | .negativeZero => some ((Float.ofFraction p.format 0 1).map Num.negate)
  | .int n => some (Float.ofFraction p.format n 1)
  | .frac n d | .decimal n d => some (Float.ofFraction p.format n d)
  | _ => none

def filled (p : Precision) (op : Op) (a b : Shape) (xs ys : List Num) : Reply :=
  bif size a == 0 || size b == 0 then .ask
  else match step p op with
    | none => .ask
    | some f => match broadcast a b with
      | none => .fails "the shapes do not broadcast"
      | some _ => match elementwise f a b xs ys with
        | some (out, zs) => .value (.tensor ⟨.float p, out, .real p zs⟩)
        | none => nonfinite

def Op.arithmetic : Op → Bool
  | .add | .sub | .mul | .div => true
  | _ => false

/-- The output keeps the original dtype. Storage, shape and intermediate
bounds are checked independently of local evaluation limits. -/
abbrev makeWhole := IntegerTensor.made

theorem makeWhole_fits {t : Dtype} {s : Shape} {xs : List Int} {v : Value}
    (ok : makeWhole t s xs = .value v) :
    v = .tensor ⟨t, s, .whole xs⟩ ∧ ∀ x ∈ xs, t.holds x = true := by
  obtain ⟨_, _, _, fits, result⟩ := (IntegerTensor.made_iff t s xs v).mp ok
  exact ⟨result, fits⟩

/-- An operator where one side is a tensor or a floating point number. -/
def calculate (op : Op) : Value → Value → Reply
  | .float p x, .float q y => bif p == q then scalars p op x y
    else .fails "the precisions differ"
  | .tensor s, .tensor t => match op with
    | .eq => .value (.bool (s == t))
    | .ne => .value (.bool !(s == t))
    | .lt | .le | .gt | .ge => .fails "tensors have no order"
    | op => bif !Op.arithmetic op then .ask else match s.cells, t.cells with
      | .real p xs, .real q ys => bif p == q then filled p op s.shape t.shape xs ys
        else .fails "the precisions differ"
      | .whole xs, .whole ys =>
        if xs.length > 4096 then .ask else IntegerTensor.pair op s t xs ys
      | _, _ => .fails "only Float32 and Float64 tensors have arithmetic"
  | .float p x, .tensor t => scaled op t (.float p x) true
  | .float p x, v => match meet p v with
    | some (some y) => scalars p op x y
    | some none => nonfinite
    | none => .need "numbers" v.inert
  | v, .float p y => match v with
    | .tensor t => scaled op t (.float p y) false
    | v => match meet p v with
      | some (some x) => scalars p op x y
      | some none => nonfinite
      | none => .need "numbers" v.inert
  | .tensor t, v => scaled op t v false
  | v, .tensor t => scaled op t v true
  | _, _ => .ask
where
  /-- An operator on a tensor and a value that is not one. -/
  scaled (op : Op) (t : Tensor) (v : Value) (swapped : Bool) : Reply := match op with
    | .eq | .ne => match v with
      | .int _ | .str _ | .bool _ | .list _ | .record _ => same op false
      | _ => .ask
    | .lt | .le | .gt | .ge => .need "numbers" (match v with | .int _ => true | _ => false)
    | op => bif !Op.arithmetic op then .ask else match t.cells with
      | .whole xs => match v with
        | .decimal .. | .float .. => .fails "only Float32 and Float64 tensors have arithmetic"
        | .int n => if xs.length > 4096 then .ask else IntegerTensor.scaled op t xs n swapped
        | v => .need "a floating point tensor" v.inert
      | .real p xs => match meet p v with
        | some (some y) => bif swapped then filled p op [] t.shape [y] xs
          else filled p op t.shape [] xs [y]
        | some none => nonfinite
        | none => .need "numbers" v.inert

def Value.dense : Value → Bool
  | .tensor _ | .float .. => true
  | _ => false

/-- `a @ b`. -/
def times : Value → Value → Reply
  | .tensor s, .tensor t => match s.cells, t.cells with
    | .real p xs, .real q ys =>
      bif p != q then .fails "the precisions differ"
      else bif size s.shape == 0 || size t.shape == 0 then .ask
      else match product s.shape t.shape with
        | none => .fails "the shapes have no product"
        | some r => match matmul (floating p.format) s.shape t.shape xs ys with
          | some zs => .value (number! ⟨.float p, r.out, .real p zs⟩)
          | none => nonfinite
    | _, _ => .fails "only Float32 and Float64 tensors have products"
  | _, _ => .ask

/-- The first `rows` rows of `n` cells. -/
def split {α : Type} (n : Nat) : Nat → List α → List (List α)
  | 0, _ => []
  | rows + 1, xs => xs.take n :: split n rows (xs.drop n)

/-- `addmm(bias, x, w)` is `x @ w + bias` in Float32: each row of the product gets the
bias. Only Float32 matrices with a bias of the width of `w` are defined here. -/
def addmm (bias x w : Tensor) : Reply :=
  bif decide (bias.dtype = .float .float32 ∧ x.dtype = .float .float32 ∧
      w.dtype = .float .float32) then
    match x.shape, w.shape, bias.shape with
    | [m, k], [k', n], [n'] =>
      bif decide (k = k' ∧ n = n' ∧ 0 < m ∧ 0 < k ∧ 0 < n ∧ m * n ≤ 4096) then
        match x.cells, w.cells, bias.cells with
        | .real _ xs, .real _ ws, .real _ bs =>
          match (matmul (floating Float.binary32) x.shape w.shape xs ws).bind fun zs =>
              every (fun row => every (fun (z, b) => Float.add Float.binary32 z b) (row.zip bs))
                (split n m zs) with
          | some rows => .value (.tensor ⟨.float .float32, [m, n], .real .float32 rows.flatten⟩)
          | none => nonfinite
        | _, _, _ => .ask
      else .ask
    | _, _, _ => .ask
  else .ask

def negated : Value → Reply
  | .negativeZero => .value (.decimal 0 1)
  | .decimal n d => bif n == 0 then .value .negativeZero else .value (.decimal (-n) d)
  | .tensor ⟨t, s, .whole xs⟩ => makeWhole t s (xs.map fun x => -x)
  | .float p x => .value (.float p x.negate)
  | .tensor ⟨t, s, .real p xs⟩ => bif size s == 0 then .ask
    else .value (.tensor ⟨t, s, .real p (xs.map (·.negate))⟩)
  | _ => .ask

/-! ## Functions -/

def finite (p : Precision) : Option Num → Reply
  | some x => .value (.float p x)
  | none => nonfinite

/-- A sum of all cells. Ebo names the three ways to add. -/
def reduce (p : Precision) (xs : List Num) : String → Reply
  | "left" => finite p (sum (floating p.format) xs)
  | "pairwise" => finite p (pairwise (floating p.format) 64 xs)
  | "wide" => finite p ((sum (floating Float.binary64) xs).bind (Num.to p.format))
  | _ => .fails "a sum is left, pairwise or wide"

def mean (p : Precision) (xs : List Num) : Reply :=
  bif xs.isEmpty then .fails "mean of an empty tensor"
  else finite p <| ((sum (floating p.format) xs).bind
    (Float.div Float.binary64 · (ofWhole xs.length))).bind (Num.to p.format)

def quantize (p : Precision) (n k : Nat) (xs : List Num) (name : String) : Reply :=
  match (match name with | "Int8" => some (8, 127) | "Int4" => some (4, 7) | _ => none) with
  | none => .fails "weights are Int4 or Int8"
  | some (bits, max) =>
    let f := p.format
    let rows := (List.range n).map fun i => (xs.drop (i * k)).take k
    let made := every (fun row => (scale f max row).bind fun s =>
      (every (code f max s) row).bind fun cs =>
        (every (weight f s) cs).map fun _ => (s, cs)) rows
    match made with
    | none => nonfinite
    | some rs => .value (.weights
        ⟨⟨.int bits, [n, k], .whole (rs.flatMap (·.2))⟩, ⟨.float p, [n], .real p (rs.map (·.1))⟩⟩)

def dequantize (w : Weights) : Reply := match w.codes, w.scales.cells with
  | ⟨_, [n, k], .whole cs⟩, .real p ss =>
    match every (fun i => ss[i / k]?.bind fun s => cs[i]?.bind (weight p.format s))
        (List.range (n * k)) with
    | some xs => .value (.tensor ⟨.float p, [n, k], .real p xs⟩)
    | none => nonfinite
  | _, _ => .ask

def exchange (t : Tensor) (i j : Nat) : Reply :=
  bif size t.shape == 0 then .ask else match t.cells with
  | .whole _ => .ask
  | .real p xs => bif decide (i ≥ t.shape.length) || decide (j ≥ t.shape.length)
    then .fails "no such axis"
    else match Tensor.transpose i j t.shape xs with
      | some (out, ys) => .value (.tensor ⟨t.dtype, out, .real p ys⟩)
      | none => .ask

def extents : List Value → Option (Option Shape)
  | [] => some (some [])
  | .int n :: rest => bif decide (n < 0) then some none
    else (extents rest).map (·.map (n.toNat :: ·))
  | v :: rest => bif v.inert then some none else (extents rest).bind fun _ => none

/-- Ebo checks the nonzero stride product even when a zero axis makes
the number of elements zero. This is the bound for a 64-bit host. -/
def validStrides (s : Shape) : Bool := decide (size (s.map (max 1)) < 2 ^ 63)

/-- Trailing dimensions after the first empty axis cannot be inferred
from a nested list. Preserve the declared dimensions in that case. -/
def asShape (dt : Dtype) (shape : Shape) (v : Value) : Reply :=
  if !validStrides shape then .fails "tensor shape overflow" else
  match v with
  | .tensor x => if x.dtype = dt ∧ x.shape = shape then .value (.tensor x)
    else .fails "wrong type"
  | .list items => match build dt items with
    | .value (.tensor x) =>
      if x.shape = shape ∨ (x.shape.getLast? = some 0 ∧ shape.take x.shape.length = x.shape) then
        .value (.tensor { x with shape := shape })
      else .fails "wrong type"
    | r => r
  | _ => .ask

def construct (name : String) (dims : List Value) (data : Value) : Reply :=
  if dims.length > 1048576 then .fails "expected a bounded vector of indices"
  else match named name.toList, extents dims with
    | some dt, some (some s) => asShape dt s data
    | _, _ => .ask

def reshape (t : Tensor) (keys : List Value) : Reply :=
  if keys.length > 1048576 then .fails "expected a bounded vector of indices"
  else match extents keys with
    | some (some s) =>
      bif !validStrides s then .fails "tensor shape overflow"
      else bif size s == size t.shape then .value (.tensor { t with shape := s })
      else .fails "the number of cells changes"
    | some none => .fails "expected whole numbers"
    | none => .ask

def member (w : Weights) : String → Reply
  | "codes" => .value (.tensor w.codes)
  | "scales" => .value (.tensor w.scales)
  | _ => .ask

/-- The cells of a floating point tensor, converted to Float32. -/
def singles (v : Value) : Reply ⊕ (Tensor.Shape × List Num) := match v with
  | .tensor ⟨_, s, cells⟩ => bif size s == 0 then .inl .ask else match cells with
    | .whole _ => .inl (.fails "expected a floating point tensor")
    | .real _ xs => match every (Num.to Float.binary32) xs with
      | some ys => .inr (s, ys)
      | none => .inl .ask
  | v => .inl <| bif v.inert then .fails "expected a floating point tensor" else .ask

/-- Rows of `n` cells of `xs`, each followed by a row of `m` cells of `ys`. -/
def interleave {α : Type} (n m : Nat) : Nat → List α → List α → List α
  | 0, _, _ => []
  | rows + 1, xs, ys => xs.take n ++ ys.take m ++ interleave n m rows (xs.drop n) (ys.drop m)

/-- `concatLast`: two tensors joined along the last axis, as Float32. -/
def concatLast (a b : Value) : Reply := match singles a with
  | .inl r => r
  | .inr (s, xs) => match singles b with
    | .inl r => r
    | .inr (t, ys) => match s.reverse, t.reverse with
      | n :: front, m :: back => bif front != back then .fails "incompatible leading dimensions"
        else bif decide (size (front.reverse ++ [n + m]) > 536870912) then .ask
        else .value (.tensor ⟨.float .float32, front.reverse ++ [n + m],
          .real .float32 (interleave n m (size front.reverse) xs ys)⟩)
      | _, _ => .fails "expected a feature axis"

/-- Each of the first `blocks` blocks of `block` cells, `k` times in a row. -/
def repeatEach {α : Type} (block k : Nat) : Nat → List α → List α
  | 0, _ => []
  | blocks + 1, xs =>
    (List.replicate k (xs.take block)).flatten ++ repeatEach block k blocks (xs.drop block)

/-- `repeatAxis`: every entry along an axis, `count` times in a row. Above 65,536 cells
Lean does not compute it. -/
def repeatAxis (t : Tensor) (count axis : Int) : Reply :=
  bif decide (count < 0 ∨ axis < 0) then .fails "expected a nonnegative integer"
  else bif size t.shape == 0 then .ask
  else match t.shape[axis.toNat]? with
    | none => .fails "repeat axis outside rank"
    | some n => bif count == 0 then .fails "invalid or oversized axis repeat"
      else bif decide (size t.shape * count.toNat > 65536) then .ask
      else .value (.tensor ⟨t.dtype, t.shape.set axis.toNat (n * count.toNat),
        Cells.map (repeatEach (size (t.shape.drop (axis.toNat + 1))) count.toNat
          (size (t.shape.take (axis.toNat + 1)))) t.cells⟩)

/-- Part `i` of each row of cells, where a row has `k` parts of `width` cells. -/
def part {α : Type} (width k i : Nat) : Nat → List α → List α
  | 0, _ => []
  | rows + 1, xs => (xs.drop (i * width)).take width ++ part width k i rows (xs.drop (k * width))

/-- `chunk`: the last axis cut into `count` equal tensors. Above 4,096 Lean does not
compute them. -/
def chunk (t : Tensor) (count : Int) : Reply :=
  bif decide (count < 0) then .fails "expected a nonnegative integer"
  else bif size t.shape == 0 then .ask
  else match t.shape.reverse with
    | [] => .fails "chunk needs a feature axis"
    | n :: front =>
      let k := count.toNat
      bif decide (k = 0 ∨ k > 65536 ∨ n % k ≠ 0) then
        .fails "chunk needs an evenly divisible feature axis"
      else bif decide (k > 4096 ∨ size t.shape > 65536) then .ask
      else .value (.list ((List.range k).map fun i =>
        .tensor ⟨t.dtype, front.reverse ++ [n / k],
          Cells.map (part (n / k) k i (size front.reverse)) t.cells⟩))

def validIntegers (t : Dtype) (xs : List Int) : Bool :=
  match t with
  | .int w | .uint w => decide (1 ≤ w ∧ w ≤ 64) && xs.all t.holds
  | _ => false

/-- Positions to read are whole numbers starting at zero. -/
def positions : List Value → Reply ⊕ List Nat
  | [] => .inr []
  | .int (.ofNat n) :: rest => match positions rest with
    | .inl r => .inl r
    | .inr ns => .inr (n :: ns)
  | .int _ :: _ => .inl (.fails "expected a nonnegative integer")
  | _ => .inl .ask

/-- The blocks at `ids` of each of the first `rows` groups of `n` blocks. -/
def picked {α : Type} (block n : Nat) (ids : List Nat) : Nat → List α → List α
  | 0, _ => []
  | rows + 1, xs =>
    ids.flatMap (fun i => (xs.drop (i * block)).take block) ++
      picked block n ids rows (xs.drop (n * block))

/-- `gather` from a tensor: the entries at `indices` along an axis, in that order. Above
65,536 cells Lean does not compute it. -/
def gather (t : Tensor) (indices : List Value) (axis : Int) : Reply :=
  match positions indices with
  | .inl r => r
  | .inr ids => bif decide (axis < 0) then .fails "expected a nonnegative integer"
    else bif size t.shape == 0 || ids.isEmpty then .ask
    else match t.shape[axis.toNat]? with
      | none => .fails "gather axis out of bounds"
      | some n => bif ids.any (fun i => decide (i ≥ n)) then .fails "gather index out of bounds"
        else
          let rows := size (t.shape.take axis.toNat)
          let block := size (t.shape.drop (axis.toNat + 1))
          bif decide (rows * ids.length * block > 65536) then .ask
          else .value (.tensor ⟨t.dtype, t.shape.set axis.toNat ids.length,
            Cells.map (picked block n ids rows) t.cells⟩)

/-- `gather` from a list of plain values. -/
def choose (items indices : List Value) : Reply := match positions indices with
  | .inl r => r
  | .inr ids => bif ids.any (fun i => decide (i ≥ items.length)) then
      .fails "gather index out of bounds"
    else bif decide (ids.length > 4096) || !items.all Value.simple then .ask
    else .value (.list (ids.filterMap (items[·]?)))

/-- The sum of a row in Float32, from left to right, divided by its length. -/
def rowMean : List Num → Option Num
  | [] => none
  | x :: rest => (rest.foldlM (Float.add Float.binary32) x).bind
    (Float.div Float.binary32 · (ofWhole (rest.length + 1)))

/-- `meanLast` of a Float32 tensor: the mean of each row, on an axis of length one. Ebo
averages other dtypes in another way, which this file does not define. -/
def meanLast (t : Tensor) : Reply :=
  bif decide (t.dtype ≠ .float .float32) then .ask else match singles (.tensor t) with
  | .inl r => r
  | .inr (s, xs) => match s.reverse with
    | [] => .fails "expected a feature axis"
    | n :: front => match every rowMean (split n (size front.reverse) xs) with
      | some ys => .value (.tensor ⟨.float .float32, front.reverse ++ [1], .real .float32 ys⟩)
      | none => nonfinite

/-- A function of every cell of a Float32 tensor. Ebo computes other dtypes in another
way, which this file does not define. -/
def apply32 (f : Num → Option Num) (t : Tensor) : Reply :=
  bif decide (t.dtype = .float .float64) then .ask else match singles (.tensor t) with
  | .inl r => r
  | .inr (s, xs) => match every f xs with
    | some ys => .value (.tensor ⟨.float .float32, s, .real .float32 ys⟩)
    | none => nonfinite

/-- `rsqrt`: one over the rounded square root, rounded again. -/
def rsqrt (x : Num) : Option Num :=
  (Float.sqrt Float.binary32 x).bind (Float.div Float.binary32 (ofWhole 1) ·)

/-- Add from left to right in Float32. -/
def total32 : List Num → Option Num
  | [] => none
  | x :: rest => rest.foldlM (Float.add Float.binary32) x

/-- One row of a normalization: less the mean, divided by the root of the mean square plus
`eps`, times the weight, plus the bias. Without a bias nothing is subtracted or added. -/
def normalRow (eps : Num) (ws : List Num) (bs : Option (List Num)) (row : List Num) :
    Option (List Num) := do
  let f := Float.binary32
  let zero : Num := ⟨false, 0, f.low⟩
  let n := ofWhole row.length
  let mean ← match bs with
    | some _ => (total32 row).bind (Float.div f · n)
    | none => some zero
  let squares ← every (fun x => (Float.sub f x mean).bind fun d => Float.mul f d d) row
  let spread ← ((total32 squares).bind (Float.div f · n)).bind (Float.add f · eps)
  let scale ← rsqrt spread
  every (fun (x, w, b) => (((Float.sub f x mean).bind (Float.mul f · scale)).bind
    (Float.mul f · w)).bind (Float.add f · b))
    (row.zip (ws.zip (bs.getD (List.replicate row.length zero))))

/-- `layerNorm` and, without a bias, `rmsNorm`, of a Float32 tensor. -/
def normalize (x : Tensor) (w : Value) (b : Option Value) (e : Value) : Reply :=
  bif decide (x.dtype ≠ .float .float32) then .ask else match singles (.tensor x) with
  | .inl r => r
  | .inr (s, xs) => match s.reverse with
    | [] => .fails "expected a feature axis"
    | n :: front => match singles w with
      | .inl r => r
      | .inr (ww, ws) => match (match b with
          | none => .inr ([n], none)
          | some b => match singles b with
            | .inl r => .inl r
            | .inr (bw, bs) => .inr (bw, some bs) : Reply ⊕ (Tensor.Shape × Option (List Num))) with
        | .inl r => r
        | .inr (bw, bs) => match meet .float32 e with
          | some (some eps) =>
            bif ww != [n] || bw != [n] || eps.neg || eps.man == 0 then
              .fails "normalization requires matching feature vectors and positive epsilon"
            else bif decide (size s > 4096) then .ask
            else match every (normalRow eps ws bs) (split n (size front.reverse) xs) with
              | some rows => .value (.tensor ⟨.float .float32, s, .real .float32 rows.flatten⟩)
              | none => nonfinite
          | _ => .ask

/-- `int8Linear(x, w, scales)`: each row of `x` times each row of the Int8 matrix `w`, in
Float32, times the scale of that row. -/
def int8Linear (x w : Tensor) (scales : Value) : Reply :=
  bif decide (x.dtype ≠ .float .float32 ∨ w.dtype ≠ .int 8) then .ask
  else match singles (.tensor x) with
  | .inl r => r
  | .inr (s, xs) => match singles scales with
    | .inl r => r
    | .inr (ss, fs) => match w.shape, w.cells, s.reverse with
      | [out, k], .whole ws, width :: front =>
        bif width != k || ss != [out] || fs.any (fun f => f.neg || f.man == 0) then
          .fails "expected Int8[out,in] with positive row scales and matching input"
        else bif decide (size w.shape = 0 ∨ size front.reverse * out > 4096) then .ask
        else
          let columns := split k out (ws.map ofWhole)
          let dot := fun (row column : List Num) => (row.zip column).foldlM
            (fun acc (a, b) => (Float.mul Float.binary32 a b).bind (Float.add Float.binary32 acc))
            (⟨false, 0, Float.binary32.low⟩ : Num)
          match every (fun row => every (fun (column, scale) =>
              (dot row column).bind (Float.mul Float.binary32 · scale)) (columns.zip fs))
              (split k (size front.reverse) xs) with
          | some rows => .value (.tensor ⟨.float .float32, front.reverse ++ [out],
              .real .float32 rows.flatten⟩)
          | none => nonfinite
      | _, _, _ => .ask

/-- `sin` or `cos` of a Float32 tensor, while every cell is small enough. -/
def circular (f : Num → Option Num) (t : Tensor) : Reply :=
  match singles (.tensor t) with
  | .inr (_, xs) => bif xs.all Math32.reducible then apply32 f t else .ask
  | .inl r => bif decide (t.dtype = .float .float64) then .ask else r

/-- `softmax`: every row of a Float32 tensor. -/
def softmax (t : Tensor) : Reply :=
  bif decide (t.dtype = .float .float64) then .ask else match singles (.tensor t) with
  | .inl r => r
  | .inr (s, xs) => match s.reverse with
    | [] => .fails "expected a feature axis"
    | n :: front => match every Math32.softmax (split n (size front.reverse) xs) with
      | some rows => .value (.tensor ⟨.float .float32, s, .real .float32 rows.flatten⟩)
      | none => nonfinite

/-- The number of columns of a Float32 score tensor that `causalMask` accepts. -/
def square (t : Tensor) : Reply ⊕ Nat := match t.shape.reverse with
  | n :: m :: _ => bif n == m then .inr n else
      .inl (.fails "causal mask expects square score matrices")
  | _ => .inl (.fails "causal mask expects square score matrices")

def causalMask (t : Tensor) : Reply :=
  bif decide (t.dtype ≠ .float .float32) || size t.shape == 0 then .ask else match square t with
  | .inl r => r
  | .inr _ => .value (.masked t)

/-- One row of `softmax` after the mask: the first `kept` cells, and zero for the others. -/
def maskedRow (kept : Nat) (row : List Num) : Option (List Num) :=
  (Math32.softmax (row.take kept)).map (· ++ List.replicate (row.length - kept) Math32.zero)

def maskedRows (n : Nat) : Nat → List (List Num) → Option (List (List Num))
  | _, [] => some []
  | i, row :: rest => (maskedRow (i % n + 1) row).bind fun first =>
    (maskedRows n (i + 1) rest).map (first :: ·)

/-- `softmax(causalMask(t))`: a cell of minus infinity has no weight. -/
def maskedSoftmax (t : Tensor) : Reply := match singles (.tensor t) with
  | .inl r => r
  | .inr (s, xs) => match square t with
    | .inl r => r
    | .inr n => match maskedRows n 0 (split n (size s / n) xs) with
      | some rows => .value (.tensor ⟨.float .float32, s, .real .float32 rows.flatten⟩)
      | none => nonfinite

/-- `linear(x, w)` is `x @ transpose(w)` for a weight matrix `[out, in]`. Only Float32
matrices are defined here. -/
def linear (x w : Tensor) : Reply :=
  bif decide (x.dtype = .float .float32 ∧ w.dtype = .float .float32) then
    match x.shape, w.shape, x.cells, w.cells with
    | [m, k], [n, k'], .real _ xs, .real _ ws =>
      bif decide (k = k' ∧ 0 < m ∧ 0 < k ∧ 0 < n ∧ m * n ≤ 4096) then
        match (Tensor.transpose 0 1 [n, k] ws).bind fun (_, flipped) =>
            matmul (floating Float.binary32) [m, k] [k, n] xs flipped with
        | some zs => .value (.tensor ⟨.float .float32, [m, n], .real .float32 zs⟩)
        | none => nonfinite
      else .ask
    | _, _, _, _ => .ask
  else .ask

/-- `lora(x, w, a, b, scale)` is `linear(x, w) + ((x @ a) @ b) * scale`, with adapter
matrices `a` of `[in, rank]` and `b` of `[rank, out]`, in Float32. -/
def lora (x w a b : Tensor) (scale : Value) : Reply :=
  match linear x w with
  | .value (.tensor base) =>
    bif decide (a.dtype = .float .float32 ∧ b.dtype = .float .float32) then
      match x.shape, a.shape, b.shape with
      | [m, k], [k', r], [r', n] => match x.cells, a.cells, b.cells, base.cells, meet .float32 scale with
        | .real _ xs, .real _ as_, .real _ bs, .real _ ys, some (some c) =>
          bif decide (k = k' ∧ r = r' ∧ base.shape = [m, n] ∧ 0 < r ∧ r ≤ min n k) then
            match ((matmul (floating Float.binary32) [m, k] [k, r] xs as_).bind fun xa =>
                (matmul (floating Float.binary32) [m, r] [r, n] xa bs).bind
                  (every fun d => Float.mul Float.binary32 d c)).bind fun delta =>
                every (fun (y, d) => Float.add Float.binary32 y d) (ys.zip delta) with
            | some zs => .value (.tensor ⟨.float .float32, [m, n], .real .float32 zs⟩)
            | none => nonfinite
          else .ask
        | _, _, _, _, _ => .ask
      | _, _, _ => .ask
    else .ask
  | r => r

/-- `arange` takes unsigned machine indices, then casts each result to i64.
Ebo allows 16,777,216 numbers. Above 4,096 Lean does not compute them. -/
def arange (start stop step : Int) : Reply :=
  bif ![start, stop, step].all (Dtype.uint 64).holds then .fails "expected a nonnegative integer"
  else bif decide (step = 0 ∨ stop < start ∨ (stop - start + step - 1) / step > 16777216) then
    .fails "invalid or oversized range"
  else bif decide ((stop - start + step - 1) / step > 4096) then .ask
  else .value (.list ((List.range ((stop - start + step - 1) / step).toNat).map fun (i : Nat) =>
    let n := start + i * step
    .int (bif (Dtype.int 64).holds n then n else n - (2 ^ 64 : Nat))))

/-- The accumulator is checked at every step, including before cancellation. -/
def integerSum (xs : List Int) : Reply :=
  if xs.length > 4096 then .ask else
  match IntegerTensor.total 0 xs with
  | some n => .value (.int n)
  | none => .fails "the sum does not fit a whole number"

/-- Array::map computes on doubles before converting each output to the
array precision. A scalar input, including a Float32 value, uses Float64. -/
inductive ElementOp where
  | square | zeros | ones

def ElementOp.eval (op : ElementOp) (p : Precision) (x : Num) : Option Num :=
  match op with
  | .square => (Float.mul Float.binary64 x x).bind (Num.to p.format)
  | .zeros => Float.ofFraction p.format 0 1
  | .ones => Float.ofFraction p.format 1 1

def mappedArray (op : ElementOp) : Value → Reply
  | .tensor ⟨dtype, shape, .real p xs⟩ =>
    if dtype = .float p ∧ shape.length ≤ 64 ∧ shape.all (fun d => decide (d ≤ 65536)) = true ∧
        size shape = xs.length ∧ xs.length ≤ 65536 then
      match every (op.eval p) xs with
      | some ys =>
        match shape, ys with
        | [], [y] => .value (.float p y)
        | [], _ => .ask
        | _, _ => .value (.tensor ⟨dtype, shape, .real p ys⟩)
      | none => nonfinite
    else .ask
  | v =>
    match meet .float64 v with
    | some (some x) => finite .float64 (op.eval .float64 x)
    | some none => nonfinite
    | none => .ask

theorem mapped_ones_constant (p : Precision) (x y : Num) :
    ElementOp.ones.eval p x = ElementOp.ones.eval p y := rfl

/-- The source may have negative zeros. Preserve each diagonal bit and
use positive zero at all newly allocated positions. -/
def diagonal : Tensor → Reply
  | ⟨dtype, [n], .real p xs⟩ =>
    if dtype = .float p ∧ n = xs.length ∧ n ≤ 64 then
      match Float.ofFraction p.format 0 1 with
      | some zero =>
        let cells := xs.zipIdx.flatMap fun (x, i) =>
          (List.range n).map fun j => if i = j then x else zero
        .value (.tensor ⟨dtype, [n, n], .real p cells⟩)
      | none => .ask
    else .ask
  | _ => .ask

/-- The standard functions of tensors that this file defines. -/
def names : List String :=
  ["urn:ebo:std:nn#argmax", "urn:ebo:std:math#sum", "urn:ebo:std:math#mean", "urn:ebo:std:tensor#reduceSum",
    "urn:ebo:std:tensor#shapeOf", "urn:ebo:std:tensor#toList", "urn:ebo:std:tensor#reshape",
    "urn:ebo:std:tensor#transpose", "urn:ebo:std:tensor#matmul", "urn:ebo:std:tensor#tensor",
    "urn:ebo:std:nn#toFloat32", "urn:ebo:std:nn#quantize", "urn:ebo:std:nn#dequantize",
    "urn:ebo:std:nn#arange",
    "urn:ebo:std:nn#concatLast",
    "urn:ebo:std:nn#repeatAxis", "urn:ebo:std:nn#chunk",
    "urn:ebo:std:tensor#gather", "urn:ebo:std:nn#meanLast",
    "urn:ebo:std:math#diag", "urn:ebo:std:math#square", "urn:ebo:std:math#onesLike", "urn:ebo:std:math#zerosLike",
    "urn:ebo:std:math#sqrt", "urn:ebo:std:math#rsqrt", "urn:ebo:std:nn#addmm", "urn:ebo:std:nn#layerNorm",
    "urn:ebo:std:nn#rmsNorm", "urn:ebo:std:nn#int8Linear", "urn:ebo:std:nn#softmax",
    "urn:ebo:std:nn#silu", "urn:ebo:std:nn#geluNew", "urn:ebo:std:math#sin",
    "urn:ebo:std:math#cos", "urn:ebo:std:nn#causalMask", "urn:ebo:std:nn#linear",
    "urn:ebo:std:nn#lora", "urn:ebo:std:types#Float32", "urn:ebo:std:types#Float64"]

def cast (p : Precision) (v : Value) : Reply := match v, meet p v with
  | _, some x => finite p x
  | .tensor _, none => .fails "expected a number"
  | v, none => .need "a number" v.inert

def function (iri : String) (args : List Value) : Reply := match iri, args with
  | "urn:ebo:std:math#sum", [.tensor ⟨_, _, .whole xs⟩] => integerSum xs
  | "urn:ebo:std:nn#argmax", [.tensor ⟨_, s, .whole xs⟩] =>
    if xs.length > 4096 then .ask else IntegerTensor.argmax s xs
  | "urn:ebo:std:tensor#transpose", [.tensor ⟨t, s, .whole xs⟩] =>
    if size s > 4096 then .ask else IntegerTensor.transpose t s xs
  | "urn:ebo:std:math#sum", [.tensor ⟨_, _, .real p xs⟩] => reduce p xs "left"
  | "urn:ebo:std:math#mean", [.tensor ⟨_, _, .real p xs⟩] => mean p xs
  | "urn:ebo:std:math#mean", [.tensor _] => .fails "expected a Float32 or Float64 tensor"
  | "urn:ebo:std:tensor#reduceSum", [.tensor ⟨_, _, .real p xs⟩, .str policy] => reduce p xs policy
  | "urn:ebo:std:tensor#reduceSum", [.tensor ⟨_, _, .whole _⟩, .str _] =>
    .fails "expected a Float32 or Float64 tensor"
  | "urn:ebo:std:tensor#shapeOf", [.tensor t] => .value (.list (t.shape.map fun (n : Nat) => .int n))
  | "urn:ebo:std:tensor#toList", [.tensor t] =>
    bif decide (t.shape.length > 128 ∨ listEntries t.shape > 1048576) then
      .fails "tensor exceeds list materialization budget"
    else .value (nested t.shape (Cells.values t.cells))
  | "urn:ebo:std:tensor#reshape", [.tensor t, .list keys] => reshape t keys
  | "urn:ebo:std:tensor#transpose", [.tensor t] =>
    bif decide (t.shape.length < 2) then .fails "expected two axes or more"
    else exchange t (t.shape.length - 2) (t.shape.length - 1)
  | "urn:ebo:std:tensor#transpose", [.tensor t, .int (.ofNat i), .int (.ofNat j)] => exchange t i j
  | "urn:ebo:std:tensor#matmul", [a, b] => times a b
  | "urn:ebo:std:tensor#tensor", [.str name, .list dims, data] => construct name dims data
  | "urn:ebo:std:tensor#tensor", [.str name, .list vs] => match named name.toList with
    | some t => build t vs
    | none => .ask
  | "urn:ebo:std:nn#toFloat32", [.tensor ⟨_, s, cells⟩] => bif size s == 0 then .ask else
    match (match cells with
      | .whole ns => every (fun n =>
          Float.round Float.binary32 (decide (n < 0)) n.natAbs 1 0) ns
      | .real _ xs => every (Num.to Float.binary32) xs) with
    | some ys => .value (.tensor ⟨.float .float32, s, .real .float32 ys⟩)
    | none => nonfinite
  | "urn:ebo:std:nn#quantize", [.tensor ⟨_, s, cells⟩, .str name] => match s, cells with
    | [n, k], .real p xs => bif n * k == 0 then .fails "a weight matrix has cells"
      else quantize p n k xs name
    | _, _ => .fails "expected a Float32 or Float64 matrix"
  | "urn:ebo:std:nn#dequantize", [.weights w] => dequantize w
  | "urn:ebo:std:nn#concatLast", [a, b] => concatLast a b
  | "urn:ebo:std:nn#repeatAxis", [.tensor t, .int count, .int axis] => repeatAxis t count axis
  | "urn:ebo:std:nn#chunk", [.tensor t, .int count] => chunk t count
  | "urn:ebo:std:tensor#gather", [.tensor t, .list ids] => gather t ids 0
  | "urn:ebo:std:tensor#gather", [.tensor t, .list ids, .int axis] => gather t ids axis
  | "urn:ebo:std:tensor#gather", [.list items, .list ids] => choose items ids
  | "urn:ebo:std:nn#meanLast", [.tensor t] => meanLast t
  | "urn:ebo:std:math#square", [v] => mappedArray .square v
  | "urn:ebo:std:math#onesLike", [v] => mappedArray .ones v
  | "urn:ebo:std:math#zerosLike", [v] => mappedArray .zeros v
  | "urn:ebo:std:math#diag", [.tensor t] => diagonal t
  | "urn:ebo:std:math#sqrt", [.tensor t] => apply32 (Float.sqrt Float.binary32) t
  | "urn:ebo:std:math#rsqrt", [.tensor t] => apply32 rsqrt t
  | "urn:ebo:std:nn#addmm", [.tensor b, .tensor x, .tensor w] => addmm b x w
  | "urn:ebo:std:nn#layerNorm", [.tensor x, w, b, e] => normalize x w (some b) e
  | "urn:ebo:std:nn#rmsNorm", [.tensor x, w, e] => normalize x w none e
  | "urn:ebo:std:nn#int8Linear", [.tensor x, .tensor w, s] => int8Linear x w s
  | "urn:ebo:std:nn#softmax", [.tensor t] => softmax t
  | "urn:ebo:std:nn#silu", [.tensor t] => apply32 Math32.silu t
  | "urn:ebo:std:nn#geluNew", [.tensor t] => apply32 Math32.geluNew t
  | "urn:ebo:std:math#sin", [.tensor t] => circular Math32.sin t
  | "urn:ebo:std:math#cos", [.tensor t] => circular Math32.cos t
  | "urn:ebo:std:nn#causalMask", [.tensor t] => causalMask t
  | "urn:ebo:std:nn#softmax", [.masked t] => maskedSoftmax t
  | "urn:ebo:std:nn#linear", [.tensor x, .tensor w] => linear x w
  | "urn:ebo:std:nn#lora", [.tensor x, .tensor w, .tensor a, .tensor b, c] => lora x w a b c
  | "urn:ebo:std:nn#arange", [.int stop] => arange 0 stop 1
  | "urn:ebo:std:nn#arange", [.int start, .int stop, .int step] => arange start stop step
  | "urn:ebo:std:types#Float32", [v] => cast .float32 v
  | "urn:ebo:std:types#Float64", [v] => cast .float64 v
  | _, _ => .ask

end Ebo.Dense
