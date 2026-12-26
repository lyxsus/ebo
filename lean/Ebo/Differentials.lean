/-
Bounded derivative actions for closed pointwise expressions. Input occurrences
have distinct slots even when their values agree. Nodes are appended in
evaluation order. The reverse sweep visits a later operation first and
processes the left parent before the right parent of a binary operation.
-/
import Ebo.Dense

namespace Ebo.Differentials
open Tensor
open Float (Num)

private abbrev Cells64 := List Num
private def zero64 : Num := ⟨false, 0, -1074⟩
private def one64 : Num := ⟨false, 2 ^ 52, -52⟩

private structure Block where
  shape : Shape
  data : Cells64

private def read : Value → Option Block
  | .tensor ⟨.float .float64, shape, .real .float64 xs⟩ => do
    guard (shape.length ≤ 4 ∧ 0 < xs.length ∧ xs.length ≤ 32 ∧ size shape = xs.length)
    return ⟨shape, xs⟩
  | .float .float64 x => some ⟨[], [x]⟩
  | .float .float32 _ => none
  | v => do
    let .real x := Dense.leaf (.float .float64) v | none
    return ⟨[], [x]⟩

private def pack (shape : Shape) (xs : Cells64) : Option Value := do
  guard (size shape = xs.length)
  return Dense.number! ⟨.float .float64, shape, .real .float64 xs⟩

inductive Key where
  | field (name : String)
  | item (i : Nat)
  deriving DecidableEq, BEq

private abbrev Address := List Key
private abbrev Inputs := List (Address × Block)

/-- Keep the enclosing list or record intact at the interface. Reversed
addresses make repeated descent independent of the order of record fields. -/
private def collectLeaves : Nat → Nat → Address → Value → Option Inputs
  | 0, _, _, _ => none
  | fuel + 1, remaining, path, .record fields => do
    guard (0 < fields.length ∧ fields.length ≤ remaining ∧ (fields.map Prod.fst).Nodup)
    fields.foldlM (fun (acc : Inputs) (k, v) => do
      let part ← collectLeaves fuel (remaining - acc.length) (.field k :: path) v
      return acc ++ part) []
  | fuel + 1, remaining, path, .list xs => do
    guard (0 < xs.length ∧ xs.length ≤ remaining)
    xs.zipIdx.foldlM (fun (acc : Inputs) (v, i) => do
      let part ← collectLeaves fuel (remaining - acc.length) (.item i :: path) v
      return acc ++ part) []
  | _ + 1, remaining, path, v => do
    guard (0 < remaining)
    let block ← read v
    return [(path, block)]

/-- Bound the entire input or seed tree before flattening it. Every
admitted child contributes at least one leaf. -/
private def leaves (fuel : Nat) (path : Address) (v : Value) : Option Inputs :=
  collectLeaves fuel 16 path v

private def rebuild (leaf : Address → Option Value) : Nat → Address → Value → Option Value
  | 0, _, _ => none
  | fuel + 1, path, .record fields => do
    let fields ← fields.mapM fun (k, v) => do
      let w ← rebuild leaf fuel (.field k :: path) v
      return (k, w)
    return .record fields
  | fuel + 1, path, .list xs => do
    let parts ← xs.zipIdx.mapM fun (v, i) => rebuild leaf fuel (.item i :: path) v
    return .list parts
  | _ + 1, path, _ => leaf path

private def address (id : Nat) : Expr → Option Address
  | .name i => if i = id then some [] else none
  | .member e k | .step e k _ => (address id e).map (.field k :: ·)
  | .index e (.int (.ofNat i)) => (address id e).map (.item i :: ·)
  | _ => none

private def locate (xs : Inputs) (path : Address) : Option (Nat × Block) :=
  xs.zipIdx.findSome? fun ((key, x), i) => if key == path then some (i, x) else none

private def combine (op : Op) (xs ys : Cells64) : Option Cells64 := do
  guard (xs.length = ys.length)
  let f ← Dense.step .float64 op
  (xs.zip ys).mapM fun (x, y) => f x y

