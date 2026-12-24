/-
What an Ebo program means. `ebo proof lean` writes a program as an `Expr` for
each of its nodes, and this file says what every such expression evaluates to.

Ebo has far more builtins than this file defines. A `Host` stands for all the
others. Nothing here assumes anything about it, so a theorem that holds for
every host holds for Ebo.
-/
namespace Ebo

inductive Op where
  | add | sub | mul | div | eq | ne | lt | le | gt | ge | and | or | implies
  deriving DecidableEq, Repr

/-- One node of a program. Names are the numbers of the nodes that declare
them, so no two declarations share a name. -/
inductive Expr where
  | int (n : Int)
  | str (s : String)
  | bool (b : Bool)
  | iri (s : String)
  /-- A definition, a parameter or a loop variable. -/
  | name (id : Nat)
  /-- A name of the standard library. -/
  | std (iri : String)
  | member (e : Expr) (field : String)
  | call (f : Expr) (args : List Expr)
  | index (e key : Expr)
  | not (e : Expr)
  | neg (e : Expr)
  | bin (op : Op) (a b : Expr)
  | ite (c a b : Expr)
  | lam (params : List Nat) (body : Expr)
  /-- Definitions that are computed when something reads them. -/
  | block (defs : List (Nat × Expr)) (body : Expr)
  | list (items : List Expr)
  | tuple (items : List Expr)
  | record (fields : List (String × Expr))
  /-- `body` gives a list for each item, and the lists are joined. -/
  | each (id : Nat) (items body : Expr)
  /-- A value with a declared type. -/
  | typed (e type : Expr)
  /-- Check the type of a parameter, then go on. -/
  | check (id : Nat) (type next : Expr)
  /-- Any other syntax, with its own words and its parts. -/
  | other (kind text : String) (parts : List Expr)
  deriving Repr, Inhabited

mutual
inductive Value where
  | int (n : Int)
  /-- A fraction in lowest terms, with a denominator above 1. -/
  | frac (n : Int) (d : Nat)
  | str (s : String)
  | bool (b : Bool)
  | iri (s : String)
  | list (items : List Value)
  | tuple (items : List Value)
  | record (fields : List (String × Value))
  | function (params : List Nat) (body : Expr) (env : List Frame)
  | std (iri : String)
  /-- A value that only the host knows, such as a graph. -/
  | foreign (id : Nat)

/-- Names that become known together. -/
inductive Frame where
  | values (known : List (Nat × Value))
  /-- These definitions see each other and what is around them. -/
  | defs (known : List (Nat × Expr))
end

instance : Inhabited Value := ⟨.int 0⟩

abbrev Env := List Frame

inductive Outcome where
  | ok (v : Value)
  /-- The step limit was too low. -/
  | limit
  | error (why : String)
  deriving Inhabited

def Outcome.bind : Outcome → (Value → Outcome) → Outcome
  | .ok v, f => f v
  | .limit, _ => .limit
  | .error why, _ => .error why

/-- Everything that Ebo does and this file does not define. -/
structure Host where
  /-- Call a standard function or an operator. -/
  call : String → List Value → Outcome
  /-- Evaluate an expression. -/
  eval : Env → Expr → Outcome

/-- The host that knows nothing. It names what a program needed. -/
def Host.unknown : Host where
  call f _ := .error f
  eval _ e := .error <| match e with
    | .other "Call" _ (.std iri :: _) => iri
    | .other kind text _ => s!"{kind} {text}"
    | .std iri => iri
    | .name id => s!"name {id}"
    | .typed .. | .check .. => "type check"
    | _ => "expression"

inductive Found where
  | value (v : Value)
  | code (e : Expr) (env : Env)

def lookup {α : Type} : List (Nat × α) → Nat → Option α
  | [], _ => none
  | (k, v) :: rest, id => bif k == id then some v else lookup rest id

