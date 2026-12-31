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
deriving instance ToExpr for Exact.Scalar
deriving instance ToExpr for Exact.Matrix
deriving instance ToExpr for Rdf.Dataset
deriving instance ToExpr for FiniteLayout.Block
deriving instance ToExpr for FiniteLayout.Layout
deriving instance ToExpr for TableCoordinate
deriving instance ToExpr for TableSource
deriving instance ToExpr for Protocol.Cut
deriving instance ToExpr for Protocol.History
deriving instance ToExpr for Protocol.Retry
deriving instance ToExpr for Protocol.Report
deriving instance ToExpr for LookupTable
deriving instance ToExpr for Ebo.Op
deriving instance ToExpr for Ebo.Expr
deriving instance ToExpr for Rdf.Port
deriving instance ToExpr for Rdf.Atom
deriving instance ToExpr for Rdf.Pattern
deriving instance ToExpr for Rdf.Plan
deriving instance ToExpr for Rdf.Coverage
deriving instance ToExpr for Rdf.RowReason
deriving instance ToExpr for Rdf.RejectedRow
deriving instance ToExpr for Rdf.Rows
deriving instance ToExpr for Rdf.WatchWitness
deriving instance ToExpr for Rdf.WatchDelta
deriving instance ToExpr for Rdf.PositiveWatch
deriving instance ToExpr for Rdf.Materialized
deriving instance ToExpr for Rdf.Relationship
deriving instance ToExpr for Rdf.ClosedPath
deriving instance ToExpr for Ebo.ClassIssue
deriving instance ToExpr for Ebo.GraphAtom
deriving instance ToExpr for Ebo.GraphField
deriving instance ToExpr for Ebo.GraphType
deriving instance ToExpr for Ebo.ShapeField
deriving instance ToExpr for Ebo.PathSchema
deriving instance ToExpr for Ebo.ShapedPath
deriving instance ToExpr for Ebo.ExistenceEvidence
deriving instance ToExpr for Ebo.PathRequest
deriving instance ToExpr for Ebo.AccessPath
deriving instance ToExpr for PathOperation
deriving instance ToExpr for Obligation
deriving instance ToExpr for Float.Num
deriving instance ToExpr for Tensor.Precision
deriving instance ToExpr for Tensor.Dtype
deriving instance ToExpr for Tensor.Cells
deriving instance ToExpr for Tensor
deriving instance ToExpr for LabelTensor
deriving instance ToExpr for Weights
deriving instance ToExpr for Part
deriving instance ToExpr for Clause