/-- The route lists source addresses in output order. Its transpose
starts at positive zero and rounds every addition in that order. -/
private def route (scatter : Bool) (width : Nat) (ids : List Nat) (xs : Cells64) :
    Option Cells64 := do
  guard (ids.all fun i => decide (i < width))
  if scatter then
    guard (xs.length = ids.length)
    return ← (ids.zip xs).foldlM (fun acc (i, x) => do
      let prev ← acc[i]?
      let next ← Float.add Float.binary64 prev x
      return acc.set i next) (List.replicate width zero64)
  guard (xs.length = width)
  ids.mapM fun i => xs[i]?

/-- The transpose of reduction repeats the incoming scalar at every
source. Pointwise edges have identical forward and reverse actions. -/
private inductive Action where
  | copy
  | negate
  | multiply (byCells : Cells64) (factor : Option Nat)
  | divide (denominators : Cells64)
  | routed (scatter : Bool) (width : Nat) (ids : List Nat)
  | reduce (width : Nat)
  | expand (width : Nat)

private def push (reverse : Bool) (xs : Cells64) : Action → Option Cells64
  | .copy => some xs
  | .negate => some (xs.map Num.negate)
  | .multiply ys _ => combine .mul xs ys
  | .divide ys => combine .div xs ys
  | .routed scatter width ids => route (reverse != scatter) width ids xs
  | .reduce n => transfer reverse n
  | .expand n => transfer (!reverse) n
where
  transfer (repeatScalar : Bool) (n : Nat) : Option Cells64 := do
    if repeatScalar then
      let [x] := xs | none
      return List.replicate n x
    guard (n = xs.length)
    let x ← Tensor.sum (floating Float.binary64) xs
    return [x]

private structure Point where
  primal : Block
  slot : Option Nat

private abbrev Edges := List (Nat × Action)
private abbrev Tape := List Edges

private def edge (p : Point) (a : Action) : Edges :=
  match p.slot with
  | none => []
  | some i => [(i, a)]

private def emit (inputs : Inputs) (tape : Tape) (out : Block) (parents : Edges) :
    Option (Point × Tape) := do
  guard (!parents.isEmpty && decide (tape.length < 64))
  return (⟨out, some (inputs.length + tape.length)⟩, tape ++ [parents])

private def expandScalar (xs : Inputs) (t : Tape) (x : Point) (shape : Shape) :
    Option (Point × Tape) := do
  if x.primal.shape = shape then return (x, t)
  guard x.primal.shape.isEmpty
  let [v] := x.primal.data | none
  let n := size shape
  guard (0 < n ∧ n ≤ 32)
  let out : Block := ⟨shape, List.replicate n v⟩
  if x.slot.isNone then return (⟨out, none⟩, t)
  emit xs t out (edge x (.expand n))

private def binary (inputs : Inputs) (tape : Tape) (op : Op) (x y : Point) :
    Option (Point × Tape) := do
  let shape := if x.primal.shape.isEmpty then y.primal.shape else x.primal.shape
  let (x, tx) ← expandScalar inputs tape x shape
  let (y, ty) ← expandScalar inputs tx y shape
  let xs := x.primal.data
  let ys := y.primal.data
  let z ← combine op xs ys
  let edges ← match op with
    | .add => some (edge x .copy ++ edge y .copy)
    | .sub => some (edge x .copy ++ edge y .negate)
    | .div => if y.slot.isNone then some (edge x (.divide ys)) else none
    | .mul => some (edge x (.multiply ys y.slot) ++ edge y (.multiply xs x.slot))
    | _ => none
  emit inputs ty ⟨shape, z⟩ edges

private def literal (tape : Tape) (v : Value) : Option (Point × Tape) := do
  let b ← read v
  return (⟨b, none⟩, tape)

private def positions (keys : List Expr) : Option (List Nat) := do
  guard (0 < keys.length ∧ keys.length ≤ 32)
  keys.mapM fun
    | .int (.ofNat i) => some i
    | _ => none

