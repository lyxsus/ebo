/-
SHACL node shapes with node, class and predicate targets on direct paths. A
schema is checked in its entirety before its targets are considered.
Only the Boolean conforms observation is modeled here.
-/
import Ebo.GraphComparison
import Ebo.Inventory
import Ebo.Lexical
import Ebo.Relations

namespace Ebo.Rdf

namespace Cardinality

private def sh (word : String) := "http://www.w3.org/ns/shacl#" ++ word
private def typeIRI := "http://www.w3.org/1999/02/22-rdf-syntax-ns#type"

def objects (g : Graph) (s : Term) (p : String) : List Term :=
  (g.filterMap fun t => if t.s = s ∧ t.p = p then some t.o else none).eraseDups

def bound : List Term → Option (Option Nat)
  | [] => some none
  | [.literal (.typed x dt)] => do
    guard (dt = xsd "integer")
    let digits := match x.data with
      | '+' :: ds => ds
      | '-' :: ds => if ds.all (· == '0') then ds else []
      | ds => ds
    guard (!digits.isEmpty && digits.all Char.isDigit && decide (digits.length ≤ 19))
    return some (digits.foldl (fun n c => 10 * n + (c.toNat - 48)) 0)
  | _ => none

private def subClassIRI := "http://www.w3.org/2000/01/rdf-schema#subClassOf"

/-- Inverse of rdf:type followed by zero or more rdfs:subClassOf
steps. Include the requested class itself even without a subclass edge.
A repeated route to the same class never creates another focus. -/
private def instances (data : Graph) (cls : String) : Option (List Term) := do
  let parents := data.filterMap fun t =>
    if t.p = subClassIRI then some (t.o, t.s) else none
  guard (parents.length ≤ 128)
  let start := Term.iri cls
  let classes ← Relationship.explore parents (parents.length + 1) [start] [start] [start]
  return (data.filterMap fun t =>
    if t.p = typeIRI ∧ t.o ∈ classes then some t.s else none).eraseDups

private def iris (terms : List Term) : Option (List String) :=
  terms.mapM fun
    | .iri s => some s
    | _ => none

private def singleIri (terms : List Term) (allowed : List String) : Option (Option String) :=
  match terms with
  | [] => some none
  | [.iri id] => if allowed.contains id then some (some id) else none
  | _ => none

private def kinds := ["IRI", "BlankNode", "Literal", "BlankNodeOrIRI",
  "BlankNodeOrLiteral", "IRIOrLiteral"].map sh

private def kindMatches (k : String) : Term → Bool
  | .iri _ => k == sh "IRI" || k == sh "BlankNodeOrIRI" || k == sh "IRIOrLiteral"
  | .blank _ => k == sh "BlankNode" || k == sh "BlankNodeOrIRI" || k == sh "BlankNodeOrLiteral"
  | .literal _ => k == sh "Literal" || k == sh "BlankNodeOrLiteral" || k == sh "IRIOrLiteral"
  | .quoted .. => false

private def datatypes :=
  ["string", "boolean", "integer", "decimal", "float", "double", "int", "long", "short",
    "byte", "unsignedInt", "unsignedLong", "unsignedShort", "unsignedByte",
    "positiveInteger", "negativeInteger", "nonNegativeInteger", "nonPositiveInteger"].map xsd ++
    [Inventory.langDatatype none, Inventory.langDatatype (some .ltr)]

private def typeMatches (dt : String) : Term → Bool
  | .literal (.typed s d) => dt == d && Lexical.typed s d
  | .literal (.tagged _ _ dir) => dt == Inventory.langDatatype dir
  | _ => false

private def rdfKey (word : String) := "http://www.w3.org/1999/02/22-rdf-syntax-ns#" ++ word

/-- Read exactly one rdf:first and one rdf:rest per cell. A cycle
cannot reach rdf:nil before the budget expires. Keep repeated items,
since two successful occurrences must fail an exclusive choice. -/
private def collection (schema : Graph) : Nat → Term → Option (List Term × List Term)
  | 0, _ => none
  | n + 1, head => do
    if head = .iri (rdfKey "nil") then return ([], [])
    guard head.resource
    let [item] := objects schema head (rdfKey "first") | none
    let [next] := objects schema head (rdfKey "rest") | none
    let (cells, items) ← collection schema n next
    return (head :: cells, item :: items)

private def allowedValues (schema : Graph) (id : Term) :
    Option (List Term × Option (List Term)) := do
  match objects schema id (sh "in") with
  | [] => return ([], none)
  | [head] =>
    let (cells, values) ← collection schema 33 head
    return (cells, some values)
  | _ => none

structure Check where
  classes : List (List Term)
  kind : Option String
  datatype : Option String
  permitted : Option (List Term)

