/-
From the graph of a program to its `Expr`.

`reflect(src, code: true)` describes a program as an RDF graph. This file says
which graph a syntax tree stands for (`Node.facts`), how to read the tree back
from such a graph (`read`) and what a tree means (`decode`). A Lean file that
`ebo proof lean` writes carries the tree, and Lean's kernel computes `decode` on
it and compares the result with the program in the file. So nothing depends on
`translate.ebo`, which writes both.

What stays trusted is the parser, and the linker for names that come from
another file, from the standard library or from an `...` in the same scope.
`lexical` checks every other name against the text.
-/
import Ebo.Program

namespace Ebo.Syntax
open Ebo.Rdf (Literal Term Triple Graph xsd)

/-- What a name leads to. -/
inductive Link where
  | none
  /-- The node that declares it. -/
  | node (index : Nat)
  | standard (iri : String)
  | iri (iri : String)
  deriving DecidableEq, Repr

inductive Node where
  | mk (index : Nat) (kind text : String) (link : Link) (member : String)
    (value : Option Literal) (pub : Bool) (children : List Node)
  deriving Repr

instance : Inhabited Node := ⟨.mk 0 "" "" .none "" none false []⟩

namespace Node
def index : Node → Nat | .mk i .. => i
def kind : Node → String | .mk _ k .. => k
def text : Node → String | .mk _ _ t .. => t
def link : Node → Link | .mk _ _ _ l .. => l
def member : Node → String | .mk _ _ _ _ m .. => m
def value : Node → Option Literal | .mk _ _ _ _ _ v .. => v
def pub : Node → Bool | .mk _ _ _ _ _ _ p _ => p
def children : Node → List Node | .mk _ _ _ _ _ _ _ cs => cs
end Node

/-- A node as a program file writes it. -/
def node (index : Nat) (kind : String) (text := "") (children : List Node := [])
    (link : Link := .none) (member := "") (value : Option Literal := none) (pub := false) : Node :=
  .mk index kind text link member value pub children

mutual
/-- A node and everything below it, in the order of the source. -/
def Node.all : Node → List Node
  | .mk i k t l m v p cs => .mk i k t l m v p cs :: allOf cs
def allOf : List Node → List Node
  | [] => []
  | n :: rest => n.all ++ allOf rest
end

/-! ## The graph of a tree -/

def space : String := "urn:ebo:syntax:"

/-- What a node says about itself. `name` gives the IRI of a node. -/
def Node.own (name : Nat → String) (n : Node) : Graph :=
  let say (p : String) (o : Term) : Triple := ⟨.iri (name n.index), space ++ p, o⟩
  let words (p s : String) := if s = "" then [] else
    [say p (.literal (.typed s (xsd "string")))]
  [say "kind" (.iri (space ++ n.kind)),
    say "index" (.literal (.typed (toString n.index) (xsd "integer")))] ++
  n.children.map (fun c => say "child" (.iri (name c.index))) ++
  (if n.pub then [say "public" (.literal (.typed "true" (xsd "boolean")))] else []) ++
  words "text" n.text ++
  (match n.value with | some v => [say "value" (.literal v)] | none => []) ++
  (match n.link with
    | .node i => [say "target" (.iri (name i))]
    | .standard s => [say "target" (.iri s)]
    | .iri s => [say "iri" (.iri s)]
    | .none => []) ++
  words "member" n.member

/-- The RDF graph of a tree, or of the trees of several files. -/
def facts (name : Nat → String) (files : List Node) : Graph := (allOf files).flatMap (·.own name)

/-- The IRI of a node. `digest` is a hash of the whole program. -/
def nameOf (digest : String) (i : Nat) : String := space ++ digest ++ ":" ++ toString i

/-- The triples as N-Triples, with a digest left out of the names of nodes. -/
def lines (files : List Node) : List String :=
  (facts (nameOf "program") files).map fun t =>
    s!"{t.s.text} <{t.p}> {t.o.text} ."

/-! ## Words -/

/-- Split at a character. -/
def splitAt (c : Char) (s : String) : List String :=
  go s.data []