/-- A value as a Lean term. A function includes its entire lexical environment.
An opaque host value anywhere in the environment prevents quotation. -/
partial def Value.quoted : Value → Option Quoted
  | .int n => some <| mkApp (mkConst ``Value.int) (toExpr n)
  | .frac n d => some <| mkApp2 (mkConst ``Value.frac) (toExpr n) (toExpr d)
  | .negativeZero => some (mkConst ``Value.negativeZero)
  | .decimal n d => some <| mkApp2 (mkConst ``Value.decimal) (toExpr n) (toExpr d)
  | .float p x => some <| mkApp2 (mkConst ``Value.float) (toExpr p) (toExpr x)
  | .complex z => some <| mkApp (mkConst ``Value.complex) (toExpr z)
  | .vector entries => some <| mkApp (mkConst ``Value.vector) (toExpr entries)
  | .matrix m => some <| mkApp (mkConst ``Value.matrix) (toExpr m)
  | .tensor t => some <| mkApp (mkConst ``Value.tensor) (toExpr t)
  | .labeled t => some <| mkApp (mkConst ``Value.labeled) (toExpr t)
  | .termSet ks => some <| mkApp (mkConst ``Value.termSet) (toExpr ks)
  | .axis ks => some <| mkApp (mkConst ``Value.axis) (toExpr ks)
  | .bytes bs => some <| mkApp (mkConst ``Value.bytes) (toExpr bs)
  | .derivative op fn =>
    return mkApp2 (mkConst ``Value.derivative) (toExpr op) (← quoted fn)
  | .shard pairs => some <| mkApp (mkConst ``Value.shard) (toExpr pairs)
  | .uniform items => return mkApp (mkConst ``Value.uniform) (← values items)
  | .analysis r => some <| mkApp (mkConst ``Value.analysis) (toExpr r)
  | .table t => some <| mkApp (mkConst ``Value.table) (toExpr t)
  | .keyed ks xs => some <| mkApp2 (mkConst ``Value.keyed) (toExpr ks) (toExpr xs)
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
  | .dataset d => some <| mkApp (mkConst ``Value.dataset) (toExpr d)
  | .selected name g =>
    some <| mkApp2 (mkConst ``Value.selected) (toExpr name) (toExpr (g : List Rdf.Triple))
  | .graph g => some <| mkApp (mkConst ``Value.graph) (toExpr (g : List Rdf.Triple))
  | .snapshot g c =>
    some <| mkApp2 (mkConst ``Value.snapshot) (toExpr (g : List Rdf.Triple)) (toExpr c)
  | .contract ty => some <| mkApp (mkConst ``Value.contract) (toExpr ty)
  | .promised p hs sites =>
    some <| mkApp3 (mkConst ``Value.promised) (toExpr p) (toExpr hs) (toExpr sites)
  | .pendingRows r issues =>
    some <| mkApp2 (mkConst ``Value.pendingRows) (toExpr r) (toExpr issues)
  | .pattern p => some <| mkApp (mkConst ``Value.pattern) (toExpr p)
  | .rows r => some <| mkApp (mkConst ``Value.rows) (toExpr r)
  | .clause c => some <| mkApp (mkConst ``Value.clause) (toExpr c)
  | .theory rs => some <| mkApp (mkConst ``Value.theory) (toExpr rs)
  | .watch w => some <| mkApp (mkConst ``Value.watch) (toExpr w)
  | .canonical v => some <| mkApp (mkConst ``Value.canonical) (toExpr v)
  | .materialized v => some <| mkApp (mkConst ``Value.materialized) (toExpr v)
  | .derivation g => some <| mkApp (mkConst ``Value.derivation) (toExpr (g : List Rdf.Triple))
  | .map es => do
    let pair := mkApp2 (mkConst ``Prod [0, 0]) (mkConst ``Value) (mkConst ``Value)
    let entries ← es.mapM fun (e : Value × Value) => do
      let key ← quoted e.1
      let value ← quoted e.2
      return mkApp4 (mkConst ``Prod.mk [0, 0]) (mkConst ``Value) (mkConst ``Value) key value
    return mkApp (mkConst ``Value.map) (listed pair entries)
  | .relationship r => some <| mkApp (mkConst ``Value.relationship) (toExpr r)
  | .shape s => some <| mkApp (mkConst ``Value.shape) (toExpr s)
  | .access p => some <| mkApp (mkConst ``Value.access) (toExpr p)
  | .view v => some <| mkApp (mkConst ``Value.view) (toExpr v)
  | .projected v vs => return mkApp2 (mkConst ``Value.projected) (toExpr v) (← values vs)
  | .mapped v vs => return mkApp2 (mkConst ``Value.mapped) (toExpr v) (← values vs)
  | .path g ns => some <| mkApp2 (mkConst ``Value.path) (toExpr (g : List Rdf.Triple)) (toExpr ns)
  | .obligation o => some <| mkApp (mkConst ``Value.obligation) (toExpr o)
  | .function params body env => do
    let frames ← env.mapM fun (frame : Ebo.Frame) => do
      match frame with
      | .watchTargets ids => return mkApp (mkConst ``Frame.watchTargets) (toExpr ids)
      | .defs ds => return mkApp (mkConst ``Frame.defs) (toExpr ds)
      | .values vs =>
        let pair := mkApp2 (mkConst ``Prod [0, 0]) (mkConst ``Nat) (mkConst ``Value)
        let bindings ← vs.mapM fun (i, v) => do
          let x ← quoted v
          return mkApp4 (mkConst ``Prod.mk [0, 0]) (mkConst ``Nat) (mkConst ``Value)
            (toExpr i) x
        return mkApp (mkConst ``Frame.values) (listed pair bindings)
    return mkApp3 (mkConst ``Value.function) (toExpr params) (toExpr body)
      (listed (mkConst ``Frame) frames)
  | .foreign _ => none
