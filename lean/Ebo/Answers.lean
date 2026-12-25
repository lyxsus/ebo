/-
The commands that `ebo proof lean` puts into a program file. `#certify` proves
that the program is what its syntax tree means. `#answers` runs the program and
adds a theorem for each result that Lean can settle without the host.
-/
import Lean
import Ebo.Syntax

namespace Ebo
open Lean Elab Command

/-- A term of Lean, not of Ebo. -/
abbrev Quoted := Lean.Expr

deriving instance ToExpr for Rdf.Direction
deriving instance ToExpr for Rdf.Literal
deriving instance ToExpr for Rdf.Blank
deriving instance ToExpr for Rdf.Term
deriving instance ToExpr for Rdf.Triple
deriving instance ToExpr for Rdf.Port
deriving instance ToExpr for Rdf.Atom
deriving instance ToExpr for Rdf.Pattern
deriving instance ToExpr for Rdf.Plan
deriving instance ToExpr for Rdf.Coverage
deriving instance ToExpr for Rdf.Rows
deriving instance ToExpr for Float.Num
deriving instance ToExpr for Tensor.Precision
deriving instance ToExpr for Tensor.Dtype
deriving instance ToExpr for Tensor.Cells
deriving instance ToExpr for Tensor
deriving instance ToExpr for Weights
deriving instance ToExpr for Part
deriving instance ToExpr for Clause

/-- A value as a Lean term. A function has none, because it carries every
definition around it. -/
partial def Value.quoted : Value → Option Quoted
  | .int n => some <| mkApp (mkConst ``Value.int) (toExpr n)
  | .frac n d => some <| mkApp2 (mkConst ``Value.frac) (toExpr n) (toExpr d)
  | .decimal n d => some <| mkApp2 (mkConst ``Value.decimal) (toExpr n) (toExpr d)
  | .float p x => some <| mkApp2 (mkConst ``Value.float) (toExpr p) (toExpr x)
  | .tensor t => some <| mkApp (mkConst ``Value.tensor) (toExpr t)
  | .weights w => some <| mkApp (mkConst ``Value.weights) (toExpr w)
  | .masked t => some <| mkApp (mkConst ``Value.masked) (toExpr t)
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
  | .variable x => some <| mkApp (mkConst ``Value.variable) (toExpr x)
  | .term t => some <| mkApp (mkConst ``Value.term) (toExpr t)
  | .graph g => some <| mkApp (mkConst ``Value.graph) (toExpr (g : List Rdf.Triple))
  | .snapshot g c =>
    some <| mkApp2 (mkConst ``Value.snapshot) (toExpr (g : List Rdf.Triple)) (toExpr c)
  | .pattern p => some <| mkApp (mkConst ``Value.pattern) (toExpr p)
  | .rows r => some <| mkApp (mkConst ``Value.rows) (toExpr r)
  | .clause c => some <| mkApp (mkConst ``Value.clause) (toExpr c)
  | .theory rs => some <| mkApp (mkConst ``Value.theory) (toExpr rs)
  | .inferred g => some <| mkApp (mkConst ``Value.inferred) (toExpr (g : List Rdf.Triple))
  | .derivation g => some <| mkApp (mkConst ``Value.derivation) (toExpr (g : List Rdf.Triple))
  | .map es => do
    let pair := mkApp2 (mkConst ``Prod [0, 0]) (mkConst ``Value) (mkConst ``Value)
    let entries ← es.mapM fun (e : Value × Value) => do
      let key ← quoted e.1
      let value ← quoted e.2
      return mkApp4 (mkConst ``Prod.mk [0, 0]) (mkConst ``Value) (mkConst ``Value) key value
    return mkApp (mkConst ``Value.map) (listed pair entries)
  | .path g ns => some <| mkApp2 (mkConst ``Value.path) (toExpr (g : List Rdf.Triple)) (toExpr ns)
  | .function .. | .foreign _ => none
where
  listed (type : Quoted) (items : List Quoted) : Quoted :=
    items.foldr (mkApp3 (mkConst ``List.cons [0]) type · ·) (mkApp (mkConst ``List.nil [0]) type)
  values (vs : List Value) : Option Quoted := return listed (mkConst ``Value) (← vs.mapM fun v => quoted v)

/-- A term as `ebo run --json` prints it in a key. -/
def Rdf.Term.shown : Rdf.Term → String
  | .iri s => s
  | t => t.text