def find : Env → Nat → Option Found
  | [], _ => none
  | .values known :: rest, id => match lookup known id with
    | some v => some (.value v)
    | none => find rest id
  | .defs known :: rest, id => match lookup known id with
    | some e => some (.code e (.defs known :: rest))
    | none => find rest id

def field : List (String × Value) → String → Option Value
  | [], _ => none
  | (k, v) :: rest, name => bif k == name then some v else field rest name

/-- The number `n / d` for `d` above 0. -/
def ratio (n : Int) (d : Nat) : Value :=
  let g := Nat.gcd n.natAbs d
  bif d / g == 1 then .int (n / g) else .frac (n / g) (d / g)

def quotient (n d : Int) : Value :=
  ratio (bif decide (d < 0) then -n else n) d.natAbs

/-- The numerator and denominator of a number. -/
def Value.number : Value → Option (Int × Int)
  | .int n => some (n, 1)
  | .frac n d => some (n, d)
  | _ => none

def order (op : Op) (a b : Int) : Option Bool := match op with
  | .eq => some (decide (a = b))
  | .ne => some (decide (a ≠ b))
  | .lt => some (decide (a < b))
  | .le => some (decide (a ≤ b))
  | .gt => some (decide (a > b))
  | .ge => some (decide (a ≥ b))
  | _ => none

/-- Operators on whole numbers. -/
def integers (op : Op) (a b : Int) : Option Value := match op with
  | .add => some (.int (a + b))
  | .sub => some (.int (a - b))
  | .mul => some (.int (a * b))
  | .div => bif decide (b = 0) then none else some (quotient a b)
  | op => (order op a b).map .bool

/-- Operators on fractions. -/
def fractions (op : Op) : Int × Int → Int × Int → Option Value
  | (a, b), (c, d) => match op with
    | .add => some (quotient (a * d + c * b) (b * d))
    | .sub => some (quotient (a * d - c * b) (b * d))
    | .mul => some (quotient (a * c) (b * d))
    | .div => bif decide (c = 0) then none else some (quotient (a * d) (b * c))
    | op => (order op (a * d) (c * b)).map .bool

def same (op : Op) (equal : Bool) : Option Value := match op with
  | .eq => some (.bool equal)
  | .ne => some (.bool !equal)
  | _ => none

/-- An operator on values, if this file defines it for them. -/
def binary (op : Op) : Value → Value → Option Value
  | .int a, .int b => integers op a b
  | .str a, .str b => same op (a == b)
  | .bool a, .bool b => same op (a == b)
  | .iri a, .iri b => same op (a == b)
  | a, b => match a.number, b.number with
    | some a, some b => fractions op a b
    | _, _ => none

def Op.name : Op → String
  | .add => "+" | .sub => "-" | .mul => "*" | .div => "/"
  | .eq => "==" | .ne => "!=" | .lt => "<" | .le => "<=" | .gt => ">" | .ge => ">="
  | .and => "&" | .or => "|" | .implies => "implies"

def known (h : Host) (what : String) (args : List Value) : Option Value → Outcome
  | some v => .ok v
  | none => h.call what args

/-- The left side of `&`, `|` or `implies` when it decides the answer alone. -/
def decided : Op → Value → Option Bool
  | .and, .bool false => some false
  | .or, .bool true => some true
  | .implies, .bool false => some true
  | _, _ => none

def Op.logical : Op → Bool
  | .and | .or | .implies => true
  | _ => false

/-- The answer of `&`, `|` or `implies` once the left side decided nothing. -/
def second : Value → Value → Option Value
  | .bool _, .bool b => some (.bool b)
  | _, _ => none

/-- Whether a value has a type, for the types that this file defines. -/
def hasType : Expr → Value → Bool
  | .std "urn:ebo:std:types#Int", .int _ => true
  | .std "urn:ebo:std:types#Bool", .bool _ => true
  | .std "urn:ebo:std:types#String", .str _ => true
  | _, _ => false

/-- Evaluate a list of things from left to right. -/
def all {α : Type} (f : α → Outcome) : List α → (List Value → Outcome) → Outcome
  | [], k => k []
  | a :: rest, k => (f a).bind fun v => all f rest fun vs => k (v :: vs)

