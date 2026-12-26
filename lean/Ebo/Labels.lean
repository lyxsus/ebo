/-
Local RDF axes. The Rust counterparts are tensor/mod.rs (exact vectors),
program/labeled.rs (views and slots) and program/array.rs (products).

An explicit list supplies a logical order. Rows supply the distinct public
keys of a unary relation in RDF order. Every key here is an IRI in the
unscoped "rdf" space of snapshot "local". Other coordinates remain open.
-/
import Ebo.Dense

namespace Ebo.Labels

abbrev Axis := List String

def iri : Value → Option String
  | .iri s | .term (.iri s) => some s
  | _ => none

def axisKeys : Value → Option Axis
  | .axis ks => some ks
  | .list xs => xs.mapM iri
  | .rows r =>
    if r.columns.length = 1 then
      r.keys.mapM fun
        | [.iri s] => some s
        | _ => none
    else none
  | _ => none

/-- Refuse duplicate coordinates. The bound keeps the kernel computations
small. The host may support much larger axes. -/
def valid (ks : Axis) : Bool :=
  decide (ks.length ≤ 128) && ks.eraseDups.length == ks.length

def axis (v : Value) : Option Axis := do
  let ks ← axisKeys v
  guard (valid ks)
  return ks

def slot (key : String) : Axis → Option Nat
  | [] => none
  | x :: xs => if key = x then some 0 else (slot key xs).map Nat.succ