/-- A floating point number by its parts, since its decimal digits are not part of
the definitions. -/
def Float.Num.json (x : Float.Num) : Json :=
  Json.mkObj [("exp", toJson x.exp), ("kind", "float"), ("man", x.man), ("neg", x.neg)]

def Tensor.json (t : Tensor) : Json :=
  let cells := match t.cells with
    | .whole ns => ns.map toJson
    | .real _ xs => xs.map Float.Num.json
  Json.mkObj [("cells", Json.arr cells.toArray), ("dtype", t.dtype.name), ("kind", "tensor"),
    ("shape", toJson t.shape)]

def Part.text : Part → String
  | .name s => s
  | .var x => x

def Clause.json (c : Clause) : Json :=
  let row := fun (t : Part × Part × Part) => toJson [t.1.text, t.2.1.text, t.2.2.text]
  Json.mkObj [("body", Json.arr (c.body.map row).toArray), ("head", row c.head),
    ("kind", "clause")]

/-- A value as JSON, in the form of `ebo run --json`. A graph carries its
triples, and rows the number of their witnesses. -/
partial def Value.json : Value → Json
  | .int n => toJson n
  | .frac n d => s!"{n}/{d}"
  | .decimal n d => if n = 0 then "0.0" else if d = 1 then s!"decimal({n})" else s!"decimal({n}/{d})"
  | .float _ x => x.json
  | .tensor t => t.json
  | .masked _ => Json.mkObj [("kind", "masked")]
  | .weights w => Json.mkObj [("codes", w.codes.json), ("kind", "weights"), ("scales", w.scales.json)]
  | .str s => s
  | .bool b => b
  | .iri s => s
  | .std s => Json.mkObj [("kind", "standard"), ("name", s)]
  | .list vs => Json.arr (vs.map json).toArray
  | .tuple vs => Json.mkObj [("items", Json.arr (vs.map json).toArray), ("kind", "tuple")]
  | .record fs => Json.mkObj (fs.map fun (k, v) => (k, v.json))
  | .function .. => Json.mkObj [("kind", "function")]
  | .variable x => Json.mkObj [("kind", "variable"), ("name", x)]
  | .term t => t.shown
  | .graph g =>
    let facts := g.map fun t => [t.s.shown, t.p, t.o.shown]
    Json.mkObj [("facts", toJson facts), ("kind", "graph"), ("triples", g.length)]
  | .snapshot g _ => Json.mkObj [("kind", "snapshot"), ("triples", g.length)]
  | .pattern p => Json.mkObj [("kind", "pattern"), ("columns", toJson p.columns)]
  | .rows r => Json.mkObj [("kind", "rows"), ("columns", toJson r.columns),
      ("keys", toJson (r.keys.map (·.map (·.shown)))), ("witness_count", r.bag.length)]
  | .clause c => c.json
  | .theory rs => Json.mkObj [("kind", "theory"), ("rules", Json.arr (rs.map Clause.json).toArray)]
  | .inferred g => Json.mkObj [("kind", "snapshot"), ("triples", g.length)]
  | .derivation _ => Json.mkObj [("kind", "derivation")]
  | .map _ => Json.mkObj [("kind", "map")]
  | .path .. => Json.mkObj [("kind", "path")]
  | .foreign _ => Json.null

/-- The standard functions and the syntax in an expression that only the host
knows. -/
partial def Expr.unknown : Ebo.Expr → List String
  | .std s => if defined.contains s || (typeOf (.std s)).isSome
      || (Dense.dtype s).isSome then [] else [s]
  | .member e _ | .step e _ _ | .not e | .neg e | .lam _ e => e.unknown
  | .call f es | .items f es => (f :: es).flatMap unknown
  | .index a b | .bin _ a b | .each _ a b | .typed a b | .check _ a b => a.unknown ++ b.unknown
  | .ite a b c => [a, b, c].flatMap unknown
  | .block defs e => (e :: defs.map (·.2)).flatMap unknown
  | .list es | .tuple es | .pattern _ es => es.flatMap unknown
  | .record fields => (fields.map (·.2)).flatMap unknown
  | .other kind _ es => kind :: es.flatMap unknown
  | _ => []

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

/-- The axioms that a proof here may use. They are Lean's own. -/
def standardAxioms : List Name := [``propext, ``Classical.choice, ``Quot.sound]