/-- Join the lists that `f` gives for each item. -/
def joined (h : Host) (f : Value → Outcome) : List Value → List Value → Outcome
  | [], done => .ok (.list done)
  | a :: rest, done => (f a).bind fun
    | .list items => joined h f rest (done ++ items)
    | v => h.call "for" [v]

/-- `iterate`: `f` gets the last answer and the number of steps before it. -/
def repeated (f : Value → Value → Outcome) (steps : Nat) : Nat → Value → Outcome
  | 0, v => .ok v
  | left + 1, v => (f v (.int (steps - (left + 1) : Nat))).bind (repeated f steps left)

/-- Standard functions. `f` calls a function value. -/
def standard (h : Host) (f : Value → List Value → Outcome) (iri : String)
    (args : List Value) : Outcome :=
  match iri, args with
  | "urn:ebo:std:collections#count", [.list items] => .ok (.int items.length)
  | "urn:ebo:std:collections#map", [g, .list items] =>
    all (fun v => f g [v]) items fun vs => .ok (.list vs)
  | "urn:ebo:std:collections#iterate", [v, .int (.ofNat steps), g] =>
    repeated (fun v i => f g [v, i]) steps steps v
  | iri, args => h.call iri args

/-- Call a value. `ev` evaluates with one step less. -/
def apply (h : Host) (ev : Env → Expr → Outcome) (f : Value) (args : List Value) : Outcome :=
  match f with
  | .function params body env =>
    bif params.length == args.length then ev (.values (params.zip args) :: env) body
    else h.call "call" (f :: args)
  | f => h.call "call" (f :: args)

def evalWith (h : Host) (ev : Env → Expr → Outcome) (env : Env) (e : Expr) : Outcome :=
  match e with
  | .int n => .ok (.int n)
  | .str s => .ok (.str s)
  | .bool b => .ok (.bool b)
  | .iri s => .ok (.iri s)
  | .std s => .ok (.std s)
  | .name id => match find env id with
    | some (.value v) => .ok v
    | some (.code e env) => ev env e
    | none => h.eval env (.name id)
  | .member e name => (ev env e).bind fun
    | .record fields => known h s!"::{name}" [.record fields] (field fields name)
    | v => h.call s!"::{name}" [v]
  | .call f args => (ev env f).bind fun f => all (ev env) args fun args => match f with
    | .std iri => standard h (apply h ev) iri args
    | f => apply h ev f args
  | .index e key => (ev env e).bind fun v => (ev env key).bind fun k => match v, k with
    | .list items, .int (.ofNat i) => known h "index" [v, k] items[i]?
    | v, k => h.call "index" [v, k]
  | .not e => (ev env e).bind fun
    | .bool b => .ok (.bool !b)
    | v => h.call "!" [v]
  | .neg e => (ev env e).bind fun
    | .int n => .ok (.int (-n))
    | .frac n d => .ok (.frac (-n) d)
    | v => h.call "-" [v]
  | .bin op a b => (ev env a).bind fun a =>
    bif op.logical then match decided op a with
      | some b => .ok (.bool b)
      | none => (ev env b).bind fun b => known h op.name [a, b] (second a b)
    else (ev env b).bind fun b => known h op.name [a, b] (binary op a b)
  | .ite c a b => (ev env c).bind fun
    | .bool true => ev env a
    | .bool false => ev env b
    | v => h.call "if" [v]
  | .lam params body => .ok (.function params body env)
  | .block defs body => ev (.defs defs :: env) body
  | .list items => all (ev env) items fun vs => .ok (.list vs)
  | .tuple items => all (ev env) items fun vs => .ok (.tuple vs)
  | .record fields => all (fun f => ev env f.2) fields fun vs =>
    .ok (.record ((fields.map (·.1)).zip vs))
  | .each id items body => (ev env items).bind fun
    | .list items => joined h (fun v => ev (.values [(id, v)] :: env) body) items []
    | v => h.call "for" [v]
  | .typed e type => (ev env e).bind fun v =>
    bif hasType type v then .ok v else h.eval env (.typed e type)
  | .check id type next => match find env id with
    | some (.value v) => bif hasType type v then ev env next else h.eval env (.check id type next)
    | _ => h.eval env (.check id type next)
  | .other kind text parts => h.eval env (.other kind text parts)