/-- An answer from the lookup is an actual position of the requested key. -/
theorem slot_sound (key : String) (xs : Axis) (i : Nat)
    (h : slot key xs = some i) : xs[i]? = some key := by
  induction xs generalizing i with
  | nil => simp [slot] at h
  | cons x xs ih =>
    by_cases e : key = x
    · simp [slot, e] at h
      subst i
      simp [e]
    · rw [slot, if_neg e] at h
      cases h' : slot key xs with
      | none => simp [h'] at h
      | some j =>
        have eq : j.succ = i := by simpa [h'] using h
        subst i
        simpa using ih j h'

/-- A route names the source position of every requested coordinate. -/
def route (source target : Axis) : Option (List Nat) := do
  guard (source.length = target.length ∧ valid source ∧ valid target)
  target.mapM fun s => slot s source

def insert (s : String) : Axis → Axis
  | [] => [s]
  | x :: xs => if s ≤ x then s :: x :: xs else x :: insert s xs

def canonical (ks : Axis) : Axis := ks.foldr insert []

/-! ## Exact keyed vectors -/

/-- Integer components only. These bounds keep every partial dot product
far below the runtime's exact-number limit. -/
def components : Value → Option (List Int)
  | .list xs => do
    guard (xs.length ≤ 128)
    xs.mapM fun
      | .int n => if n.natAbs ≤ 2 ^ 31 then some n else none
      | _ => none
  | _ => none

def keyed (keys values : Value) : Reply :=
  match keys with
  | .list _ | .axis _ => match axis keys, components values with
    | some ks, some ns => if ks.length = ns.length then .value (.keyed ks ns)
      else .fails "expected one value per key"
    | _, _ => .ask
  | _ => .ask

def align (source target : Axis) (ns : List Int) : Reply :=
  match route source target with
  | none => .fails "incompatible key axes"
  | some ids => match ids.mapM (fun i => ns[i]?) with
    | none => .ask
    | some out => .value (.keyed target out)

def dot (a b : List Int) : Reply :=
  if a.length = b.length then
    .value (.int ((a.zip b).foldl (fun total pair => total + pair.1 * pair.2) 0))
  else .fails "dot product length mismatch"

def keyedDot (a b : Axis) (xs ys : List Int) : Reply :=
  if a = b then dot xs ys else .fails "align the keys explicitly"

theorem keyedDot_requires_order (a b : Axis) (xs ys : List Int) (diff : a ≠ b) :
    keyedDot a b xs ys = .fails "align the keys explicitly" := by
  simp [keyedDot, diff]

/-! ## Local views

Keep cells in logical order and retain the physical keys for storageSlot.
The representation gathers when the view changes. The runtime can defer
the gather until positional data is needed. -/

def floating : Tensor.Dtype → Bool
  | .float _ => true
  | _ => false

def bounded (axes : List Axis) : Bool :=
  decide (1 ≤ axes.length ∧ axes.length ≤ 2) &&
  axes.all (fun ks => !ks.isEmpty && valid ks) &&
  decide (Tensor.size (axes.map List.length) ≤ 4096)

def wrap (t : Tensor) (axes : List Axis) : Reply :=
  if !floating t.dtype || !bounded axes then .ask
  else if t.shape = axes.map List.length then .value (.labeled ⟨t, axes, axes⟩)
  else .fails "tensor axis extent mismatch"

def gather (t : Tensor) (i : Nat) (source target : Axis) : Option Tensor := do
  let ids ← route source target
  if source = target then return t
  match Dense.gather t (ids.map fun n : Nat => .int (Int.ofNat n)) i with
  | .value (.tensor out) => some out
  | _ => none

def reorder (x : LabelTensor) (i : Nat) (ks : Axis) : Option LabelTensor := do
  let old ← x.axes[i]?
  let t ← gather x.data i old ks
  return { x with data := t, axes := x.axes.set i ks }

/-- Re-annotating a tensor can change logical order but never relabel it
with unrelated keys. Both axes must pass the route check. -/
def contract (dtype : Tensor.Dtype) (keys : List Value) (v : Value) : Reply :=
  match keys.mapM axis with
  | none => .ask
  | some axes =>
    if !floating dtype || !bounded axes then .ask
    else match v with
    | .list vs => match Dense.build dtype vs with
      | .value (.tensor t) => wrap t axes
      | _ => .ask
    | .tensor t => if dtype = t.dtype then wrap t axes else .ask
    | .labeled x =>
      if dtype ≠ x.data.dtype ∨ x.data.shape ≠ axes.map List.length then .ask
      else match axes.zipIdx.foldlM (fun y pair => reorder y pair.2 pair.1) x with
        | some y => .value (.labeled y)
        | none => .ask
    | _ => .ask

def indices : List Axis → List Value → Option (List Value)
  | _, [] => some []
  | [], _ :: _ => none
  | ks :: rest, k :: keys => do
    let s ← iri k
    let i ← slot s ks
    return .int i :: (← indices rest keys)

/-- A prefix lookup may itself leave a labelled row. -/
def select (v : Value) (keys : List Value) : Reply :=
  match v with
  | .labeled x => match indices x.axes keys with
    | none => .ask
    | some ids => match Dense.pick x.data ids with
      | .value (.tensor t) =>
        .value (.labeled ⟨t, x.axes.drop ids.length, x.physical.drop ids.length⟩)
      | r => r
  | _ => Dense.select v keys

def storageSlot (x : LabelTensor) (i : Nat) (key : Value) : Reply :=
  match x.physical[i]?, iri key with
  | some ks, some s => match slot s ks with
    | some n => .value (.int n)
    | none => .fails "missing axis key"
  | _, _ => .ask

/-- A new row takes the next physical slot. The logical first axis is
sorted again, even when the old rows already had a different view. -/
def appendRows (x : LabelTensor) (keys : Value) (rows : Tensor) : Reply :=
  match x.axes, x.physical, axis keys, x.data.cells, rows.cells with
  | old :: tail, stored :: rest, some ks, .real p xs, .real q ys =>
    let logical := old ++ ks
    let columns := tail.map List.length
    if !bounded (logical :: tail) || ks.isEmpty || p != q || x.data.dtype != rows.dtype ||
        rows.shape != (ks.length :: columns) then .ask
    else
      let t : Tensor := ⟨x.data.dtype, logical.length :: columns, .real p (xs ++ ys)⟩
      let target := canonical logical
      match gather t 0 logical target with
      | some y => .value (.labeled ⟨y, target :: tail, (stored ++ ks) :: rest⟩)
      | none => .ask
  | _, _, _, _, _ => .ask

/-- The contraction order is canonical on both sides. Only the outer axes
appear in the result. No batch broadcasting, mixed axes or implicit alignment
of unlabelled tensors is assumed. -/
def times (left right : Value) : Reply :=
  match left, right with
  | .labeled x, .labeled y => match x.axes, y.axes with
    | [rows, a], [b, cols] =>
      let target := canonical a
      if !bounded [rows, cols] || decide (rows.length * a.length * cols.length > 4096) then .ask
      else match gather x.data 1 a target, gather y.data 0 b target with
        | some l, some r => match Dense.times (.tensor l) (.tensor r) with
          | .value (.tensor t) => wrap t [rows, cols]
          | _ => .ask
        | _, _ => .ask
    | _, _ => .ask
  | _, _ => Dense.times left right

/-- An explicit fallback must be a key of the vocabulary even when
the observed category already has a position. The string "error" is a
policy, distinct from an IRI with the same spelling. -/
def categorical (item vocab policy : Value) : Reply :=
  match iri item, axis vocab with
  | some key, some ks =>
    let pick := slot key ks
    match policy with
    | .str "error" => match pick with
      | some i => .value (.int i)
      | none => .fails ("unknown category " ++ key)
    | _ => match iri policy with
      | none => .ask
      | some other => match slot other ks with
        | none => .fails "unknown fallback must be a vocabulary key"
        | some i => .value (.int (pick.getD i))
  | _, _ => .ask

theorem categorical_known (key other : String) (ks : Axis) (i j : Nat)
    (ok : axis (.axis ks) = some ks) (found : slot key ks = some i)
    (fallback : slot other ks = some j) :
    categorical (.iri key) (.axis ks) (.iri other) = .value (.int i) ∧ ks[i]? = some key := by
  exact ⟨by simp [categorical, iri, ok, found, fallback], slot_sound _ _ _ found⟩

def names : List String := ["urn:ebo:std:tensor#categorical(unknown)",
  "urn:ebo:std:tensor#keys", "urn:ebo:std:tensor#values",
  "urn:ebo:std:tensor#align", "urn:ebo:std:tensor#keyed", "urn:ebo:std:tensor#dot",
  "urn:ebo:std:tensor#storageSlot", "urn:ebo:std:tensor#appendRows",
  "urn:ebo:std:tensor#axesOf", "urn:ebo:std:tensor#withAxes",
  "urn:ebo:std:tensor#positional", "urn:ebo:std:tensor#reorder"]

def function (name : String) (args : List Value) : Reply := match name, args with
  | "urn:ebo:std:tensor#categorical(unknown)", [k, vs, policy] => categorical k vs policy
  | "urn:ebo:std:tensor#keyed", [ks, vs] => keyed ks vs
  | "urn:ebo:std:tensor#keys", [.keyed ks _] => .value (.axis ks)
  | "urn:ebo:std:tensor#values", [.axis ks] => .value (.list (ks.map Value.iri))
  | "urn:ebo:std:tensor#values", [.keyed _ xs] => .value (.list (xs.map Value.int))
  | "urn:ebo:std:tensor#align", [.keyed ks xs, .axis target] => align ks target xs
  | "urn:ebo:std:tensor#dot", [.keyed a xs, .keyed b ys] => keyedDot a b xs ys
  | "urn:ebo:std:tensor#dot", [a, b] => match components a, components b with
    | some xs, some ys => dot xs ys
    | _, _ => .ask
  | "urn:ebo:std:math#square", [.labeled x]
  | "urn:ebo:std:math#onesLike", [.labeled x]
  | "urn:ebo:std:math#zerosLike", [.labeled x] =>
    -- Array::read takes positional cells, then wrap allocates fresh
    -- physical storage in the current logical order.
    match Dense.function name [.tensor x.data] with
    | .value (.tensor t) => wrap t x.axes
    | other => other
  | "urn:ebo:std:math#diag", [.labeled x] => match x.axes with
    | [axis] => match Dense.diagonal x.data with
      | .value (.tensor t) => wrap t [axis, axis]
      | other => other
    | _ => .ask
  | "urn:ebo:std:tensor#storageSlot", [.labeled x, .int (.ofNat i), key] => storageSlot x i key
  | "urn:ebo:std:tensor#appendRows", [.labeled x, keys, .tensor t] => appendRows x keys t
  | "urn:ebo:std:tensor#positional", [.labeled x] => .value (.tensor x.data)
  | "urn:ebo:std:tensor#positional", [.tensor t] => .value (.tensor t)
  | "urn:ebo:std:tensor#axesOf", [.labeled x] => .value (.list (x.axes.map Value.axis))
  | "urn:ebo:std:tensor#withAxes", [.tensor t, .list keys] => contract t.dtype keys (.tensor t)
  | "urn:ebo:std:tensor#reorder", [.labeled x, .int (.ofNat i), keys] =>
    match (axis keys).bind (reorder x i) with
    | some y => .value (.labeled y)
    | none => .ask
  | "urn:ebo:std:tensor#matmul", [a, b] => times a b
  | "urn:ebo:std:tensor#shapeOf", [.labeled x]
  | "urn:ebo:std:tensor#toList", [.labeled x] => Dense.function name [.tensor x.data]
  | _, _ => Dense.function name args

end Ebo.Labels