def Check.matchesValue (c : Check) (v : Term) : Bool :=
  c.classes.all (fun members => members.contains v) &&
    (c.kind.map fun k => kindMatches k v).getD true &&
    (c.datatype.map fun dt => typeMatches dt v).getD true &&
    (c.permitted.map fun values => values.contains v).getD true

private def checkOf (data schema : Graph) (id : Term) : Option Check := do
  guard id.resource
  let classes ← iris (objects schema id (sh "class"))
  let members ← classes.mapM (instances data)
  let kind ← singleIri (objects schema id (sh "nodeKind")) kinds
  let datatype ← singleIri (objects schema id (sh "datatype")) datatypes
  let (_, allowed) ← allowedValues schema id
  return ⟨members, kind, datatype, allowed⟩

structure Qualified where
  own : Check
  excluded : List Check
  lo : Nat
  hi : Option Nat

def Qualified.accepts (q : Qualified) (v : Term) : Bool :=
  q.own.matchesValue v && !(q.excluded.any fun other => other.matchesValue v)

def Qualified.holds (q : Qualified) (values : List Term) : Bool :=
  let count := (values.filter q.accepts).length
  decide (q.lo ≤ count) && (q.hi.map fun h => decide (count ≤ h)).getD true

theorem Qualified.excludes_sibling {q : Qualified} {v : Term} {other : Check}
    (sibling : other ∈ q.excluded) (passes : other.matchesValue v = true) :
    q.accepts v = false := by
  have hit : (q.excluded.any fun c => c.matchesValue v) = true :=
    List.any_eq_true.mpr ⟨other, sibling, passes⟩
  simp [Qualified.accepts, hit]

theorem Qualified.min_witnesses {q : Qualified} {values : List Term}
    (ok : q.holds values = true) : q.lo ≤ (values.filter q.accepts).length := by
  simp only [Qualified.holds, Bool.and_eq_true, decide_eq_true_eq] at ok
  exact ok.1

private def disjointFlag : List Term → Option Bool
  | [] => some false
  | [.literal (.typed s dt)] => do
    guard (dt = xsd "boolean")
    match s with
    | "true" | "1" => some true
    | "false" | "0" => some false
    | _ => none
  | _ => none

/-- Siblings come from every parent declaring this property. Having the
same path, or just appearing in the same schema, does not suffice. -/
private def siblings (schema : Graph) (id own : Term) : List Term :=
  let parents := schema.filterMap fun t =>
    if t.p = sh "property" ∧ t.o = id then some t.s else none
  let props := parents.flatMap fun s => objects schema s (sh "property")
  let children := props.flatMap fun p => objects schema p (sh "qualifiedValueShape")
  (children.filter fun t => decide (t ≠ own)).eraseDups

private def qualified (data schema : Graph) (id : Term) : Option (Option Qualified) := do
  let shapes := objects schema id (sh "qualifiedValueShape")
  let flag := objects schema id (sh "qualifiedValueShapesDisjoint")
  let low ← bound (objects schema id (sh "qualifiedMinCount"))
  let high ← bound (objects schema id (sh "qualifiedMaxCount"))
  if shapes.isEmpty && flag.isEmpty && low.isNone && high.isNone then return none
  let [child] := shapes | none
  guard (low.isSome || high.isSome)
  let disjoint ← disjointFlag flag
  let own ← checkOf data schema child
  let others := if disjoint then siblings schema id child else []
  guard (others.length ≤ 8)
  let excluded ← others.mapM (checkOf data schema)
  return some ⟨own, excluded, low.getD 0, high⟩

structure Constraint where
  source : Term
  path : String
  lo : Nat
  hi : Option Nat
  required : List Term
  condition : Check
  narrow : Option Qualified

def Constraint.holds (data : Graph) (focus : Term) (c : Constraint) : Bool :=
  let vs := objects data focus c.path
  decide (c.lo ≤ vs.length) &&
    (((c.hi.map fun high => decide (vs.length ≤ high)).getD true &&
       c.required.all (fun v => vs.contains v)) &&
     (vs.all c.condition.matchesValue &&
       (c.narrow.map fun q => q.holds vs).getD true))

theorem Constraint.minimum {data : Graph} {focus : Term} {c : Constraint}
    (ok : c.holds data focus = true) : c.lo ≤ (objects data focus c.path).length := by
  simp only [Constraint.holds, Bool.and_eq_true, decide_eq_true_eq] at ok
  exact ok.1

theorem Constraint.required_mem {data : Graph} {focus v : Term} {c : Constraint}
    (ok : c.holds data focus = true) (needed : v ∈ c.required) :
    v ∈ objects data focus c.path := by
  simp only [Constraint.holds, Bool.and_eq_true, List.all_eq_true] at ok
  simpa using ok.2.1.2 v needed