private def gather (inputs : Inputs) (tape : Tape) (x : Point)
    (keys : List Nat) (squeeze : Bool) : Option (Point × Tape) := do
  guard x.slot.isSome
  let n :: shape := x.primal.shape | none
  guard (!squeeze || keys.length == 1)
  guard (keys.all fun i => decide (i < n))
  let stride := size shape
  guard (0 < stride ∧ keys.length * stride ≤ 32)
  let output := if squeeze then shape else keys.length :: shape
  let ids := keys.flatMap fun i => (List.range stride).map fun j => i * stride + j
  let width := x.primal.data.length
  if output = x.primal.shape ∧ ids = List.range width then return (x, tape)
  let cells ← route false width ids x.primal.data
  emit inputs tape ⟨output, cells⟩ (edge x (.routed false width ids))

private def parameter (inputs : Inputs) (id : Nat) (e : Expr) : Option Point := do
  let path ← address id e
  let (i, x) ← locate inputs path
  return ⟨x, some i⟩

/-- Only paths from this parameter and literal numbers are admitted.
Calls must resolve to the linked standard declarations. -/
private def trace (inputs : Inputs) (id : Nat) :
    Nat → Tape → Expr → Option (Point × Tape)
  | 0, _, _ => none
  | fuel + 1, tape, .bin op a b => do
    let (x, u) ← trace inputs id fuel tape a
    let (y, v) ← trace inputs id fuel u b
    binary inputs v op x y
  | fuel + 1, tape, .index a (.int (.ofNat i)) => do
    -- A product-tree projection aliases its input slot. Indexing a
    -- tensor creates a route instead, with an additive reverse action.
    if let some p := parameter inputs id (.index a (.int (.ofNat i))) then return (p, tape)
    let (x, u) ← trace inputs id fuel tape a
    gather inputs u x [i] true
  | fuel + 1, tape, .index a (.list keys)
  | fuel + 1, tape, .call (.std "urn:ebo:std:tensor#gather") [a, .list keys] => do
    let (x, u) ← trace inputs id fuel tape a
    gather inputs u x (← positions keys) false
  | fuel + 1, tape, .neg a => do
    let (x, u) ← trace inputs id fuel tape a
    emit inputs u ⟨x.primal.shape, x.primal.data.map Num.negate⟩ (edge x .negate)
  | fuel + 1, tape, .call (.std name) [a] => do
    let (x, u) ← trace inputs id fuel tape a
    guard x.slot.isSome
    match name with
    | "urn:ebo:std:diff#stopGradient" => return (⟨x.primal, none⟩, u)
    | "urn:ebo:std:math#square" => binary inputs u .mul x x
    | "urn:ebo:std:math#sum" | "urn:ebo:std:math#mean" =>
      let xs := x.primal.data
      let s ← Tensor.sum (floating Float.binary64) xs
      let (sum, v) ← emit inputs u ⟨[], [s]⟩ (edge x (.reduce xs.length))
      if name = "urn:ebo:std:math#sum" then return (sum, v)
      let (n, _) ← literal v (.int xs.length)
      binary inputs v .div sum n
    | _ => none
  | _ + 1, tape, .int n => literal tape (.int n)
  | _ + 1, tape, .decimal s => do
    let .value v := Dense.literal s | none
    literal tape v
  | _ + 1, tape, e => do
    let x ← parameter inputs id e
    return (x, tape)

private abbrev Directions := List (Nat × Cells64)

/-- Absence and an explicit all-zero direction are different here. An
absent contribution must not change the sign of an arriving zero. -/
private def addAt (ds : Directions) (i : Nat) (xs : Cells64) : Option Directions := do
  match ds.lookup i with
  | none => return (i, xs) :: ds
  | some old =>
    let new ← combine .add old xs
    return (i, new) :: ds

private inductive Sweep where
  | backward
  | forward (roots : List Nat)