where
  listed (type : Quoted) (items : List Quoted) : Quoted :=
    items.foldr (mkApp3 (mkConst ``List.cons [0]) type · ·) (mkApp (mkConst ``List.nil [0]) type)
  values (vs : List Value) : Option Quoted := return listed (mkConst ``Value) (← vs.mapM fun v => quoted v)

/-- A term as `ebo run --json` prints it in a key. -/
def Rdf.Term.shown : Rdf.Term → String
  | .iri s => s
  | t => t.text

/-- A kernel-checked public witness projection, not a fabricated runtime trace. -/
def Rdf.RowReason.json : Rdf.RowReason → Json
  | .missing => Json.mkObj [("kind", "missing_positive_evidence")]
  | .insufficient columns column required groups =>
    Json.mkObj [("kind", "insufficient_count"), ("columns", toJson columns),
      ("column", column), ("required", required), ("count", groups.length),
      ("groups", toJson (groups.map fun (term, witnesses) =>
        Json.mkObj [("value", term.shown),
          ("witnesses", toJson (witnesses.map (List.map Rdf.Term.shown)))]))]
  | .excluded columns witnesses =>
    Json.mkObj [("kind", "excluded"), ("columns", toJson columns),
      ("witnesses", toJson (witnesses.map (List.map Rdf.Term.shown)))]

def Rdf.RejectedRow.json (row : Rdf.RejectedRow) : Json :=
  Json.mkObj [("key", toJson (row.key.map Rdf.Term.shown)), ("reason", row.reason.json)]

/-- A floating point number by its parts, since its decimal digits are not part of
the definitions. -/
def Float.Num.json (x : Float.Num) : Json :=
  Json.mkObj [("exp", toJson x.exp), ("kind", "float"), ("man", x.man), ("neg", x.neg)]

def Exact.Scalar.json (x : Exact.Scalar) : Json :=
  if x.im = 0 ∧ x.den = 1 then toJson x.re else toJson x.text

def Exact.Matrix.json (m : Exact.Matrix) : Json :=
  let rows := Json.arr (m.rows.map fun r => Json.arr (r.map Exact.Scalar.json).toArray).toArray
  if m.isReal then Json.mkObj [("kind", "matrix"), ("entries", rows), ("columns", toJson m.width),
    ("rowKeys", toJson (m.rowKeys.map Rdf.Term.shown)),
    ("columnKeys", toJson (m.columnKeys.map Rdf.Term.shown))]
  else Json.mkObj [("kind", "matrix"), ("entries", rows), ("domain", "Complex")]

def Tensor.json (t : Tensor) : Json :=
  let cells := match t.cells with
    | .whole ns => ns.map toJson
    | .real _ xs => xs.map Float.Num.json
  Json.mkObj [("cells", Json.arr cells.toArray), ("dtype", t.dtype.name), ("kind", "tensor"),
    ("bytes", Packed.size t.dtype t.shape),
    ("shape", toJson t.shape)]

def localAxisJson (ks : List String) : Json :=
  Json.mkObj [("kind", "axis"), ("space", "rdf"), ("snapshot", "local"), ("keys", toJson ks)]

def Part.text : Part → String
  | .name s => s
  | .var x => x

def Clause.json (c : Clause) : Json :=
  let row := fun (t : Part × Part × Part) => toJson [t.1.text, t.2.1.text, t.2.2.text]
  Json.mkObj [("body", Json.arr (c.body.map row).toArray), ("head", row c.head),
    ("kind", "clause")]

/-- A closed path and, if present, the failed request that it carries.
The runtime supplies the graph source, which the comparison checks separately. -/
def Rdf.ClosedPath.json (p : Rdf.ClosedPath) (request : Option PathOperation)
    (encode : Value → Json) : Json :=
  let keys := p.ordered
  let start := p.predicates.isEmpty
  let invalid := request.isSome
  let operation : Json := match request with
    | some .unique => "unique"
    | some .count => "count"
    | none => Json.null
  let reason := s!"unique requires one endpoint, got {keys.length}"
  let issues := if invalid then [("invalid", toJson [reason])] else []
  let values := keys.map fun t => encode ((plainTerm t).getD (.term t))
  let status := if invalid then "invalid" else if keys.isEmpty then "absent" else "present"
  Json.mkObj [("kind", if invalid then "obligation" else "path"),
    ("operation", operation), ("label", p.label), ("graph", "DEFAULT"), ("infer", "none"),
    ("min", if start then 1 else 0), ("max", if start then 1 else Json.null),
    ("complete", true), ("valid", toJson (!invalid)), ("status", status),
    ("exists", if invalid then Json.null else toJson (!keys.isEmpty)),
    ("keys", toJson (keys.map Rdf.Term.shown)), ("values", toJson values),
    ("witness_count", p.bag.length), ("obligations", Json.mkObj issues)]

