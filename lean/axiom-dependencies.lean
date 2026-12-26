/-!
Diagnostic only: trace unexpected axiom dependencies after an audit failure.
This does not confer authority on an axiom or modify any guarded expectation.
-/
import Ebo.Example.Identities
import Ebo.Translation

open Lean Elab Command

/-- Follow the same kernel-constant dependencies as Lean's collectAxioms. -/
private def axiomDependencies (env : Environment) (name : Name) : List Name :=
  let constants (e : Expr) := e.getUsedConstants.toList
  match env.checked.get.find? name with
  | some (.defnInfo value) => constants value.type ++ constants value.value
  | some (.thmInfo value) => constants value.type ++ constants value.value
  | some (.opaqueInfo value) => constants value.type ++ constants value.value
  | some (.ctorInfo value) => constants value.type
  | some (.recInfo value) => constants value.type
  | some (.inductInfo value) => constants value.type ++ value.ctors
  | _ => []

/-- Breadth-first search returns a shortest explicit dependency chain.
Each declaration is visited at most once. -/
private partial def shortestAxiomPath (env : Environment) (targetAxiom : Name)
    (front back : List (Name × List Name)) (seen : NameSet) : Option (List Name) :=
  match front, back with
  | [], [] => none
  | [], back => shortestAxiomPath env targetAxiom back.reverse [] seen
  | (name, parents) :: rest, back =>
    if name == targetAxiom then some (name :: parents).reverse
    else
      let (pending, seen) := (axiomDependencies env name).foldl
        (fun (state : List (Name × List Name) × NameSet) (child : Name) =>
          let (pending, visited) := state
          if visited.contains child then (pending, visited)
          else ((child, name :: parents) :: pending, visited.insert child))
        (back, seen)
      shortestAxiomPath env targetAxiom rest pending seen

run_cmd do
  let env ← getEnv
  for (root, targetAxiom) in [
      (``Ebo.Program.answer_final, ``Quot.sound),
      (``Program.translated, ``propext),
      (``Program.translated, ``Quot.sound)] do
    let seen : NameSet := ({} : NameSet).insert root
    match shortestAxiomPath env targetAxiom [(root, [])] [] seen with
    | some path => logInfo m!"Axiom dependency: {" → ".intercalate (path.map toString)}"
    | none => logInfo m!"No dependency from {root} to {targetAxiom}"