where
  go : List Char → List Char → List String
    | [], word => [⟨word.reverse⟩]
    | d :: rest, word => if d = c then ⟨word.reverse⟩ :: go rest [] else go rest (d :: word)

def words (s : String) : List String := splitAt ' ' s

/-- The parts of a path such as `a::b`. -/
def path (s : String) : List String := (splitAt ':' s).filter (· ≠ "")

/-- The name that a node declares. -/
def Node.name (n : Node) : String :=
  let ws := words n.text
  match n.kind, ws with
  | "Generator", _ :: w :: _ => w
  | _, w :: _ => w
  | _, [] => ""

def starts (s : String) (c : Char) : Bool := match s.data with
  | d :: _ => d == c
  | [] => false

def ends (s tail : String) : Bool := s.data.reverse.take tail.data.length == tail.data.reverse

def digits (s : String) : Option Int :=
  if s.data ≠ [] ∧ s.data.all (fun c => decide ('0' ≤ c ∧ c ≤ '9')) then
    some (s.data.foldl (fun n c => 10 * n + (c.toNat - 48)) 0 : Nat)
  else none

/-! ## Arguments -/

/-- Put arguments in the order of the parameters. A label names a parameter. An
argument without one is for the parameter at the same place. There is an answer
only if each parameter gets exactly one argument. -/
def arrange {α : Type} (names : List String) (args : List (Option String × α)) :
    Option (List α) :=
  if names.length = args.length then
    names.zipIdx.mapM fun (name, i) =>
      match args.zipIdx.filter fun a => fits name i a with
      | [((_, a), _)] => some a
      | _ => none
  else none
where
  fits (name : String) (i : Nat) : (Option String × α) × Nat → Bool
    | ((some l, _), _) => l == name
    | ((none, _), k) => k == i

/-- Insert by name. Ebo keeps the fields of a record in this order. -/
def place {α : Type} (f : String × α) : List (String × α) → List (String × α)
  | [] => [f]
  | g :: rest => if f.1 < g.1 then f :: g :: rest else g :: place f rest
def byName {α : Type} (fs : List (String × α)) : List (String × α) := fs.foldr place []

/-! ## Decoding -/

/-- What a name can lead to: the files, and the definitions with the names of
their first parameters. -/
structure Context where
  files : List Nat
  definitions : List (Nat × List String)
  /-- Each linked resource shares a blank scope across all of its graphs. -/
  graphs : List (Nat × Rdf.Dataset)
  aliases : List (Nat × Nat)
  publicNames : List (Nat × List (String × Nat))
  base : Option String
  implicitMath : Bool

def other (sub : List Expr) (n : Node) : Expr := .other n.kind n.text sub

def members (e : Expr) (p : String) : Expr := (path p).foldl .member e

/-- The vocabulary that `:: = <…>` declares, in a single source file. -/
def defaultBase (files : List Node) : Option String :=
  let declared := ((allOf files).filter (·.kind = "Namespace")).filterMap fun n =>
    match n.text.data with
    | ':' :: ':' :: ' ' :: '=' :: ' ' :: '<' :: rest => some ⟨rest.takeWhile (· != '>')⟩
    | _ => none
  match files, declared with
  | [_], [b] => some b
  | _, _ => none

/-- `e::a::b`, where the names may also be predicates. -/
def steps (base : Option String) (e : Expr) (p : String) : Expr :=
  (path p).foldl (init := e) fun e name => match base with
    | some b => .step e name (b ++ name)
    | none => .member e name

def literal (n : Node) (otherwise : Expr) : Expr :=
  match n.value, n.children with
  | some v, _ :: _ => .term (.literal v)
  | some (.tagged s l d), [] => .term (.literal (.tagged s l d))
  | some (.typed s d), [] =>
    if d = xsd "integer" then
      if s.utf8ByteSize > 5000 then otherwise else
      match digits s with
      | some i => .int i
      | none => otherwise
    else if d = xsd "boolean" then .bool (s == "true")
    else if d = xsd "string" then .str s
    else if d = xsd "decimal" ∨ d = xsd "double" then .decimal s
    else otherwise
  | _, _ => otherwise