/-- What an expression evaluates to. The number bounds how deep it may go,
because an Ebo program need not end. -/
def eval (h : Host) : Nat → Env → Expr → Outcome
  | 0, _, _ => .limit
  | n + 1, env, e => evalWith h (eval h n) env e

structure Program where
  /-- The named definitions of every file. -/
  defs : List (Nat × Expr)
  /-- What the first file computes. Its expression statements are named "0",
  "1" and so on. Definitions without parameters keep their names. -/
  results : List (String × Expr)
  /-- Every other statement, such as an RDF fact. -/
  statements : List Expr

def Program.env (p : Program) : Env := [.defs p.defs]

/-- The value of the result at a place in the list. -/
def Program.answer (p : Program) (h : Host) (limit i : Nat) : Outcome :=
  match p.results[i]? with
  | some (_, e) => eval h limit p.env e
  | none => .error "no such result"

/-- Call a definition, given by its number, on values. -/
def Program.call (p : Program) (h : Host) (limit id : Nat) (args : List Value) : Outcome :=
  (eval h limit p.env (.name id)).bind fun f => apply h (eval h limit) f args

/-! ## An answer without the host is the answer -/

/-- `b` is at least as informed as `a`. -/
def Outcome.le (a b : Outcome) : Prop := ∀ v, a = .ok v → b = .ok v

theorem Outcome.le.refl (a : Outcome) : a.le a := fun _ h => h

theorem le_limit (b : Outcome) : Outcome.limit.le b := fun _ h => nomatch h

theorem le_error (why : String) (b : Outcome) : (Outcome.error why).le b := fun _ h => nomatch h

theorem le_bind {a b : Outcome} {f g : Value → Outcome} (h : a.le b)
    (k : ∀ v, (f v).le (g v)) : (a.bind f).le (b.bind g) := by
  intro v e
  cases a with
  | ok w => rw [h w rfl]; exact k w v e
  | limit => exact nomatch e
  | error => exact nomatch e

theorem le_all {α : Type} {f g : α → Outcome} (h : ∀ a, (f a).le (g a)) :
    ∀ (items : List α) {k l : List Value → Outcome}, (∀ vs, (k vs).le (l vs)) →
      (all f items k).le (all g items l)
  | [], _, _, kl => kl []
  | a :: rest, _, _, kl => le_bind (h a) fun _ => le_all h rest fun _ => kl _

theorem le_known (h : Host) (what : String) (args : List Value) (v : Option Value) :
    (known .unknown what args v).le (known h what args v) := by
  cases v with
  | some v => exact .refl _
  | none => exact le_error _ _

theorem le_joined (h : Host) {f g : Value → Outcome} (fg : ∀ v, (f v).le (g v)) :
    ∀ items done, (joined .unknown f items done).le (joined h g items done)
  | [], _ => .refl _
  | a :: rest, done => le_bind (fg a) fun v => by
    cases v
    case list => exact le_joined h fg rest _
    all_goals exact le_error _ _

theorem le_repeated {f g : Value → Value → Outcome} (fg : ∀ v i, (f v i).le (g v i))
    (steps : Nat) : ∀ left v, (repeated f steps left v).le (repeated g steps left v)
  | 0, _ => .refl _
  | left + 1, _ => le_bind (fg _ _) (le_repeated fg steps left)

