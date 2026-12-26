import Ebo.Kernel
import Ebo.Polynomial
import Ebo.Match
import Ebo.RuleIr
import Ebo.Translation
import Ebo.Backend
import Ebo.Reactive
import Ebo.Answers
import Ebo.Example.Identities

/-!
The build fails if a theorem of this library, or of the example, depends on an axiom
other than the three standard ones of Lean. `sorry` and `native_decide`
add axioms, so neither can be anywhere in a proof.
-/

open Lean Elab Command

run_cmd do
  let env ← getEnv
  let mut theorems := 0
  for (name, info) in env.constants.map₁.toList do
    let some at_ := env.getModuleIdxFor? name | continue
    unless (`Ebo).isPrefixOf env.header.moduleNames[at_.toNat]! do continue
    -- Only theorems count. The commands of Answers.lean are programs, not proofs.
    unless info matches .thmInfo _ do continue
    theorems := theorems + 1
    let axioms ← liftCoreM <| collectAxioms name
    for used in axioms do
      unless Ebo.standardAxioms.contains used do
        throwError "{name} depends on the axiom {used}"
  unless 300 < theorems do throwError "found only {theorems} theorems"

/-- info: 'Ebo.Kernel.check_sound' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs in #print axioms Ebo.Kernel.check_sound
/-- info: 'Ebo.Polynomial.check_sound' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs in #print axioms Ebo.Polynomial.check_sound
/-- info: 'Ebo.Rdf.Plan.mem_rows' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs in #print axioms Ebo.Rdf.Plan.mem_rows
/-- info: 'Ebo.RuleIr.mem_round' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs in #print axioms Ebo.RuleIr.mem_round
/-- info: 'Ebo.Program.answer_final' depends on axioms: [propext] -/
#guard_msgs in #print axioms Ebo.Program.answer_final
/-- info: 'Ebo.Syntax.Certified.of_graph' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs in #print axioms Ebo.Syntax.Certified.of_graph
/-- info: 'Program.translated' does not depend on any axioms -/
#guard_msgs in #print axioms Program.translated