/-! ### Facts -/

def rdf (name : String) : String := "http://www.w3.org/1999/02/22-rdf-syntax-ns#" ++ name

/-- Whether a name is `_:…`, a blank node. -/
def blank (s : String) : Bool := s.toList.take 2 = ['_', ':']

/-- The blank nodes that a graph names, each with the first node that does. -/
def labels (n : Node) : List (String × Nat) :=
  n.all.filterMap fun m => if blank m.text then some (m.text, m.index) else none

def label (ls : List (String × Nat)) (s : String) : Nat := match ls with
  | [] => 0
  | (l, i) :: rest => if l = s then i else label rest s

/-- Where blank nodes belong: the graph literal and its labels. -/
structure Scope where
  graph : Nat
  labels : List (String × Nat)

def iri (n : Node) : Option String := match n.link with
  | .iri s => some s
  | _ => none

def resource (s : Scope) (n : Node) : Option Term :=
  if n.kind ≠ "Reference" then none
  else if blank n.text then some (.blank ⟨s.graph, label s.labels n.text⟩)
  else (iri n).map .iri

/-- The term of an object and the facts that come with it. -/
def object (s : Scope) : Nat → Node → Option (Term × Graph)
  | 0, _ => none
  | d + 1, n =>
    let fresh (m : Node) : Term := .blank ⟨s.graph, m.index⟩
    match n.kind, n.children with
    | "Literal", _ => n.value.map fun v => (.literal v, [])
    | "Triple", [a, p, o] => do
      let (o, more) ← object s d o
      let t := Term.quoted (← resource s a) (← iri p) o
      if more.isEmpty then some (t, []) else none
    | "Anonymous", fields => do
      let facts ← fields.mapM fun f => match f.children with
        | p :: os => do
          let p ← iri p
          let os ← os.mapM (object s d)
          return os.flatMap fun (o, more) => more ++ [⟨fresh n, p, o⟩]
        | [] => none
      return (fresh n, facts.flatten)
    | "Collection", items => do
      -- An item may be a blank node itself, so its cell is one in a scope of its own.
      let items ← items.mapM fun i => (object s d i).map fun (t, more) =>
        (Term.blank ⟨i.index, s.graph⟩, t, more)
      let cells := items.map (·.1)
      let nexts := cells.drop 1 ++ [.iri (rdf "nil")]
      let facts := (items.zip nexts).flatMap fun ((cell, t, more), next) =>
        more ++ [⟨cell, rdf "first", t⟩, ⟨cell, rdf "rest", next⟩]
      return (cells.headD (.iri (rdf "nil")), facts)
    | _, _ => (resource s n).map (·, [])

/-- The subject, predicate and object of every atom that a statement states.
`get` reads an object and `one` any other place. -/
def atoms {α β : Type} (one : Node → Option α) (get : Node → Option β) (type : α) (n : Node) :
    Option (List (α × α × β)) :=
  if n.kind ≠ "Fact" then none else
  match n.children with
  | s :: rest => do
    let s ← one s
    let row (p : α) (os : List Node) : Option (List (α × α × β)) :=
      os.mapM fun o => (get o).map (s, p, ·)
    let fields (f : Node) : Option (List (α × α × β)) := do
      let rows ← f.children.mapM fun f => match f.children with
        | p :: os => do row (← one p) os
        | [] => none
      return rows.flatten
    if (words n.text).contains ":" then
      let parts ← rest.mapM fun c => if c.kind = "Fields" then fields c else row type [c]
      return parts.flatten
    else match rest with
      | [c] => if c.kind = "Fields" then fields c else none
      | [p, o] => do row (← one p) [o]
      | _ => none
  | [] => none

/-- The triples of `graph { … }`. -/
def triples (deep : Nat) (n : Node) : Option Graph := do
  let s : Scope := ⟨n.index, labels n⟩
  let [body] := n.children | none
  let facts ← body.children.mapM fun f =>
    atoms (resource s) (object s deep) (.iri (rdf "type")) f
  facts.flatten.foldrM (init := []) fun (s, p, o, more) rest => match p with
    | .iri p => some (more ++ ⟨s, p, o⟩ :: rest)
    | _ => none

