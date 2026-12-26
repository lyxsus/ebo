import Std

/-!
Two small, independent witnesses for the reactive execution profile.
The caller must pin the linked diamond program and authenticate the trace.
This checks a logical order, not the physical timing or the worker's authority.
-/

namespace Ebo.Reactive

/-- Completed tasks and their declared direct reads, in order of completion. -/
abbrev Witness := List (String × List String)

def leftFirst : Witness :=
  [("base", []), ("left", ["base"]), ("right", ["base"]), ("result", ["left", "right"])]

def rightFirst : Witness :=
  [("base", []), ("right", ["base"]), ("left", ["base"]), ("result", ["left", "right"])]

/-- The two linearizations of integration/parallel/diamond.ebo. Pin the reads too.
Checking only that the *declared* dependencies are ready would accept missing edges. -/
def check (w : Witness) : Bool :=
  decide (w = leftFirst ∨ w = rightFirst)

def ready (seen : List String) : Witness → Bool
  | [] => true
  | (name, reads) :: rest =>
    !seen.contains name && reads.all (fun dep => seen.contains dep) &&
      ready (name :: seen) rest

abbrev Output := Nat × Nat × Nat

structure State where
  base : Option Nat := none
  left : Option Nat := none
  right : Option Nat := none
  result : Option Output := none

/-- Execute the four bodies in the model, reading only prior bindings.
The arithmetic here is independent of the dependency lists in the witness. -/
def step (s : State) (task : String × List String) : State :=
  match task.1 with
  | "base" => { s with base := some (6 * 7) }
  | "left" => { s with left := s.base.map (fun x => x + 2) }
  | "right" => { s with right := s.base.map (fun x => x * x) }
  | "result" =>
    let answer := s.left.bind fun a => s.right.map fun b => (a, b, a + b)
    { s with result := answer }
  | _ => s

def replay (w : Witness) : Option Output :=
  (w.foldl step {}).result

theorem check_sound {w : Witness} (h : check w = true) :
    ready [] w = true ∧ replay w = some (44, 1764, 1808) := by
  unfold check at h
  rcases of_decide_eq_true h with rfl | rfl <;> decide

example : check leftFirst = true := by decide
example : check rightFirst = true := by decide

-- A plausible total cannot compensate for a missing dependency.
example :
    let w : Witness :=
      [("base", []), ("left", []), ("right", ["base"]), ("result", ["left", "right"])]
    ready [] w = true ∧ replay w = some (44, 1764, 1808) ∧ check w = false := by decide

example : check [("left", ["base"]), ("base", []), ("right", ["base"]),
    ("result", ["left", "right"])] = false := by decide
example : check (leftFirst ++ [("base", [])]) = false := by decide

/-- Scores and their certified error radii share one positive fixed-point scale.
A touching endpoint leaves a possible tie. -/
def wins (a b : Int) (da db : Nat) : Bool :=
  decide (b + (db : Int) < a - (da : Int))

/-- The caller must establish the error bounds. Only the relevant side of each
bound is needed. Repeat this check against every competitor for a unique winner. -/
theorem wins_sound {a b x y : Int} {da db : Nat} (h : wins a b da db = true)
    (hx : a - (da : Int) ≤ x) (hy : y ≤ b + (db : Int)) : y < x := by
  unfold wins at h
  have strict : b + (db : Int) < a - (da : Int) := of_decide_eq_true h
  omega

-- Units of 0.0001. The first pair overlaps, the second touches, the third separates.
example : wins 5010 4990 20 20 = false := by decide
example : wins 5010 4990 10 10 = false := by decide
example : wins 5010 4990 5 5 = true := by decide

end Ebo.Reactive