private def property (data schema : Graph) (id : Term) : Option Constraint := do
  guard id.resource
  let [.iri path] := objects schema id (sh "path") | none
  let low ← bound (objects schema id (sh "minCount"))
  let high ← bound (objects schema id (sh "maxCount"))
  let required := objects schema id (sh "hasValue")
  let check ← checkOf data schema id
  let narrow ← qualified data schema id
  return ⟨id, path, low.getD 0, high, required, check, narrow⟩

structure Branch where
  source : Term
  condition : Check
  rules : List Constraint

def Branch.holds (data : Graph) (focus : Term) (b : Branch) : Bool :=
  b.condition.matchesValue focus && b.rules.all (Constraint.holds data focus)

private def branch (data schema : Graph) (id : Term) : Option Branch := do
  let condition ← checkOf data schema id
  let rules ← (objects schema id (sh "property")).mapM (property data schema)
  return ⟨id, condition, rules⟩

inductive Combination where
  | allOf | anyOf | exactlyOne | noneOf

def Combination.accepts (op : Combination) (answers : List Bool) : Bool :=
  match op with
  | .allOf => answers.all id
  | .anyOf => answers.any id
  | .exactlyOne => (answers.filter id).length == 1
  | .noneOf => !(answers.any id)

theorem double_match_fails (rest : List Bool) :
    Combination.exactlyOne.accepts (true :: true :: rest) = false := by
  simp [Combination.accepts]

structure Choice where
  op : Combination
  branches : List Branch

def Choice.holds (data : Graph) (focus : Term) (c : Choice) : Bool :=
  c.op.accepts (c.branches.map (Branch.holds data focus))

private structure Group where
  parent : Term
  op : Combination
  cells : List Term
  children : List Term

private def groupsOf (schema : Graph) (s : Term) : Option (List Group) := do
  let all ← (schema.filter fun t => decide (t.s = s) &&
    ["node", "not", "and", "or", "xone"].any (fun key => sh key == t.p)).mapM
    fun t => do
      if t.p = sh "node" then return (⟨s, .allOf, [], [t.o]⟩ : Group)
      if t.p = sh "not" then return ⟨s, .noneOf, [], [t.o]⟩
      let (cells, children) ← collection schema 17 t.o
      let op : Combination :=
        if t.p = sh "and" then .allOf else if t.p = sh "or" then .anyOf else .exactlyOne
      return ⟨s, op, cells, children⟩
  return all

structure Plan where
  targets : List Term
  direct : Branch
  choices : List Choice

def Plan.passes (data : Graph) (p : Plan) (focus : Term) : Bool :=
  p.direct.holds data focus && p.choices.all (Choice.holds data focus)

def Plan.work (p : Plan) : Nat :=
  let nested := (p.choices.flatMap (·.branches)).map fun b => 1 + b.rules.length
  p.targets.length * (1 + p.direct.rules.length + nested.sum)

private def targetsOf (data schema : Graph) (s : Term) : Option (List Term) := do
  let listed := objects schema s (sh "targetNode")
  guard (listed.all fun | .iri _ | .literal _ => true | _ => false)
  let classes ← iris (objects schema s (sh "targetClass"))
  let members ← classes.mapM (instances data)
  let sources ← iris (objects schema s (sh "targetSubjectsOf"))
  let dest ← iris (objects schema s (sh "targetObjectsOf"))
  let subjects := data.filterMap fun t => if sources.contains t.p then some t.s else none
  let endpoints := data.filterMap fun t => if dest.contains t.p then some t.o else none
  return (listed ++ members.flatten ++ subjects ++ endpoints).eraseDups

