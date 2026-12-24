/-
The command `#answers program`. It runs a program that `ebo proof lean` wrote
and adds a theorem for each result that Lean can compute without the host.
-/
import Lean
import Ebo.Program

namespace Ebo
open Lean Elab Command

/-- A term of Lean, not of Ebo. -/
abbrev Quoted := Lean.Expr

/-- A value as a Lean term. A function has none, because it carries every
definition around it. -/
partial def Value.quoted : Value → Option Quoted
  | .int n => some <| mkApp (mkConst ``Value.int) (toExpr n)
  | .frac n d => some <| mkApp2 (mkConst ``Value.frac) (toExpr n) (toExpr d)
  | .str s => some <| mkApp (mkConst ``Value.str) (toExpr s)
  | .bool b => some <| mkApp (mkConst ``Value.bool) (toExpr b)
  | .iri s => some <| mkApp (mkConst ``Value.iri) (toExpr s)
  | .std s => some <| mkApp (mkConst ``Value.std) (toExpr s)
  | .list vs => return mkApp (mkConst ``Value.list) (← values vs)
  | .tuple vs => return mkApp (mkConst ``Value.tuple) (← values vs)
  | .record fs => do
    let pair := mkApp2 (mkConst ``Prod [0, 0]) (mkConst ``String) (mkConst ``Value)
    let fields ← fs.mapM fun (f : String × Value) => do
      let value ← quoted f.2
      return mkApp4 (mkConst ``Prod.mk [0, 0]) (mkConst ``String) (mkConst ``Value)
        (toExpr f.1) value
    return mkApp (mkConst ``Value.record) (listed pair fields)
  | .function .. | .foreign _ => none
where
  listed (type : Quoted) (items : List Quoted) : Quoted :=
    items.foldr (mkApp3 (mkConst ``List.cons [0]) type · ·) (mkApp (mkConst ``List.nil [0]) type)
  values (vs : List Value) : Option Quoted := return listed (mkConst ``Value) (← vs.mapM fun v => quoted v)

/-- A value as JSON, in the form of `ebo run --json`. -/
partial def Value.json : Value → Json
  | .int n => toJson n
  | .frac n d => s!"{n}/{d}"
  | .str s => s
  | .bool b => b
  | .iri s => s
  | .std s => Json.mkObj [("kind", "standard"), ("name", s)]
  | .list vs => Json.arr (vs.map json).toArray
  | .tuple vs => Json.mkObj [("items", Json.arr (vs.map json).toArray), ("kind", "tuple")]
  | .record fs => Json.mkObj (fs.map fun (k, v) => (k, v.json))
  | .function .. => Json.mkObj [("kind", "function")]
  | .foreign _ => Json.null

/-- The standard functions and the syntax in an expression that only the host
knows. -/
partial def Expr.unknown : Ebo.Expr → List String
  | .std s => if s ∈ [counted, mapped, iterated, int, bool, string] then [] else [s]
  | .member e _ | .not e | .neg e | .lam _ e => e.unknown
  | .call f es => (f :: es).flatMap unknown
  | .index a b | .bin _ a b | .each _ a b | .typed a b | .check _ a b => a.unknown ++ b.unknown
  | .ite a b c => [a, b, c].flatMap unknown
  | .block defs e => (e :: defs.map (·.2)).flatMap unknown
  | .list es | .tuple es => es.flatMap unknown
  | .record fields => (fields.map (·.2)).flatMap unknown
  | .other kind _ es => kind :: es.flatMap unknown
  | _ => []
where
  counted := "urn:ebo:std:collections#count"
  mapped := "urn:ebo:std:collections#map"
  iterated := "urn:ebo:std:collections#iterate"
  int := "urn:ebo:std:types#Int"
  bool := "urn:ebo:std:types#Bool"
  string := "urn:ebo:std:types#String"

/-- What the definitions and results of a program leave to the host. -/
def Program.unknown (p : Program) : Array String :=
  let all := (p.results.map (·.2) ++ p.defs.map (·.2)).flatMap Expr.unknown
  (all.toArray.qsort (· < ·)).toList.eraseReps.toArray

unsafe def runProgram (name : Name) : CommandElabM Program :=
  liftTermElabM <| Meta.evalExpr Program (mkConst ``Program) (mkConst name)

@[implemented_by runProgram]
opaque theProgram (name : Name) : CommandElabM Program

/-- How deep a result may go while `#answers` computes it. -/
def depth : Nat := 1000

/-- For each result of a program, prove a theorem such as `answer_0` or
`answer_total` that gives its value for every host and every step limit from `depth` on. Results that need
the host are listed with the first thing they needed. -/
elab "#answers " id:ident : command => do
  let name ← liftCoreM <| realizeGlobalConstNoOverloadWithInfo id
  let program ← theProgram name
  let mut lines := #[]
  for (label, _) in program.results, i in [0:program.results.length] do
    let line (kind : String) (j : Json) := (label, Json.mkObj [(kind, j)])
    match program.answer .unknown depth i with
    | .limit => lines := lines.push <| line "limit" depth
    | .error why => lines := lines.push <| line "needs" why
    | .ok v =>
      lines := lines.push <| line "answer" v.json
      let some value := v.quoted | continue
      let p := mkConst name
      let answer (host limit : Quoted) := mkApp4 (mkConst ``Program.answer) p host limit (toExpr i)
      let outcome := mkConst ``Outcome
      let ok := mkApp (mkConst ``Outcome.ok) value
      let equal (a : Quoted) := mkApp3 (mkConst ``Eq [1]) outcome a ok
      let host := mkConst ``Host
      let nat := mkConst ``Nat
      let type := .forallE `h host (.forallE `m nat (.forallE `enough
        (mkApp4 (mkConst ``LE.le [0]) nat (mkConst ``instLENat) (toExpr depth) (.bvar 0))
        (equal (answer (.bvar 2) (.bvar 1))) .default) .default) .default
      let found := mkApp2 (mkConst ``Eq.refl [1]) outcome ok
      let proof := mkApp5 (mkConst ``Program.answer_final) p (toExpr depth) (toExpr i) value found
      let theoremName := name.getPrefix ++ Name.mkSimple s!"answer_{label}"
      -- The kernel runs the program here.
      liftCoreM <| addDecl <| .thmDecl { name := theoremName, levelParams := [], type, value := proof }
  logInfo <| Json.compress <| Json.mkObj
    [("results", Json.mkObj lines.toList), ("unknown", toJson program.unknown)]

end Ebo