private def stated (deep : Nat) (s : Scope) (facts : List Node) : Option Graph := do
  let rows ← facts.mapM fun f =>
    atoms (resource s) (object s deep) (.iri (rdf "type")) f
  rows.flatten.foldrM (init := []) fun (subj, p, o, more) rest => match p with
    | .iri iri => some (more ++ ⟨subj, iri, o⟩ :: rest)
    | _ => none

/-- A named graph shares the file's blank labels. Keep repeated graph
declarations in order. Selection will union the blocks with the same name. -/
def fileDataset (deep : Nat) (root : Node) : Option Rdf.Dataset := do
  let s : Scope := ⟨root.index, labels root⟩
  let g ← stated deep s (root.children.filter (·.kind = "Fact"))
  let named ← (root.children.filter (·.kind = "NamedGraph")).mapM fun n => do
    let [name, body] := n.children | none
    let k ← iri name
    return (Term.iri k, ← stated deep s body.children)
  return ⟨g, named⟩

/-- Only an unannotated, direct reference to a root is a file alias. -/
def fileAlias (roots : List Nat) (d : Node) : Option (Nat × Nat) := do
  guard (d.kind == "Definition")
  let [ref] := d.children | none
  guard (ref.kind == "Reference" && ref.member == "")
  let .node file := ref.link | none
  guard (roots.contains file)
  return (d.index, file)

/-! ### Expressions -/

def few (kinds : List String) (ns : List Node) : Bool := ns.all fun n => !kinds.contains n.kind

/-- The expression of a name. -/
def reference (c : Context) (n : Node) (sub : List Expr) : Expr :=
  match n.link with
  | .iri s => .iri s
  | .standard s => members (.std s) n.member
  -- The module instance stays opaque. Its explicitly public definitions
  -- already have entries in the program's global declaration table.
  | .node i => if n.kind = "Lookup" ∧ n.member = "" ∧ c.files.contains i = false ∧
        n.children.all (·.kind != "Literal") ∧ sub.length = 1 then
      .other "Computed" "" (.name i :: sub)
    else if n.member = "" then
      if c.files.contains i then .std "urn:ebo:module" else .name i
    else match lookup c.publicNames ((lookup c.aliases i).getD i) with
      | some names => steps c.base (.exports [] names) n.member
      | none => steps c.base (.name i) n.member
  | .none => match n.kind, sub with
    | "Select", [e] => steps c.base e n.text
    | "Reference", [] => if starts n.text '?' then .variable n.text
      else if c.implicitMath && n.text == "i" then .std "urn:ebo:implicit:imaginary"
      else other sub n
    | _, _ => other sub n

/-- A subject, predicate or object in a pattern. -/
def port (c : Context) (n : Node) : Option Expr := match n.kind, n.children with
  | "Literal", _ => n.value.map (.term ∘ .literal)
  | "Triple", [s, p, o] => do
    guard ([s, p, o].all fun item => item.kind == "Reference" && item.children.isEmpty)
    return .term (.quoted (.iri (← iri s)) (← iri p) (.iri (← iri o)))
  | "Reference", [] => match reference c n [] with
    | .other .. => none
    | e => some (if starts n.text '$' then .other "Capture" "" [e] else e)
  | _, _ => none

/-- Keep the linked annotation separate from the facts of the pattern. -/
def promise (c : Context) (p : Node) : Option (List Expr) := do
  match p.children with
  | [] => return []
  | [a] =>
    guard (a.kind == "Annotation")
    let [ty] := a.children | none
    guard (ty.kind == "Reference" && ty.children.isEmpty)
    guard (ty.link != .none)
    return [.tuple [.str p.name, reference c ty [], .int ty.index]]
  | _ => none

