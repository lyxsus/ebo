import Ebo.Match
import Ebo.Value

/-! The rules of Ebo's `subclass`, `rdfsClosure` and `owlRL` profiles, as
`ebo-runtime/src/reason/rules.ebo` writes them, and their closure on a graph. -/

namespace Ebo.Infer

/-- A rule of a profile. A clash has no head. -/
structure Rule where
  body : List (Part × Part × Part)
  head : Option (Part × Part × Part)

def v := Part.var
def rdf (n : String) := Part.name ("http://www.w3.org/1999/02/22-rdf-syntax-ns#" ++ n)
def rdfs (n : String) := Part.name ("http://www.w3.org/2000/01/rdf-schema#" ++ n)
def owl (n : String) := Part.name ("http://www.w3.org/2002/07/owl#" ++ n)

def subclass : List Rule :=
  [
    -- rdfs9
    ⟨[(v "x", rdf "type", v "y"), (v "y", rdfs "subClassOf", v "z")], some (v "x", rdf "type", v "z")⟩
  ]

def rdfsClosure : List Rule := subclass ++
  [
    -- rdfs2
    ⟨[(v "p", rdfs "domain", v "c"), (v "x", v "p", v "y")], some (v "x", rdf "type", v "c")⟩,
    -- rdfs3
    ⟨[(v "p", rdfs "range", v "c"), (v "x", v "p", v "y")], some (v "y", rdf "type", v "c")⟩,
    -- rdfs5
    ⟨[(v "x", rdfs "subPropertyOf", v "y"), (v "y", rdfs "subPropertyOf", v "z")], some (v "x", rdfs "subPropertyOf", v "z")⟩,
    -- rdfs7
    ⟨[(v "p", rdfs "subPropertyOf", v "q"), (v "x", v "p", v "y")], some (v "x", v "q", v "y")⟩,
    -- rdfs11
    ⟨[(v "x", rdfs "subClassOf", v "y"), (v "y", rdfs "subClassOf", v "z")], some (v "x", rdfs "subClassOf", v "z")⟩
  ]