theorem le_standard (h : Host) {f g : Value → List Value → Outcome}
    (fg : ∀ v vs, (f v vs).le (g v vs)) (iri : String) (args : List Value) :
    (standard .unknown f iri args).le (standard h g iri args) := by
  unfold standard
  split
  · exact .refl _
  · exact le_all (fun _ => fg _ _) _ fun _ => .refl _
  · exact le_repeated (fun _ _ => fg _ _) _ _ _
  · exact le_error _ _

theorem le_apply (h : Host) {ev ev' : Env → Expr → Outcome}
    (le : ∀ env e, (ev env e).le (ev' env e)) (f : Value) (args : List Value) :
    (apply .unknown ev f args).le (apply h ev' f args) := by
  cases f
  case function params body env =>
    simp only [apply]
    cases params.length == args.length
    · exact le_error _ _
    · exact le _ _
  all_goals exact le_error _ _

theorem le_evalWith (h : Host) {ev ev' : Env → Expr → Outcome}
    (le : ∀ env e, (ev env e).le (ev' env e)) (env : Env) (e : Expr) :
    (evalWith .unknown ev env e).le (evalWith h ev' env e) := by
  cases e <;> simp only [evalWith]
  case name id =>
    cases find env id with
    | none => exact le_error _ _
    | some f => cases f with
      | value => exact .refl _
      | code => exact le _ _
  case member =>
    refine le_bind (le _ _) fun v => ?_
    cases v
    case record => exact le_known _ _ _ _
    all_goals exact le_error _ _
  case call =>
    refine le_bind (le _ _) fun f => le_all (le _) _ fun args => ?_
    cases f
    case std => exact le_standard h (le_apply h le) _ _
    all_goals exact le_apply h le _ _
  case index =>
    refine le_bind (le _ _) fun v => le_bind (le _ _) fun k => ?_
    split
    · exact le_known _ _ _ _
    · exact le_error _ _
  case not | neg =>
    refine le_bind (le _ _) fun v => ?_
    cases v
    case int | bool | frac => first | exact .refl _ | exact le_error _ _
    all_goals exact le_error _ _
  case bin op a b =>
    refine le_bind (le _ _) fun a => ?_
    cases op.logical
    · exact le_bind (le _ _) fun _ => le_known _ _ _ _
    · simp only [cond_true]
      cases decided op a with
      | some => exact .refl _
      | none => exact le_bind (le _ _) fun _ => le_known _ _ _ _
  case ite =>
    refine le_bind (le _ _) fun v => ?_
    split
    · exact le _ _
    · exact le _ _
    · exact le_error _ _
  case block => exact le _ _
  case list | tuple => exact le_all (le _) _ fun _ => .refl _
  case record => exact le_all (fun _ => le _ _) _ fun _ => .refl _
  case each =>
    refine le_bind (le _ _) fun v => ?_
    cases v
    case list => exact le_joined h (fun _ => le _ _) _ _
    all_goals exact le_error _ _
  case typed e type =>
    refine le_bind (le _ _) fun v => ?_
    cases hasType type v
    · exact le_error _ _
    · exact .refl _
  case check id type next =>
    split
    · cases hasType type _
      · exact le_error _ _
      · exact le _ _
    · exact le_error _ _
  case other => exact le_error _ _
  all_goals exact .refl _

theorem le_eval (h : Host) : ∀ (n m : Nat) (_ : n ≤ m) (env : Env) (e : Expr),
    (eval .unknown n env e).le (eval h m env e)
  | 0, _, _, _, _ => le_limit _
  | n + 1, m + 1, nm, env, e =>
    le_evalWith h (le_eval h n m (Nat.le_of_succ_le_succ nm)) env e

/-- An answer found without help is the answer whatever the host does, and a
higher step limit does not change it. -/
theorem Program.answer_final {p : Program} {n i : Nat} {v : Value}
    (found : p.answer .unknown n i = .ok v) :
    ∀ (h : Host) (m : Nat), n ≤ m → p.answer h m i = .ok v := by
  intro h m nm
  unfold Program.answer at found ⊢
  split at found
  · exact le_eval h n m nm _ _ v found
  · exact nomatch found

end Ebo
