/-
Properties of integration/reflection/open.ebo for all inputs. Open.lean is what
`ebo proof lean` writes for that program, and lean/programs.py keeps it so.
-/
import Ebo.Example.Open

namespace Program
open Ebo

/-- `shifted(x) = (x + 1)²` and `expanded(t) = t² + 2t + 1` always agree. -/
theorem shifted_expanded (h : Host) (x : Int) :
    program.call h 10 Names.shifted [.int x] = program.call h 10 Names.expanded [.int x] := by
  show Outcome.ok (.int ((x + 1) * (x + 1))) = .ok (.int (x * x + 2 * x + 1))
  congr 2
  simp only [Int.add_mul, Int.mul_add]
  omega

/-- `factored(a, b, c)` and `distributed(a, b, c)` always agree. -/
theorem factored_distributed (h : Host) (a b c : Int) :
    program.call h 10 Names.factored [.int a, .int b, .int c]
      = program.call h 10 Names.distributed [.int a, .int b, .int c] := by
  show Outcome.ok (.int (a * (b + c))) = .ok (.int (a * b + a * c))
  rw [Int.mul_add]

/-- `coincidence(x) = 3x + 1` agrees with `shifted` at 0 and 1, but not at 2. -/
theorem shifted_not_coincidence :
    ¬ ∀ (h : Host) (x : Int),
      program.call h 10 Names.shifted [.int x] = program.call h 10 Names.coincidence [.int x] := by
  intro all
  have two : Outcome.ok (.int 9) = .ok (.int 7) := all .unknown 2
  injection two with two
  injection two with two
  exact absurd two (by decide)

end Program