/-- Each recorded edge points to an earlier slot. Follow the requested
outputs backwards, then keep the original slot numbers and execution
order. Even a finite primal in a stopped branch may have a tangent that
overflows. The primal has already been evaluated by the trace. -/
private def activeNodes (n : Nat) (tape : Tape) (roots : List Nat) : List (Edges × Nat) :=
  if roots.isEmpty then [] else
    let nodes := tape.zipIdx
    let needed := nodes.reverse.foldl (fun seen (parents, j) =>
      if seen.contains (n + j) then
        parents.foldl (fun ids (i, _) => if ids.contains i then ids else i :: ids) seen
      else seen) roots
    nodes.filter fun (_, j) => needed.contains (n + j)

private def sweep (mode : Sweep) (n : Nat) (tape : Tape) (seeds : Directions) :
    Option Directions :=
  let (reverse, order) := match mode with
    | .backward => (true, tape.zipIdx.reverse)
    | .forward roots => (false, activeNodes n tape roots)
  order.foldlM (fun ds (parents, j) =>
    parents.foldlM (fun acc (parent, action) => do
      let (src, dest) := if reverse then (n + j, parent) else (parent, n + j)
      let some xs := acc.lookup src | return acc
      addAt acc dest (← push reverse xs action)) ds) seeds

private theorem disconnected_forward (n : Nat) (tape : Tape) (seeds : Directions) :
    sweep (.forward []) n tape seeds = some seeds := by
  rfl

private def pull (xs : Inputs) (tape : Tape) (out : Point) (seed : Cells64) :
    Option Directions := do
  guard (out.primal.data.length = seed.length)
  match out.slot with
  | some i => sweep .backward xs.length tape [(i, seed)]
  | none => return []

private def atInput (ds : Directions) (i : Nat) (b : Block) : Cells64 :=
  (ds.lookup i).getD (List.replicate b.data.length zero64)

/-- An absent output slot, including a stopped output, disconnects
all inputs even if the primal is nonzero. -/
private theorem stopped_pull (xs : Inputs) (tape : Tape) (out : Block) (seed : Cells64)
    (width : out.data.length = seed.length) :
    pull xs tape ⟨out, none⟩ seed = some [] := by
  simp [pull, width] <;> rfl

private theorem first_contribution (i : Nat) (xs : Cells64) :
    addAt [] i xs = some [(i, xs)] := rfl

private def restore (x : Value) (xs : Inputs) (outer : Shape) (rows : List Directions) :
    Option Value :=
  rebuild (fun path => do
    let (i, b) ← locate xs path
    pack (outer ++ b.shape) (rows.flatMap fun row => atInput row i b)) 6 [] x

private def seedInputs (xs : Inputs) (seed : Value) : Option Directions := do
  let dirs ← leaves 6 [] seed
  guard (xs.length = dirs.length)
  xs.zipIdx.mapM fun ((path, x), i) => do
    let (_, s) ← locate dirs path
    guard (x.shape = s.shape)
    return (i, s.data)

private def forward (xs : Inputs) (tape : Tape) (out : Point) (seed : Value) :
    Option Value := do
  let seeds ← seedInputs xs seed
  let ds ← sweep (.forward out.slot.toList) xs.length tape seeds
  let data := out.slot.bind fun i => ds.lookup i
  pack out.primal.shape (data.getD (List.replicate out.primal.data.length zero64))

/-! ### Differentiating a scalar pullback

Append the pullback operations in the order used by reverse mode, then
differentiate the enlarged tape. In particular a multiplier stores both
its primal cells and its original slot. Treating it as a constant would
lose the second derivative of a square. -/

private abbrev Adjoints := List (Nat × Point)

private def recordAction (xs : Inputs) (tape : Tape) (data : Cells64) (parents : Edges) :
    Option (Point × Tape) :=
  -- Adjoint cells stay flat until the original input tree is rebuilt.
  let b : Block := ⟨[data.length], data⟩
  if parents.isEmpty then some (⟨b, none⟩, tape) else emit xs tape b parents