def compile (data schema : Graph) : Option (List Plan) := do
  guard (data.length ≤ 4096 ∧ schema.length ≤ 128)
  -- Raw graph assumptions must not mask repeated singleton or list arcs.
  guard schema.Nodup
  let queries := (schema.filter fun t => t.p == sh "class" || t.p == sh "targetClass").length
  guard (queries * data.length ≤ 8192)
  let targets := [sh "targetNode", sh "targetClass", sh "targetSubjectsOf", sh "targetObjectsOf"]
  let targeted := (schema.filterMap fun t => if t.p ∈ targets then some t.s else none).eraseDups
  let declared := schema.filterMap fun t =>
    if t.p = typeIRI ∧ t.o = .iri (sh "NodeShape") then some t.s else none
  let candidates := (targeted ++ declared).eraseDups
  let groups := (← candidates.mapM (groupsOf schema)).flatten
  let branches := (groups.flatMap (·.children)).eraseDups
  guard (branches.all Term.resource && decide (groups.length ≤ 16 ∧ branches.length ≤ 32))
  let properties := ((candidates ++ branches).flatMap fun s => objects schema s (sh "property")).eraseDups
  let children := (properties.flatMap fun p => objects schema p (sh "qualifiedValueShape")).eraseDups
  -- A type declaration on a referenced child does not select a focus.
  -- A separate target on the same child still stays open.
  let nodes := candidates.filter fun n =>
    targeted.contains n || (!branches.contains n && !children.contains n)
  let shapeIds := nodes ++ branches ++ properties ++ children
  let sets ← shapeIds.mapM (allowedValues schema)
  let cells := ((groups.flatMap (·.cells)) ++ sets.flatMap (·.1)).eraseDups
  -- The admitted roles form an acyclic schema. Shared children and
  -- shared RDF list tails are valid. A node cannot play two roles.
  guard (shapeIds.eraseDups.length = shapeIds.length)
  guard (shapeIds.all fun s => s.resource && !cells.contains s)
  guard (children.isEmpty || decide (data.length ≤ 512 ∧ properties.length ≤ 16))
  let simple := [sh "class", sh "nodeKind", sh "datatype", sh "in"]
  -- Unknown predicates, disconnected statements and other constraints
  -- leave the whole schema open before any focus can be accepted.
  guard (schema.all fun t =>
    let typed := t.p == typeIRI && decide (t.o = .iri (sh "NodeShape"))
    if nodes.contains t.s then
      typed || targets.contains t.p || simple.contains t.p ||
      [sh "property", sh "xone", sh "or", sh "and", sh "not", sh "node"].contains t.p
    else if branches.contains t.s then typed || t.p == sh "property" || simple.contains t.p
    else if cells.contains t.s then t.p == rdfKey "first" || t.p == rdfKey "rest"
    else if children.contains t.s then typed || simple.contains t.p
    else properties.contains t.s &&
      ((t.p == typeIRI && decide (t.o = .iri (sh "PropertyShape"))) ||
       simple.contains t.p ||
       [sh "path", sh "minCount", sh "maxCount", sh "hasValue",
        sh "qualifiedValueShape", sh "qualifiedMinCount", sh "qualifiedMaxCount",
        sh "qualifiedValueShapesDisjoint"].contains t.p))
  nodes.mapM fun s => do
    let targets ← targetsOf data schema s
    guard (targets.length ≤ 4096)
    let direct ← branch data schema s
    let choices ← (groups.filter fun g => decide (g.parent = s)).mapM fun g => do
      let alternatives ← g.children.mapM (branch data schema)
      return (⟨g.op, alternatives⟩ : Choice)
    return ⟨targets, direct, choices⟩

/-- Keep a failing focus attached to its selecting shape. Several
violations can have this same pair. This is not a count of issues. -/
def Rejected (data : Graph) (plans : List Plan) (shape focus : Term) : Prop :=
  ∃ p ∈ plans, p.direct.source = shape ∧ focus ∈ p.targets ∧ p.passes data focus = false

/-- A failure in a direct property is sufficient. Failure inside one
alternative of a disjunction alone would be insufficient. -/
def DirectFailure (data : Graph) (plans : List Plan) (shape propertyId focus : Term) : Prop :=
  ∃ p ∈ plans, p.direct.source = shape ∧ focus ∈ p.targets ∧
    ∃ c ∈ p.direct.rules, c.source = propertyId ∧ c.holds data focus = false

theorem DirectFailure.rejects {data : Graph} {plans : List Plan} {shape propertyId focus : Term}
    (bad : DirectFailure data plans shape propertyId focus) :
    Rejected data plans shape focus := by
  obtain ⟨p, hp, source, selected, c, hc, _, failed⟩ := bad
  refine ⟨p, hp, source, selected, ?_⟩
  cases ok : p.passes data focus with
  | false => rfl
  | true =>
    simp only [Plan.passes, Branch.holds, Bool.and_eq_true, List.all_eq_true] at ok
    have good := ok.1.2 c hc
    rw [failed] at good
    contradiction

def allPass (data : Graph) (plans : List Plan) : Bool :=
  plans.all fun p => p.targets.all (p.passes data)

theorem allPass_iff (data : Graph) (plans : List Plan) :
    allPass data plans = true ↔ ¬ ∃ shape focus, Rejected data plans shape focus := by
  simp only [allPass, List.all_eq_true]
  constructor
  · rintro ok ⟨_, focus, p, hp, _, selected, bad⟩
    have good := ok p hp focus selected
    rw [bad] at good
    contradiction
  · intro noneRejected p hp focus selected
    cases h : p.passes data focus with
    | true => rfl
    | false => exact False.elim (noneRejected ⟨p.direct.source, focus, p, hp, rfl, selected, h⟩)

def conforms (data schema : Graph) : Reply :=
  match compile data schema with
  | none => .ask
  | some plans =>
    let work := (plans.map Plan.work).sum
    if data.length ≤ 4096 ∧ work * (1 + data.length) ≤ 1048576 then
      .value (.bool (allPass data plans))
    else .ask

end Cardinality
end Ebo.Rdf