def owlRL : List Rule := rdfsClosure ++
  [
    -- eq-ref
    ⟨[(v "x", v "p", v "y")], some (v "x", owl "sameAs", v "x")⟩,
    -- eq-ref
    ⟨[(v "x", v "p", v "y")], some (v "p", owl "sameAs", v "p")⟩,
    -- eq-ref
    ⟨[(v "x", v "p", v "y")], some (v "y", owl "sameAs", v "y")⟩,
    -- eq-sym
    ⟨[(v "x", owl "sameAs", v "y")], some (v "y", owl "sameAs", v "x")⟩,
    -- eq-trans
    ⟨[(v "x", owl "sameAs", v "y"), (v "y", owl "sameAs", v "z")], some (v "x", owl "sameAs", v "z")⟩,
    -- eq-rep-s
    ⟨[(v "x", owl "sameAs", v "z"), (v "x", v "p", v "y")], some (v "z", v "p", v "y")⟩,
    -- eq-rep-p
    ⟨[(v "p", owl "sameAs", v "q"), (v "x", v "p", v "y")], some (v "x", v "q", v "y")⟩,
    -- eq-rep-o
    ⟨[(v "y", owl "sameAs", v "z"), (v "x", v "p", v "y")], some (v "x", v "p", v "z")⟩,
    -- scm-eqc1
    ⟨[(v "x", owl "equivalentClass", v "y")], some (v "x", rdfs "subClassOf", v "y")⟩,
    -- scm-eqc1
    ⟨[(v "x", owl "equivalentClass", v "y")], some (v "y", rdfs "subClassOf", v "x")⟩,
    -- scm-eqc2
    ⟨[(v "x", rdfs "subClassOf", v "y"), (v "y", rdfs "subClassOf", v "x")], some (v "x", owl "equivalentClass", v "y")⟩,
    -- scm-eqp1
    ⟨[(v "x", owl "equivalentProperty", v "y")], some (v "x", rdfs "subPropertyOf", v "y")⟩,
    -- scm-eqp1
    ⟨[(v "x", owl "equivalentProperty", v "y")], some (v "y", rdfs "subPropertyOf", v "x")⟩,
    -- scm-eqp2
    ⟨[(v "x", rdfs "subPropertyOf", v "y"), (v "y", rdfs "subPropertyOf", v "x")], some (v "x", owl "equivalentProperty", v "y")⟩,
    -- scm-dom1
    ⟨[(v "p", rdfs "domain", v "x"), (v "x", rdfs "subClassOf", v "y")], some (v "p", rdfs "domain", v "y")⟩,
    -- scm-dom2
    ⟨[(v "p", rdfs "subPropertyOf", v "q"), (v "q", rdfs "domain", v "c")], some (v "p", rdfs "domain", v "c")⟩,
    -- scm-rng1
    ⟨[(v "p", rdfs "range", v "x"), (v "x", rdfs "subClassOf", v "y")], some (v "p", rdfs "range", v "y")⟩,
    -- scm-rng2
    ⟨[(v "p", rdfs "subPropertyOf", v "q"), (v "q", rdfs "range", v "c")], some (v "p", rdfs "range", v "c")⟩,
    -- prp-inv1
    ⟨[(v "p", owl "inverseOf", v "q"), (v "x", v "p", v "y")], some (v "y", v "q", v "x")⟩,
    -- prp-inv2
    ⟨[(v "p", owl "inverseOf", v "q"), (v "x", v "q", v "y")], some (v "y", v "p", v "x")⟩,
    -- prp-symp
    ⟨[(v "p", rdf "type", owl "SymmetricProperty"), (v "x", v "p", v "y")], some (v "y", v "p", v "x")⟩,
    -- prp-trp
    ⟨[(v "p", rdf "type", owl "TransitiveProperty"), (v "x", v "p", v "y"), (v "y", v "p", v "z")], some (v "x", v "p", v "z")⟩,
    -- prp-fp
    ⟨[(v "p", rdf "type", owl "FunctionalProperty"), (v "x", v "p", v "y"), (v "x", v "p", v "z")], some (v "y", owl "sameAs", v "z")⟩,
    -- prp-ifp
    ⟨[(v "p", rdf "type", owl "InverseFunctionalProperty"), (v "x", v "p", v "y"), (v "z", v "p", v "y")], some (v "x", owl "sameAs", v "z")⟩,
    -- cls-svf1
    ⟨[(v "c", owl "onProperty", v "p"), (v "c", owl "someValuesFrom", v "z"), (v "x", v "p", v "y"), (v "y", rdf "type", v "z")], some (v "x", rdf "type", v "c")⟩,
    -- cls-svf2
    ⟨[(v "c", owl "onProperty", v "p"), (v "c", owl "someValuesFrom", owl "Thing"), (v "x", v "p", v "y")], some (v "x", rdf "type", v "c")⟩,
    -- cls-avf
    ⟨[(v "c", owl "onProperty", v "p"), (v "c", owl "allValuesFrom", v "z"), (v "x", rdf "type", v "c"), (v "x", v "p", v "y")], some (v "y", rdf "type", v "z")⟩,
    -- cls-hv1
    ⟨[(v "c", owl "onProperty", v "p"), (v "c", owl "hasValue", v "y"), (v "x", rdf "type", v "c")], some (v "x", v "p", v "y")⟩,
    -- cls-hv2
    ⟨[(v "c", owl "onProperty", v "p"), (v "c", owl "hasValue", v "y"), (v "x", v "p", v "y")], some (v "x", rdf "type", v "c")⟩,
    -- eq-diff1
    ⟨[(v "x", owl "differentFrom", v "y"), (v "x", owl "sameAs", v "y")], none⟩,
    -- cax-dw
    ⟨[(v "y", owl "disjointWith", v "z"), (v "x", rdf "type", v "y"), (v "x", rdf "type", v "z")], none⟩,
    -- cls-com
    ⟨[(v "y", owl "complementOf", v "z"), (v "x", rdf "type", v "y"), (v "x", rdf "type", v "z")], none⟩,
    -- cls-nothing2
    ⟨[(v "x", rdf "type", owl "Nothing")], none⟩,
    -- prp-irp
    ⟨[(v "p", rdf "type", owl "IrreflexiveProperty"), (v "x", v "p", v "x")], none⟩,
    -- prp-asyp
    ⟨[(v "p", rdf "type", owl "AsymmetricProperty"), (v "x", v "p", v "y"), (v "y", v "p", v "x")], none⟩,
    -- prp-pdw
    ⟨[(v "p", owl "propertyDisjointWith", v "q"), (v "x", v "p", v "y"), (v "x", v "q", v "y")], none⟩
  ]