private def backEdge (xs : Inputs) (tape : Tape) (g : Point) (a : Action) :
    Option (Point × Tape) := do
  let data ← push true g.primal.data a
  match a with
  | .copy => return (g, tape)
  | .negate => recordAction xs tape data (edge g .negate)
  | .reduce n => recordAction xs tape data (edge g (.expand n))
  | .expand n => recordAction xs tape data (edge g (.reduce n))
  | .divide ys => recordAction xs tape data (edge g (.divide ys))
  | .routed scatter width ids =>
    recordAction xs tape data (edge g (.routed (!scatter) width ids))
  | .multiply byCells factor =>
    let left := edge g (.multiply byCells factor)
    let right : Edges := match factor with
      | none => []
      | some i => [(i, .multiply g.primal.data g.slot)]
    recordAction xs tape data (left ++ right)

private def storeAdjoint (xs : Inputs) (tape : Tape) (old : Adjoints) (i : Nat) (g : Point) :
    Option (Tape × Adjoints) := do
  let some prev := old.lookup i | return (tape, (i, g) :: old)
  let sum ← combine .add prev.primal.data g.primal.data
  let (next, more) ← recordAction xs tape sum (edge prev .copy ++ edge g .copy)
  return (more, (i, next) :: old)

private def gradientTape (xs : Inputs) (tape : Tape) (out : Point) :
    Option (Tape × Adjoints) := do
  guard out.primal.shape.isEmpty
  let some root := out.slot | return (tape, [])
  let seed : Point := ⟨⟨[], [one64]⟩, none⟩
  let initial : Adjoints := [(root, seed)]
  -- Only the original nodes participate in this pass. Newly appended
  -- nodes belong to the derivative for the next pass.
  tape.zipIdx.reverse.foldlM (fun (t, d) (parents, j) => do
    let some g := d.lookup (xs.length + j) | return (t, d)
    parents.foldlM (fun (u, done) (i, action) => do
      let (z, v) ← backEdge xs u g action
      storeAdjoint xs v done i z) (t, d)) (tape, initial)

private def hessianProduct (x : Value) (xs : Inputs) (tape : Tape) (out : Point)
    (seed : Value) : Option Value := do
  let seeds ← seedInputs xs seed
  let (more, gradients) ← gradientTape xs tape out
  let roots := (List.range xs.length).filterMap fun i => (gradients.lookup i).bind Point.slot
  let forwardResult ← sweep (.forward roots) xs.length more seeds
  rebuild (fun path => do
    let (i, b) ← locate xs path
    let cells : Option Cells64 := do
      let g ← gradients.lookup i
      let j ← g.slot
      forwardResult.lookup j
    pack b.shape (cells.getD (List.replicate b.data.length zero64))) 6 [] x

private def hessian (x : Value) (xs : Inputs) (tape : Tape) (out : Point)
    (count : Nat) : Option Value := do
  guard (count * count ≤ 256)
  let (more, gradients) ← gradientTape xs tape out
  rebuild (fun path => do
    let (i, b) ← locate xs path
    let slot := (gradients.lookup i).bind Point.slot
    let n := b.data.length
    let rows ← (List.range n).mapM fun k => do
      let some root := slot | return []
      let basis := (List.range n).map fun j => if j = k then one64 else zero64
      sweep .backward xs.length more [(root, basis)]
    restore x xs b.shape rows) 6 [] x

private def differentiate (op : String) (fn x : Value) (seed : Option Value) :
    Option Value := do
  let .function [id] body _ := fn | none
  let inputs ← leaves 6 [] x
  let count := (inputs.map fun pair => pair.2.data.length).sum
  guard (0 < count ∧ count ≤ 64 ∧ inputs.length ≤ 16)
  let (out, tape) ← trace inputs id 16 [] body
  match op, seed with
  | "jvp", some s => forward inputs tape out s
  | "hvp", some s => hessianProduct x inputs tape out s
  | "hessian", none => hessian x inputs tape out count
  | "vjp", some s =>
    let b ← read s
    guard (b.shape = out.primal.shape)
    let row ← pull inputs tape out b.data
    restore x inputs [] [row]
  | "jacobian", none =>
    let m := out.primal.data.length
    guard (m * count ≤ 256)
    let rows ← (List.range m).mapM fun i =>
      pull inputs tape out ((List.range m).map fun j => if i = j then one64 else zero64)
    restore x inputs out.primal.shape rows
  | "gradient", none | "valueAndGrad", none =>
    guard out.primal.shape.isEmpty
    let row ← pull inputs tape out [one64]
    let grad ← restore x inputs [] [row]
    if op = "gradient" then return grad
    let primal ← pack [] out.primal.data
    return .list [primal, grad]
  | _, _ => none