/-- Output annotations constrain the candidates after matching. -/
def pattern (c : Context) (n : Node) : Option Expr := do
  let outputs := n.children.filter (·.kind = "Output")
  let facts ← (n.children.filter (·.kind ≠ "Output")).mapM
    (atoms (port c) (port c) (.iri (rdf "type")))
  let hints := (← outputs.mapM (promise c)).flatten
  let body := Expr.pattern (outputs.map Node.name)
    (facts.flatten.map fun (s, p, o) => .tuple [s, p, o])
  return if hints.isEmpty then body else .other "Promised" "" (body :: hints)

/-- A file used as an RDF source contributes its graph of facts. -/
def graphSource (c : Context) (a : Node × Expr) : Node × Expr :=
  if a.1.kind = "Reference" && a.1.member = "" then
    match a.1.link with
    | .node i => match lookup c.graphs ((lookup c.aliases i).getD i) with
      | some d => (a.1, if d.named.isEmpty then .graph d.default else .dataset d)
      | none => a
    | _ => a
  else a

def given (c : Context) (f : String) (a : Node × Expr) : Node × Expr :=
  if ends f "#snapshot" || ends f "#subjects" || ends f "#dataset" ||
      ends f "#selectGraph" || ends f "#match" || ends f "#materialize" ||
      ends f "#equivalent" || ends f "#conforms" then graphSource c a else a

/-- Indexing a file by an IRI starts a traversal of its graph. Module
lookups using other keys keep their usual meaning. -/
def indexSource (c : Context) (a b : Node) (e : Expr) : Expr :=
  match b.link with
  | .iri _ => (graphSource c (a, e)).2
  | _ => e

/-- Read a call once its parts are read. -/
def call (c : Context) (n : Node) (parts : List (Node × Expr)) : Expr :=
  let sub := parts.map (·.2)
  let named (a : Node × Expr) : Option (String × Expr) :=
    if a.1.kind = "NamedArgument" then match a.2 with
      | .other _ _ [e] => some (a.1.name, e)
      | _ => none
    else none
  match parts with
  | [] => other sub n
  | (head, f) :: args =>
    let args := match head.link with
      | .standard s => args.map (given c s)
      | _ => args
    let sub := f :: args.map (·.2)
    if !few ["Spread"] (args.map (·.1)) then
      match head.link, head.member, args.map (·.2) with
      | .node i, "", [Expr.other "Spread" _ [source]] => match lookup c.definitions i with
        | some (p :: ps) => .spreadCall f (p :: ps) source
        | _ => other sub n
      | _, _, _ => other sub n
    else if few ["NamedArgument"] (args.map (·.1)) then
      match head.link, args.map (·.2) with
      | .standard "urn:ebo:std:collections#applyDelta", [base, patch] =>
        .other "ApplyPatch" "" [base, patch]
      | .standard "urn:ebo:std:rdf#materialize", [source, mode] =>
        match args with
        | [_, (word, _)] =>
          if word.kind == "Reference" &&
              ["none", "subclass", "rdfs", "rdfsClosure", "owlRL"].contains word.text then
            .call (.std "urn:ebo:std:rdf#snapshot(infer)") [source, .str ("infer:" ++ word.text)]
          else .call f [source, mode]
        | _ => .call f [source, mode]
      | .standard "urn:ebo:std:rdf#equivalent", [a, b, mode] =>
        match args with
        | [_, _, (word, _)] =>
          if word.kind == "Reference" && word.text == "simpleEntailment" then
            .other "SimpleEntailment" "" [a, b]
          else .call f [a, b, mode]
        | _ => .call f [a, b, mode]
      | .standard "urn:ebo:std:logic#reflect", [arg] =>
        .other "ReflectRules" "" [.int n.index, arg]
      | .standard "urn:ebo:std:relations#subjects", [src, selector] =>
        .other "Subjects" "" [.int n.index, src, selector]
      | .standard s, [a, b, c] =>
        if ends s "#if" then .ite a b c else .call f [a, b, c]
      | _, es => .call f es
    else match head.link with
      | .node i =>
        let args := args.map fun a => match named a with
          | some (l, e) => (some l, e)
          | none => (none, a.2)
        match (lookup c.definitions i).bind (arrange · args) with
        | some es => .call f es
        | none => other sub n
      | .standard s =>
        -- Ebo reads the profile of `snapshot(g, infer: name)` from the written word.
        let options := byName <| args.filterMap fun a => (named a).map fun (l, e) =>
          match a.1.children with
          | [word] => if ends s "#snapshot" && l = "infer" && word.kind = "Reference"
              then (l, .str ("infer:" ++ word.text)) else (l, e)
          | _ => (l, e)
        let first := (args.filter fun a => (named a).isNone).map (·.2)
        .call (.std (s ++ "(" ++ ",".intercalate (options.map (·.1)) ++ ")"))
          (first ++ options.map (·.2))
      | _ => other sub n