/-- Presentation metadata only. The kernel always sees the syntax index. -/
abbrev SourceSites := List (Nat × String)

def ShapedPath.json (v : ShapedPath) (sites : SourceSites) (encode : Value → Json) : Json :=
  let p := match v.site.bind (fun i => sites.lookup i) with
    | none => v.path
    | some label => { v.path with start := label }
  (p.json none encode).mergeObj <| Json.mkObj [("min", toJson v.lo), ("max", toJson v.hi)]

def AccessPath.json (p : AccessPath) (sites : SourceSites) (encode : Value → Json) : Json :=
  let operation : Json := match p.request with
    | none => Json.null
    | some .unique => "unique"
    | some .count => "count"
    | some .fallback => "otherwise"
    | some .exists_ => "exists"
  let missing := match p.missing with
    | some pred => [("unknown", toJson ["complete " ++ pred])]
    | none => []
  let existence := match p.evidence with
    | [] => []
    | e :: _ =>
      let pred := e.onProperty.o.shown
      [("existential", toJson [p.view.path.start ++ " has an unnamed witness for " ++ pred])]
  let n := p.view.path.keys.length
  let invalid := if p.invalid then [("invalid", toJson [s!"unique requires one endpoint, got {n}"])] else []
  let status := if p.invalid then "invalid" else if !p.evidence.isEmpty then "existential"
    else if !p.complete then "unknown" else if n = 0 then "absent" else "present"
  let existsValue := if !p.invalid && (p.present || p.complete) then toJson p.present else Json.null
  let profile := if p.profile = "infer:rdfs" then "rdfsClosure" else p.profile.drop 6
  (p.view.json sites encode).mergeObj <| Json.mkObj
    [("kind", if p.request.isSome then "obligation" else "path"),
     ("operation", operation), ("valid", toJson (!p.invalid)), ("status", status),
     ("complete", toJson p.complete), ("infer", profile), ("exists", existsValue),
     ("obligations", Json.mkObj (missing ++ existence ++ invalid))]

def PathSchema.json (s : PathSchema) : Json :=
  let fields := sortBy (fun (a b : Ebo.ShapeField) => decide (a.name ≤ b.name)) s.fields
  Json.mkObj [("kind", "shape"), ("fields", Json.arr (fields.map fun f =>
    Json.mkObj [("name", f.name), ("predicate", f.predicate),
      ("min", toJson f.lo), ("max", toJson f.hi)]).toArray)]