/-- Add a theorem. Lean's kernel checks it, and nothing else has to be right. -/
def prove (name : Name) (type value : Quoted) : CommandElabM Unit := do
  liftCoreM <| addDecl <| .thmDecl { name, levelParams := [], type, value }
  let axioms ← liftCoreM <| collectAxioms name
  for used in axioms do
    unless standardAxioms.contains used do throwError "{name} depends on the axiom {used}"

/-- The first place in a file where a name leads elsewhere than its scope says. -/
partial def Syntax.stray (scope : List Entry) (n : Node) : Option Node :=
  if !resolved scope n then some n
  else (inside scope n).findSome? fun (s, c) => stray s c

unsafe def runFiles (name : Name) : CommandElabM (List Syntax.Node) :=
  liftTermElabM <| Meta.evalExpr (List Syntax.Node)
    (mkApp (mkConst ``List [0]) (mkConst ``Syntax.Node)) (mkConst name)

@[implemented_by runFiles]
opaque theFiles (name : Name) : CommandElabM (List Syntax.Node)

/-- `#certify files program` proves `translated : Syntax.Certified files program`
and reports the triples that the tree stands for. -/
elab "#certify " files:ident program:ident : command => do
  let files ← liftCoreM <| realizeGlobalConstNoOverloadWithInfo files
  let program ← liftCoreM <| realizeGlobalConstNoOverloadWithInfo program
  let tree ← theFiles files
  if let some n := tree.findSome? (Syntax.stray []) then
    throwError "{n.text} at node {n.index} does not lead to the declaration around it"
  let (f, p) := (mkConst files, mkConst program)
  let yes := mkApp2 (mkConst ``Eq.refl [1]) (mkConst ``Bool) (mkConst ``true)
  let same := mkApp2 (mkConst ``Eq.refl [1]) (mkConst ``Program) p
  prove (program.getPrefix ++ `translated)
    (mkApp2 (mkConst ``Syntax.Certified) f p)
    (mkApp6 (mkConst ``Syntax.Certified.mk) f p same yes yes yes)
  logInfo <| Json.compress <| Json.mkObj [("facts", toJson (Syntax.lines tree))]

/-- For each result of a program, prove a theorem such as `answer_0` or
`answer_total`: this is its value, or this is the error that it ends in, for every
host and every step limit from `depth` on. Other results are listed with the
first thing that they needed, or with the limit. -/
elab "#answers " id:ident : command => do
  let name ← liftCoreM <| realizeGlobalConstNoOverloadWithInfo id
  let program ← theProgram name
  let mut lines := #[]
  for (label, _) in program.results, i in [0:program.results.length] do
    let line (kind : String) (j : Json) := (label, Json.mkObj [(kind, j)])
    let outcome := program.answer .unknown depth i
    let (shown, quoted) := match outcome with
      | .limit => (line "limit" depth, none)
      | .unknown what => (line "unknown" what, none)
      | .failed why =>
        (line "failed" why, some (mkApp (mkConst ``Outcome.failed) (toExpr why)))
      | .ok v => (line "answer" v.json, v.quoted.map (mkApp (mkConst ``Outcome.ok) ·))
    let some quoted := quoted | lines := lines.push shown; continue
    lines := lines.push (shown.1, shown.2.mergeObj (Json.mkObj [("proved", true)]))
    let p := mkConst name
    let answer (host limit : Quoted) := mkApp4 (mkConst ``Program.answer) p host limit (toExpr i)
    let type := mkConst ``Outcome
    let host := mkConst ``Host
    let nat := mkConst ``Nat
    let statement := .forallE `h host (.forallE `m nat (.forallE `enough
      (mkApp4 (mkConst ``LE.le [0]) nat (mkConst ``instLENat) (toExpr depth) (.bvar 0))
      (mkApp3 (mkConst ``Eq [1]) type (answer (.bvar 2) (.bvar 1)) quoted)
      .default) .default) .default
    let found := mkApp2 (mkConst ``Eq.refl [1]) type quoted
    let settled := mkApp2 (mkConst ``Eq.refl [1]) (mkConst ``Bool) (mkConst ``true)
    -- The kernel runs the program here.
    prove (name.getPrefix ++ Name.mkSimple s!"answer_{label}") statement
      (mkAppN (mkConst ``Program.answer_final)
        #[p, toExpr depth, toExpr i, quoted, found, settled])
  logInfo <| Json.compress <| Json.mkObj
    [("results", Json.mkObj lines.toList), ("unknown", toJson program.unknown)]

end Ebo