def operator (s : String) : Option Op := match s with
  | "+" => some .add | "-" => some .sub | "*" => some .mul | "/" => some .div
  | "@" => some .dot
  | "==" => some .eq | "!=" => some .ne | "<" => some .lt | "<=" => some .le
  | ">" => some .gt | ">=" => some .ge | "&" => some .and | "|" => some .or
  | "implies" => some .implies | _ => none

/-- A function of some parameters. `ann` reads a type. The first parameter is
checked first. -/
def function (ann : Node → Expr) (ps : List Node) (body : Expr) : Expr :=
  .lam (ps.map (·.index)) <| ps.foldr (init := body) fun p inner =>
    match p.children.filter (·.kind = "Annotation") with
    | a :: _ => match a.children with
      | t :: _ => .check p.index (ann t) inner
      | [] => inner
    | [] => inner

/-- The body of a definition, as a function if it has parameters. -/
def definition (ex : Node → Expr) (n : Node) : Expr :=
  let body := ex (n.children.getLastD default)
  let types := (n.children.filter (·.kind = "Annotation")).flatMap (·.children.take 1)
  let whole := match types with
    | [t] => .typed body (ex t)
    | _ => body
  (n.children.filter (·.kind = "Parameters")).foldr (init := whole) fun g inner =>
    function ex g.children inner

/-- `[e for x in xs if c]` joins a list for each `x`, which is empty unless `c`
holds. -/
def loop (ex : Node → Expr) (e : Node) (clauses : List Node) : Option Expr :=
  clauses.foldr (init := some (.list [ex e])) fun c inner =>
    match c.kind, c.children, inner with
    | "Guard", [test], some inner => some (.ite (ex test) inner (.list []))
    | "Generator", [items], some inner => some (.each c.index (ex items) inner)
    | _, _, _ => none

def quiet : List String := ["ResultExpr", "Definition", "Destructure", "Open", "Namespace"]

/-- What a node means. A form that this function does not know becomes `other`
with its parts, and evaluating that needs the host. -/
def decode (c : Context) : Nat → Node → Expr
  | 0, n => .other "too deep" n.text []
  | d + 1, n =>
    let ex := decode c d
    let sub := n.children.map ex
    match n.kind, n.children with
    | "Group", [e] => ex e
    | "Literal", _ => literal n (other sub n)
    | "Reference", _ | "Select", _ | "Lookup", _ => reference c n sub
    | "Call", parts => call c n (parts.map fun p => (p, ex p))
    | "Index", [a, b] => .index (indexSource c a b (ex a)) (ex b)
    | "Index", a :: b :: c :: keys => .items (ex a) (ex b :: ex c :: keys.map ex)
    | "Unary", [a] => match n.text with
      | "!" => .not (ex a)
      | "-" => .neg (ex a)
      | _ => other sub n
    | "Binary", [a, b] => match operator n.text with
      | some op => .bin op (ex a) (ex b)
      | none => other sub n
    | "Choice", [a, b, e] => .ite (ex a) (ex b) (ex e)
    | "Lambda", [e] => .lam [n.index] (ex e)
    | "Block", parts =>
      match parts.filter (·.kind = "ResultExpr"), parts.all (quiet.contains ·.kind) with
      | [r], true => match r.children with
        | [e] => .block ((parts.filter (·.kind = "Definition")).map
            fun d => (d.index, definition ex d)) (ex e)
        | _ => other sub n
      | [], true =>
        let offered := parts.filter fun d => d.kind = "Definition" && d.pub
        if !offered.isEmpty then
          .exports ((parts.filter (·.kind = "Definition")).map fun d => (d.index, definition ex d))
            (byName (offered.map fun d => (d.name, d.index)))
        else other sub n
      | _, _ => other sub n
    | "List", parts =>
      if few ["Generator"] parts then
        if few ["Spread", "NamedArgument"] parts then .list sub else other sub n
      else match parts with
        | e :: clauses => (loop ex e clauses).getD (other sub n)
        | [] => other sub n
    | "Tuple", parts => if few ["Spread", "NamedArgument"] parts then .tuple sub else other sub n
    | "Record", parts =>
      match parts.mapM fun p => match p.kind, p.children with
        | "NamedArgument", [e] => some (p.name, ex e)
        | _, _ => none with
      | some fields => .record (byName fields)
      | none => other sub n
    | "Graph", _ => match triples d n with
      | some facts => .graph facts
      | none => other sub n
    | "Projection", _ =>
      .other "Projection" n.text (.str (c.base.getD "") :: sub)
    | "ShapeField", property :: _ =>
      .other "ShapeField" n.text (.str property.text :: .str (c.base.getD "") :: sub)
    | "Pattern", _ => (pattern c n).getD (other sub n)
    | _, _ => other sub n