/-- Coverage and inference are observable even when the triple counts agree. -/
def snapshotJson (size : Nat) (name : String) (c : Rdf.Coverage) (graph : String := "DEFAULT")
    (canonical : Bool := false) : Json :=
  let profile := if name = "infer:rdfs" then "rdfsClosure" else name.drop 6
  let (closed, ps) := match c with
    | .all => (true, [])
    | .only ps => (false, sortBy (fun a b => decide (a ≤ b)) ps.eraseDups)
  let info := Json.mkObj [("graph", graph), ("profile", profile), ("canonical", toJson canonical),
    ("all", toJson closed), ("complete", toJson ps), ("scoped", Json.arr #[])]
  Json.mkObj [("kind", "snapshot"), ("triples", size), ("infer", profile),
    ("canonical", toJson canonical), ("graph", graph), ("complete", toJson ps), ("coverage", info)]

def Rdf.Relationship.json (r : Rdf.Relationship) : Json :=
  let ps := sortBy (fun a b => decide (a ≤ b)) r.predicates.eraseDups
  Json.mkObj [("kind", "relationship"), ("label", r.label),
    ("axes", toJson [Json.null, Json.null]), ("predicates", toJson ps)]

/-- Mirror the complete observable watch shape. A positive watch has one
assignment index and no policy partitions. The accepted edit chains use
fresh destination snapshots once and retain the source coverage. -/
def Rdf.PositiveWatch.json (w : Rdf.PositiveWatch) : Json :=
  let keys (xs : List Rdf.Key) := toJson (xs.map fun row => row.map Rdf.Term.shown)
  let counts := w.counts.map fun c =>
    Json.mkObj [("by", toJson (c.1.map Rdf.Term.shown)), ("count", c.2)]
  let maintenance := Json.mkObj [("strategy", "positive"), ("partition", Json.arr #[]),
    ("inputs", 1), ("evaluated", 0), ("reused", 0), ("completenessChanged", false),
    ("reusedDelta", false), ("fallback", Json.null)]
  Json.mkObj [("kind", "watch"), ("columns", toJson w.plan.columns), ("maintenance", maintenance),
    ("rejected", Json.arr #[]), ("incomplete", false), ("unproven", false),
    ("reasonChanged", Json.arr #[]), ("keys", keys w.rows.keys),
    ("witnesses", w.witnesses.length), ("counts", Json.arr counts.toArray),
    ("added", keys w.changes.added), ("removed", keys w.changes.removed),
    ("evidenceChanged", keys w.changes.evidence),
    ("insertedWitnesses", w.changes.inserted), ("deletedWitnesses", w.changes.deleted),
    ("reusedFacts", w.reusedFacts), ("directSupports", w.directSupports)]


def FiniteLayout.Block.json (b : FiniteLayout.Block) : Json :=
  Json.mkObj [("axes", toJson b.axes), ("fields", toJson b.fields),
    ("widths", toJson b.widths), ("bytes", b.bytes)]

def FiniteLayout.Layout.json (l : FiniteLayout.Layout) : Json :=
  Json.mkObj [("inputCardinalities", toJson l.inputCardinalities),
    ("outputCardinalities", toJson l.outputCardinalities), ("widths", toJson l.widths),
    ("dependsOn", toJson l.dependsOn), ("cases", l.cases),
    ("alignedJointBytes", l.alignedJointBytes), ("packedJointBytes", l.packedJointBytes),
    ("separateProjectedBytes", l.separateProjectedBytes), ("recordBytes", l.recordBytes),
    ("records", Json.arr (l.records.map FiniteLayout.Block.json).toArray),
    ("partitionChoices", l.partitionChoices), ("allPartitions", toJson l.allPartitions)]

def TableSource.json : TableSource → Json
  | .rows cols keys count => Json.mkObj [("kind", "rows"), ("columns", toJson cols),
      ("keys", keys), ("witnesses", count)]
  | .tensor rowCount => Json.mkObj [("kind", "tensor"), ("rows", rowCount)]
  | .tuples rowCount => Json.mkObj [("kind", "list"), ("rows", rowCount)]

def LookupTable.json (t : LookupTable) : Json :=
  Json.mkObj [("kind", "lookupTable"), ("source", t.source.json), ("layout", t.layout.json),
    ("scope", "value lookup on declared axes, with witnesses retained on the original rows")]

def Protocol.Report.json : Protocol.Report → Json
  | .cut c =>
    let conflict := match c.distinguishingRows with
      | none => Json.null
      | some (j, i) => Json.arr #[toJson j, toJson i]
    let rows := c.rows.map fun (x, y, z) => Json.arr #[toJson x, toJson y, toJson z]
    Json.mkObj [("domain", "cut"), ("status", c.status), ("canDropLeft", c.canDropLeft),
      ("canDropRight", c.canDropRight), ("canDropBoth", c.canDropBoth),
      ("rows", Json.arr rows.toArray), ("distinguishingRows", conflict), ("authority", "none"),
      ("scope", "listed feasible pairs, no receiver side information"), ("fallback", c.fallback)]
  | .retry r =>
    let histories := r.histories.map fun h => Json.mkObj [
      ("pending", h.pending), ("observed", "absent"), ("afterRetryAndDrain", h.afterRetryAndDrain)]
    Json.mkObj [("domain", "retry"), ("status", r.status),
      ("scope", "one increment, one delivered retry, absent status before retry, optional delayed original"),
      ("authority", "none"), ("atomicIntentReceipt", r.atomicIntentReceipt),
      ("histories", Json.arr histories.toArray), ("livenessClaim", toJson false),
      ("fallback", "wait for a definitive outcome or use a stable ID and atomic receipt")]

/-- A value as JSON, in the form of `ebo run --json`. A graph carries its
triples, and rows the number of their witnesses. -/
partial def Value.render (sites : SourceSites) : Value → Json
  | .int n => toJson n
  | .frac n d => s!"{n}/{d}"
  | .negativeZero => "-0.0"
  | .decimal n d => if n = 0 then "0.0" else if d = 1 then s!"decimal({n})" else s!"decimal({n}/{d})"
  | .float _ x => x.json
  | .complex z => z.json
  | .vector xs => Json.arr (xs.map Exact.Scalar.json).toArray
  | .matrix m => m.json
  | .tensor t => t.json
  | .labeled x => x.data.json.mergeObj (Json.mkObj [("axes", toJson (x.axes.map localAxisJson))])
  | .termSet ks => toJson (ks.map (·.shown))
  | .axis ks => localAxisJson ks
  | .bytes bs => Json.mkObj [("kind", "bytes"), ("bytes", bs.length),
      ("hex", Packed.hex (bs.take 32)), ("truncated", toJson (decide (bs.length > 32)))]
  | .derivative op _ =>
    Json.mkObj [("kind", "derivative"), ("order", toJson (if op = "hessian" then 2 else 1 : Nat))]
  | .shard pairs =>
    let rows := pairs.map fun (x, y) => Json.arr #[x.json, y.json]
    Json.mkObj [("kind", "shard"), ("pairs", Json.arr rows.toArray)]
  | .uniform items =>
    Json.mkObj [("kind", "uniform"), ("outcomes", Json.arr (items.map (render sites)).toArray)]
  | .analysis r => r.json
  | .table t => t.json
  | .keyed ks xs =>
    Json.mkObj [("kind", "keyed"), ("axis", localAxisJson ks), ("values", toJson xs)]
  | .masked _ => Json.mkObj [("kind", "masked")]
  | .weights w => Json.mkObj [("codes", w.codes.json), ("kind", "weights"), ("scales", w.scales.json)]
  | .str s => s
  | .bool b => b
  | .iri s => s
  | .std "urn:ebo:json:null" => Json.null
  | .std s => Json.mkObj [("kind", "standard"), ("name", s)]
  | .list vs => Json.arr (vs.map (render sites)).toArray
  | .tuple vs => Json.mkObj [("items", Json.arr (vs.map (render sites)).toArray), ("kind", "tuple")]
  | .record fs => Json.mkObj (fs.map fun (k, v) => (k, v.render sites))
  | .function .. => Json.mkObj [("kind", "function")]
  | .variable x => Json.mkObj [("kind", "variable"), ("name", x)]
  | .term t => t.shown
  | .graph g =>
    let facts := g.map fun t => [t.s.shown, t.p, t.o.shown]
    let data : Rdf.Dataset := ⟨g, []⟩
    Json.mkObj [("facts", toJson facts), ("kind", "graph"), ("triples", g.length),
      ("blank_nodes", data.blankCount)]
  | .dataset d =>
    Json.mkObj [("kind", "graph"), ("triples", d.tripleCount), ("blank_nodes", d.blankCount)]
  | .selected name g => snapshotJson g.length "infer:none" (.only []) (Rdf.Term.iri name).text
  | .snapshot g c => snapshotJson g.length "infer:none" c
  | .contract ty => Json.mkObj [("kind", "type"), ("expression", ty.text)]
  | .pendingRows r issues =>
    let unmet := issues.map fun i =>
      let atSite := (sites.lookup i.site).getD s!"syntax@{i.site}"
      let reason := "no evidence for " ++ i.subject ++ " as " ++ i.cls ++ " in this view"
      Json.mkObj [("column", i.column), ("value", i.subject), ("class", i.cls),
        ("status", "unknown"), ("site", atSite), ("reason", reason)]
    (render sites (.rows r)).mergeObj (Json.mkObj [("unproven", Json.arr unmet.toArray)])
  | .pattern p | .promised p _ _ => Json.mkObj [("kind", "pattern"), ("columns", toJson p.columns)]
  | .rows r => Json.mkObj [("kind", "rows"), ("columns", toJson r.columns),
      ("keys", toJson (r.keys.map (·.map (·.shown)))), ("witness_count", r.bag.length),
      ("rejected", toJson (r.rejected.map Rdf.RejectedRow.json))]
  | .clause c => c.json
  | .theory rs => Json.mkObj [("kind", "theory"), ("rules", Json.arr (rs.map Clause.json).toArray)]
  | .watch w => w.json
  | .canonical v => snapshotJson v.canonicalFacts.length v.profile v.coverage "DEFAULT" true
  | .materialized v => snapshotJson v.facts.length v.profile v.coverage
  | .derivation _ => Json.mkObj [("kind", "derivation")]
  | .map es => Json.arr (es.map fun (k, v) =>
      Json.mkObj [("key", k.render sites), ("value", v.render sites)]).toArray
  | .relationship r => r.json
  | .shape s => s.json
  | .access p => p.json sites (render sites)
  | .view v => v.json sites (render sites)
  | .projected v vs => (v.json sites (render sites)).mergeObj <| Json.mkObj
      [("kind", "projection"), ("values", Json.arr (vs.map (render sites)).toArray)]
  | .mapped v vs =>
    let axis := Json.mkObj [("kind", "axis"), ("space", "rdf"),
      ("keys", toJson (v.path.ordered.map Rdf.Term.shown))]
    Json.mkObj [("kind", "keyedMap"), ("axis", axis), ("values", Json.arr (vs.map (render sites)).toArray)]
  | .path _ p => p.json none (render sites)
  | .obligation o => o.path.json (some o.operation) (render sites)
  | .foreign _ => Json.null

def Value.json (v : Value) : Json := v.render []

/-- Keep the exact positions of symbolic blank terms outside the answer.
A string with the same spelling must always compare literally. -/
partial def Value.blankPaths (v : Value) (rev : List Json) : List Json :=
  match v with
  | .access p => blankPaths (.view p.view) rev
  | .view v => blankPaths (.path v.graph v.path) rev
  | .path _ p => p.ordered.zipIdx.flatMap fun (rdfTerm, i) => match rdfTerm with
    | .blank _ => ["keys", "values"].map fun name =>
      Json.arr (toJson i :: toJson name :: rev).reverse.toArray
    | _ => []
  | .term (.blank _) => [Json.arr rev.reverse.toArray]
  | .record fields => fields.flatMap fun (name, item) =>
    item.blankPaths (toJson name :: rev)
  | .list items => items.zipIdx.flatMap fun (item, i) =>
    item.blankPaths (toJson i :: rev)
  | .mapped _ items | .projected _ items =>
    (Value.list items).blankPaths (toJson "values" :: rev)
  | .uniform items => (Value.list items).blankPaths (toJson "outcomes" :: rev)
  | .tuple items => (Value.list items).blankPaths (toJson "items" :: rev)
  | .map entries => entries.zipIdx.flatMap fun (entry, i) =>
    entry.1.blankPaths (toJson "key" :: toJson i :: rev) ++
    entry.2.blankPaths (toJson "value" :: toJson i :: rev)
  | _ => []

/-- The standard functions and the syntax in an expression that only the host
knows. -/
partial def Expr.unknown : Ebo.Expr → List String
  | .std s => if s == "urn:ebo:implicit:imaginary" || defined.contains s || (typeOf (.std s)).isSome
      || (Dense.dtype s).isSome then [] else [s]
  | .member e _ | .step e _ _ | .not e | .neg e | .lam _ e => e.unknown
  | .spreadCall f _ source => f.unknown ++ source.unknown
  | .call f es | .items f es => (f :: es).flatMap unknown
  | .index a b | .bin _ a b | .each _ a b | .typed a b | .check _ a b => a.unknown ++ b.unknown
  | .ite a b c => [a, b, c].flatMap unknown
  | .exports defs _ => (defs.map (·.2)).flatMap unknown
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

unsafe def runSites (name : Name) : CommandElabM SourceSites :=
  liftTermElabM <| Meta.evalExpr SourceSites (mkConst ``SourceSites) (mkConst name)

@[implemented_by runSites]
opaque theSites (name : Name) : CommandElabM SourceSites

abbrev DatasetInputs := List (String × Rdf.Dataset)

unsafe def runDatasetInputs (name : Name) : CommandElabM DatasetInputs :=
  liftTermElabM <| Meta.evalExpr DatasetInputs (mkConst ``DatasetInputs) (mkConst name)

@[implemented_by runDatasetInputs]
opaque theDatasetInputs (name : Name) : CommandElabM DatasetInputs

abbrev FileInputs := List (String × Rdf.Graph)

unsafe def runInputs (name : Name) : CommandElabM FileInputs :=
  liftTermElabM <| Meta.evalExpr FileInputs (mkConst ``FileInputs) (mkConst name)

@[implemented_by runInputs]
opaque theInputs (name : Name) : CommandElabM FileInputs

/-- For each result of a program, prove a theorem such as `answer_0` or
`answer_total`: this is its value, or this is the error that it ends in, for every
host and every step limit from `depth` on. Other results are listed with the
first thing that they needed, or with the limit. -/
def reportAnswers (name : Name) (inputName : Option Name) (datasets : Bool := false) : CommandElabM Unit := do
  let program ← theProgram name
  let metadata := name.getPrefix ++ Name.mkSimple "subject source locations"
  let sites ← if (← getEnv).contains metadata then theSites metadata else pure []
  let original := mkConst name
  let supplied : Option (Program × Quoted) ← match inputName with
    | none => pure none
    | some file =>
      if datasets then do
        let inputs ← theDatasetInputs file
        pure (some (program.loadedDatasets inputs, mkApp2 (mkConst ``Program.loadedDatasets) original (mkConst file)))
      else do
        let inputs ← theInputs file
        pure (some (program.loaded inputs, mkApp2 (mkConst ``Program.loaded) original (mkConst file)))
  let mut lines := #[]
  for (label, _) in program.results, i in [0:program.results.length] do
    let line (kind : String) (j : Json) := (label, Json.mkObj [(kind, j)])
    -- Keep the original theorem whenever the plain program settles this
    -- result. Only a blocked load can select the explicit input program.
    -- A candidate may decline an oversized scalar. The proof below still
    -- uses the unmodified mathematical answer and the original host theorem.
    let plain := program.candidate depth i
    let (outcome, p, withInputs) := match plain, supplied with
      | .unknown "urn:ebo:std:rdf#load", some (loaded, loadedExpr) =>
        (loaded.candidate depth i, loadedExpr, true)
      | _, _ => (plain, original, false)
    let (shown, quoted) := match outcome with
      | .limit => (line "limit" depth, none)
      | .unknown what => (line "unknown" what, none)
      | .failed why =>
        (line "failed" why, some (mkApp (mkConst ``Outcome.failed) (toExpr why)))
      | .ok v => (line "answer" (v.render sites), v.quoted.map (mkApp (mkConst ``Outcome.ok) ·))
    let some quoted := quoted | lines := lines.push shown; continue
    let proof := if withInputs then Json.mkObj [("proved", true), ("fileInputs", true)]
      else Json.mkObj [("proved", true)]
    let paths := match outcome with
      | .ok v => v.blankPaths []
      | _ => []
    let proof := if paths.isEmpty then proof else
      proof.mergeObj (Json.mkObj [("blankPaths", Json.arr paths.toArray)])
    lines := lines.push (shown.1, shown.2.mergeObj proof)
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

elab "#answers " id:ident : command => do
  let name ← liftCoreM <| realizeGlobalConstNoOverloadWithInfo id
  reportAnswers name none

elab "#answers_with_inputs " id:ident files:ident : command => do
  let name ← liftCoreM <| realizeGlobalConstNoOverloadWithInfo id
  let inputs ← liftCoreM <| realizeGlobalConstNoOverloadWithInfo files
  reportAnswers name (some inputs)

elab "#answers_with_datasets " id:ident files:ident : command => do
  let name ← liftCoreM <| realizeGlobalConstNoOverloadWithInfo id
  let inputs ← liftCoreM <| realizeGlobalConstNoOverloadWithInfo files
  reportAnswers name (some inputs) true

end Ebo
