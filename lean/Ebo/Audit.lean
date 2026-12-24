import Ebo.Kernel
import Ebo.Polynomial
import Ebo.Program
import Ebo.Example.Identities

/-!
The build fails if a theorem below starts to depend on another axiom, which
includes the one that `sorry` adds. The three listed are Lean's standard ones.
-/

/-- info: 'Ebo.Kernel.check_sound' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs in #print axioms Ebo.Kernel.check_sound
/-- info: 'Ebo.Kernel.checkRule_sound' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs in #print axioms Ebo.Kernel.checkRule_sound
/-- info: 'Ebo.Kernel.check_derives' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs in #print axioms Ebo.Kernel.check_derives
/-- info: 'Ebo.Polynomial.check_sound' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs in #print axioms Ebo.Polynomial.check_sound
/-- info: 'Ebo.Program.answer_final' depends on axioms: [propext] -/
#guard_msgs in #print axioms Ebo.Program.answer_final
/-- info: 'Program.shifted_expanded' depends on axioms: [propext, Quot.sound] -/
#guard_msgs in #print axioms Program.shifted_expanded