def run (op : String) (fn : Value) : List Value → Reply
  | [x] => ((differentiate op fn x none).map Reply.value).getD .ask
  | [x, seed] => ((differentiate op fn x (some seed)).map Reply.value).getD .ask
  | _ => .ask

def arity (iri : String) (n : Nat) : Bool := match iri with
  | "urn:ebo:std:diff#stopGradient" => n == 1
  | "urn:ebo:std:diff#gradient" | "urn:ebo:std:diff#jacobian" | "urn:ebo:std:diff#hessian" =>
    n == 1 || n == 2
  | "urn:ebo:std:diff#jvp" | "urn:ebo:std:diff#vjp" | "urn:ebo:std:diff#hvp" => n == 3
  | "urn:ebo:std:diff#valueAndGrad" => n == 2
  | _ => true

def names := ["urn:ebo:std:diff#gradient", "urn:ebo:std:diff#jacobian",
  "urn:ebo:std:diff#hessian", "urn:ebo:std:diff#hvp", "urn:ebo:std:diff#jvp", "urn:ebo:std:diff#vjp",
  "urn:ebo:std:diff#valueAndGrad", "urn:ebo:std:diff#stopGradient"]

/-- The dense stop goes through the array interface. In particular a
rank-zero array returns the scalar cell, preserving its precision and sign.
The size limits here bound the model, independently of host memory. -/
private def stoppedArray (t : Tensor) : Reply :=
  match t.cells with
  | .real p xs =>
    if t.dtype = .float p ∧ t.shape.length ≤ 64 ∧
        t.shape.all (fun d => decide (d ≤ 65536)) = true ∧
        Dense.validStrides t.shape = true ∧ size t.shape = xs.length ∧ xs.length ≤ 65536 then
      .value (Dense.number! t)
    else .ask
  | _ => .ask

private theorem stopped_scalar (p : Precision) (x : Num) :
    stoppedArray ⟨.float p, [], .real p [x]⟩ = .value (.float p x) := by
  cases p <;> rfl

def function (iri : String) (args : List Value) : Reply := match iri, args with
  | "urn:ebo:std:diff#stopGradient", [v] => match v with
    | .float .. | .int _ | .frac .. | .decimal .. | .negativeZero => .value v
    | .tensor t => stoppedArray t
    | _ => .ask
  | "urn:ebo:std:diff#gradient", [f@(.function [_] _ _)] => .value (.derivative "gradient" f)
  | "urn:ebo:std:diff#jacobian", [f@(.function [_] _ _)] => .value (.derivative "jacobian" f)
  | "urn:ebo:std:diff#hessian", [f@(.function [_] _ _)] => .value (.derivative "hessian" f)
  | "urn:ebo:std:diff#gradient", [f, x] => run "gradient" f [x]
  | "urn:ebo:std:diff#hessian", [f, x] => run "hessian" f [x]
  | "urn:ebo:std:diff#hvp", [f, x, v] => run "hvp" f [x, v]
  | "urn:ebo:std:diff#jacobian", [f, x] => run "jacobian" f [x]
  | "urn:ebo:std:diff#valueAndGrad", [f, x] => run "valueAndGrad" f [x]
  | "urn:ebo:std:diff#jvp", [f, x, v] => run "jvp" f [x, v]
  | "urn:ebo:std:diff#vjp", [f, x, v] => run "vjp" f [x, v]
  | _, _ => .ask

end Ebo.Differentials