abbrev Binding := List (String × Rdf.Term)

def unify (p : Part) (t : Rdf.Term) (b : Binding) : Option Binding :=
  match p with
  | .name n => bif decide (t = .iri n) then some b else none
  | .var x => match b.lookup x with
    | some u => bif decide (u = t) then some b else none
    | none => some ((x, t) :: b)

def match3 (a : Part × Part × Part) (f : Rdf.Triple) (b : Binding) : Option Binding :=
  ((unify a.1 f.s b).bind (unify a.2.1 (.iri f.p))).bind (unify a.2.2 f.o)

/-- All ways the facts satisfy the body, with a bound on the work. -/
def joins (facts : List Rdf.Triple) :
    List (Part × Part × Part) → List Binding → Nat → Option (List Binding × Nat)
  | [], bs, work => some (bs, work)
  | a :: rest, bs, work =>
    let work := work + bs.length * (1 + facts.length)
    bif decide (work ≤ 1000000) then
      joins facts rest (bs.flatMap fun b => facts.filterMap (match3 a · b)) work
    else none

def term (b : Binding) : Part → Option Rdf.Term
  | .name n => some (.iri n)
  | .var x => b.lookup x

/-- The triple that a head makes. Ebo keeps it only if the subject is an IRI or a blank
node and the predicate is an IRI. -/
def conclusion (b : Binding) (head : Part × Part × Part) : Option Rdf.Triple :=
  match term b head.1, term b head.2.1, term b head.2.2 with
  | some (.iri s), some (.iri p), some o => some ⟨.iri s, p, o⟩
  | some (.blank s), some (.iri p), some o => some ⟨.blank s, p, o⟩
  | _, _, _ => none

inductive Step where
  | new (triples : List Rdf.Triple) (work : Nat)
  | clash
  | unknown

/-- One round: every rule on the same facts. -/
def conclude (facts : List Rdf.Triple) : List Rule → List Rdf.Triple → Nat → Step
  | [], new, work => .new new work
  | r :: rest, new, work => match joins facts r.body [[]] work with
    | none => .unknown
    | some (bs, work) => match r.head with
      | none => bif bs.isEmpty then conclude facts rest new work else .clash
      | some head =>
        let new := bs.foldl (fun new b => match conclusion b head with
          | some t => bif facts.contains t || new.contains t then new else new ++ [t]
          | none => new) new
        conclude facts rest new work

/-- Apply the rules until nothing new appears. No answer if the work is large. -/
def closure (rules : List Rule) : Nat → List Rdf.Triple → Nat → Reply ⊕ List Rdf.Triple
  | 0, _, _ => .inl .ask
  | rounds + 1, facts, work => match conclude facts rules [] work with
    | .unknown => .inl .ask
    | .clash => .inl (.fails "inconsistent owlRL view")
    | .new new work =>
      bif new.isEmpty then .inr facts
      else bif decide (facts.length + new.length > 4096) then .inl .ask
      else closure rules rounds (facts ++ new) work

end Ebo.Infer