/-! ### Programs -/

/-- Statements that compute nothing. -/
def silent : List String :=
  ["Fact", "NamedGraph", "Namespace", "Import", "Open", "Destructure", "Expose", "Error"]

def parameters (n : Node) : List String :=
  match n.children.filter (·.kind = "Parameters") with
  | g :: _ => g.children.map (·.name)
  | [] => []

/-- How deep syntax may nest. -/
def deep : Nat := 1000

/-- A bare linked math name in a file with no imports or namespace
declarations identifies the implicit prelude. A shadowed `i` already has
a link, so the fallback below never changes it. -/
def implicitMath (files : List Node) : Bool :=
  let nodes := allOf files
  files.length == 1 && few ["Namespace", "Open", "Import", "Destructure", "Expose"] nodes &&
    nodes.any fun n => n.kind == "Reference" && match n.link with
      | .standard s => ["vec", "matrix"].contains n.text && s == "urn:ebo:std:math#" ++ n.text
      | _ => false

def context (files : List Node) : Context :=
  ⟨files.map (·.index), ((allOf files).filter (·.kind = "Definition")).map
    fun d => (d.index, parameters d),
    files.filterMap fun f => (fileDataset deep f).map (f.index, ·),
    (allOf files).filterMap (fileAlias (files.map (·.index))),
    files.map (fun f => (f.index, byName ((f.children.filter fun d =>
      d.kind == "Definition" && d.pub).map fun d => (d.name, d.index)))),
    defaultBase files, implicitMath files⟩

/-- The program of some files. The first one is the program that runs. -/
def program (files : List Node) : Program :=
  let ex := decode (context files) deep
  let statements := files.flatMap (·.children)
  let own := (files.head?.map (·.children)).getD []
  let shown := own.filter fun n => !silent.contains n.kind && n.kind ≠ "Definition"
  let values := own.filter fun n => n.kind = "Definition" ∧ few ["Parameters"] n.children
  { defs := (statements.filter (·.kind = "Definition")).map fun n => (n.index, definition ex n)
    results := (shown.zipIdx.map fun (n, i) => (toString i, ex n)) ++
      values.map fun n => (n.name, .name n.index)
    statements := (statements.filter (silent.contains ·.kind)).map ex }

/-! ## Scope -/

/-- What a scope says about names. The nearest entry comes first. -/
inductive Entry where
  /-- `alias` says that the definition may be another name for something. -/
  | binds (name : String) (index : Nat) (alias : Bool)
  /-- The name is given here by something other than a definition. -/
  | hides (name : String)
  /-- `...` may give any name. -/
  | opens
  deriving DecidableEq, Repr

inductive Answer where
  | here (index : Nat) (alias : Bool)
  /-- Only the linker knows. -/
  | linked
  deriving DecidableEq, Repr

def find : List Entry → String → Answer
  | [], _ => .linked
  | .binds n i a :: rest, name => if n = name then .here i a else find rest name
  | .hides n :: rest, name => if n = name then .linked else find rest name
  | .opens :: _, _ => .linked

/-- Whether a definition may be another name for something, such as `lib = src::lib`.
A name that goes through it leads to a declaration elsewhere. -/
def alias (n : Node) : Bool :=
  let body := n.children.getLastD default
  few ["Parameters"] n.children &&
    ["Reference", "Lookup", "Select", "Block", "Projection"].contains body.kind

/-- The entries of the statements of a file or a block. Its own names win over
those that `...` brings. -/
def declared (ns : List Node) : List Entry :=
  let own := ns.flatMap fun n => match n.kind with
    | "Definition" => [.binds n.name n.index (alias n)]
    | "Destructure" | "Namespace" | "Import" => (words n.text).map .hides
    | _ => []
  own ++ (if few ["Open", "Import", "Expose"] ns then [] else [.opens])

/-- The children of a node, each with the scope that it is in. -/
def inside (scope : List Entry) (n : Node) : List (List Entry × Node) :=
  match n.kind with
  | "Root" | "Block" => n.children.map (declared n.children ++ scope, ·)
  | "Lambda" => n.children.map (.binds n.name n.index false :: scope, ·)
  | "Definition" =>
    let ps := (n.children.filter (·.kind = "Parameters")).flatMap (·.children)
    n.children.map (ps.map (fun p => .binds p.name p.index false) ++ scope, ·)
  | "List" =>
    let loops := (n.children.filter (·.kind = "Generator")).map fun g => .binds g.name g.index false
    let seen (i : Nat) : List Entry :=
      ((n.children.take i).filter (·.kind = "Generator")).map fun g => .binds g.name g.index false
    n.children.zipIdx.map fun (c, i) =>
      ((if i = 0 then loops else seen i).reverse ++ scope, c)
  | _ => n.children.map (scope, ·)

/-- The first name of a reference, without the `$` of a capture. -/
def Node.first (n : Node) : String :=
  match path ⟨n.text.data.filter (· ≠ '$')⟩ with
  | w :: _ => w
  | [] => ""

/-- A name that is declared around its use leads to that declaration. Only a name
that is defined as another name may lead on, to what the linker found for it. -/
def resolved (scope : List Entry) (n : Node) : Bool :=
  if n.kind = "Reference" ∨ n.kind = "Lookup" then
    match n.link, find scope n.first with
    | .iri _, _ => true
    | .none, .here _ a => a || starts n.text '?' || starts n.text '_' || starts n.text ':'
    | .none, .linked => true
    | .node i, .here j a => i == j || a
    | .standard _, .here _ a => a
    | _, .linked => true
  else true

/-- Check every name of a tree. -/
def lexical : Nat → List Entry → Node → Bool
  | 0, _, _ => false
  | d + 1, scope, n =>
    resolved scope n && match n.children with
      | [] => true
      | _ => (inside scope n).all fun (s, c) => lexical d s c

/-- The nodes are numbered in the order of the source, from 0 on. -/
def numbered (files : List Node) : Bool :=
  let all := (allOf files).map (·.index)
  all == List.range all.length

/-- Links to nodes stay in the tree, no name of a standard function looks like the
name of a node, and the files are the nodes of the kind `Root`. -/
def closed (files : List Node) : Bool :=
  let all := allOf files
  let count := all.length
  all.all (fun n => match n.link with
    | .node i => i.blt count
    | .standard s => s.data.take space.data.length != space.data
    | _ => true) &&
  (all.filter (·.kind == "Root")).map (·.index) == files.map (·.index)

/-- Everything that a program file proves about its translation. -/
structure Certified (files : List Node) (p : Program) : Prop where
  same : Syntax.program files = p
  numbered : numbered files = true
  closed : closed files = true
  lexical : files.all (lexical deep []) = true

end Ebo.Syntax
