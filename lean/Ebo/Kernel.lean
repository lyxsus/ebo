/-!
A model of `crates/ebo-kernel/src/lib.rs` and a proof that it is sound.

The definitions follow the Rust code in order, including its limits, its work
budget and the error it reports, so that both can be run on the same input and
compared. Numbers are unbounded here. In Rust they are `u32`, `u16` and
`usize`, and no arithmetic on them can overflow within the limits.
-/

namespace Ebo.Kernel

def maxSteps : Nat := 16384
def maxWidth : Nat := 256
def maxWork : Nat := 1048576

inductive Term where
  | constant (n : Nat)
  | slot (n : Nat)
deriving DecidableEq, Repr, Inhabited

structure Atom where
  relation : Nat
  terms : List Term
deriving DecidableEq, Repr, Inhabited

structure Rule where
  body : List Atom
  head : Atom
deriving DecidableEq, Repr, Inhabited

inductive Step where
  | assume (fact : Nat)
  | apply (rule : Nat) (inputs : List Nat)
deriving DecidableEq, Repr, Inhabited

inductive Error where
  | limit | empty | freeVariable | nonGround
  | assumption (step : Nat)
  | reference (step : Nat)
  | unknownRule (step : Nat)
  | mismatch (step : Nat)
  | unused (step : Nat)
  | wrongGoal
deriving DecidableEq, Repr

abbrev Result := Except Error

/-! ## The checker -/

def charge (work cost : Nat) : Result Nat :=
  if cost ≤ work then .ok (work - cost) else .error .limit

def validateTerms (ground : Bool) : List Term → Result Unit
  | [] => .ok ()
  | .constant _ :: rest => validateTerms ground rest
  | .slot i :: rest =>
    if ground then .error .nonGround
    else if maxWidth ≤ i then .error .limit
    else validateTerms ground rest

def Atom.validate (a : Atom) (work : Nat) (ground : Bool) : Result Nat := do
  if maxWidth < a.terms.length then throw .limit
  let work ← charge work (1 + a.terms.length)
  validateTerms ground a.terms
  return work

def Rule.binds (r : Rule) (t : Term) : Bool :=
  match t with
  | .constant _ => true
  | .slot _ => r.body.any fun a => a.terms.contains t

def Rule.validate (r : Rule) (work : Nat) : Result Nat := do
  if maxWidth < r.body.length then throw .limit
  let work ← r.body.foldlM (fun work a => a.validate work false) work
  let work ← r.head.validate work false
  if r.head.terms.all r.binds then return work else throw .freeVariable

def validateTheory (rules : Array Rule) : Result Unit := do
  if maxSteps < rules.size then throw .limit
  let _ ← rules.foldlM (fun work r => r.validate work) maxWork
  return ()

/-- What the slots of the applied rule stand for. -/
abbrev Env := Nat → Option Term

def Env.empty : Env := fun _ => none
def Env.set (env : Env) (i : Nat) (t : Term) : Env :=
  fun j => if j = i then some t else env j

def matchTerms (env : Env) : List Term → List Term → Option Env
  | [], [] => some env
  | .constant c :: ps, a :: as =>
    if Term.constant c = a then matchTerms env ps as else none
  | .slot i :: ps, a :: as =>
    match env i with
    | some t => if t = a then matchTerms env ps as else none
    | none => matchTerms (env.set i a) ps as
  | _, _ => none

def matchAtom (env : Env) (pattern row : Atom) : Option Env :=
  if pattern.relation = row.relation then matchTerms env pattern.terms row.terms
  else none

def matchBody (trace : Array Atom) (step : Nat) :
    Env → Nat → List Atom → List Nat → Result (Env × Nat)
  | env, work, premise :: premises, n :: inputs =>
    match trace[n]? with
    | none => .error (.reference step)
    | some row =>
      match charge work (1 + premise.terms.length) with
      | .error e => .error e
      | .ok work =>
        match matchAtom env premise row with
        | none => .error (.mismatch step)
        | some env => matchBody trace step env work premises inputs
  | env, work, _, _ => .ok (env, work)

def instantiate (env : Env) : List Term → Result (List Term)
  | [] => .ok []
  | t :: rest =>
    match (match t with | .constant c => some (.constant c) | .slot i => env i) with
    | none => .error .freeVariable
    | some t =>
      match instantiate env rest with
      | .error e => .error e
      | .ok rest => .ok (t :: rest)

def applyRule (rules : Array Rule) (trace : Array Atom) (step work : Nat)
    (rule : Nat) (inputs : List Nat) : Result (Atom × Nat) :=
  match rules[rule]? with
  | none => .error (.unknownRule step)
  | some rule =>
    if inputs.length = rule.body.length then
      match matchBody trace step .empty work rule.body inputs with
      | .error e => .error e
      | .ok (env, work) =>
        match charge work (1 + rule.head.terms.length) with
        | .error e => .error e
        | .ok work =>
          match instantiate env rule.head.terms with
          | .error e => .error e
          | .ok terms => .ok (⟨rule.head.relation, terms⟩, work)
    else .error (.mismatch step)

def runStep (rules : Array Rule) (facts : Array Atom) (ground : Bool)
    (trace : Array Atom) (work : Nat) : Step → Result (Atom × Nat)
  | .assume n =>
    match facts[n]? with
    | none => .error (.assumption trace.size)
    | some fact =>
      match fact.validate work ground with
      | .error e => .error e
      | .ok work => .ok (fact, work)
  | .apply rule inputs => applyRule rules trace trace.size work rule inputs

def runSteps (rules : Array Rule) (facts : Array Atom) (ground : Bool) :
    Array Atom → Nat → List Step → Result (Array Atom)
  | trace, _, [] => .ok trace
  | trace, work, step :: rest =>
    match runStep rules facts ground trace work step with
    | .error e => .error e
    | .ok (a, work) => runSteps rules facts ground (trace.push a) work rest

/-- The first step before the last that no later step reads. -/
def firstUnused (proof : List Step) : Option Nat :=
  let used := proof.foldl (init := Array.replicate proof.length false)
    fun used step => match step with
      | .assume _ => used
      | .apply _ inputs => inputs.foldl (fun used n => used.setIfInBounds n true) used
  used.pop.findIdx? (! ·)

def replay (rules : Array Rule) (facts : Array Atom) (goal : Atom)
    (proof : List Step) (ground : Bool) : Result (Array Atom) :=
  if proof.isEmpty then .error .empty
  else if maxSteps < proof.length then .error .limit
  else match goal.validate maxWork ground with
  | .error e => .error e
  | .ok work =>
    match runSteps rules facts ground #[] work proof with
    | .error e => .error e
    | .ok trace =>
      if trace.back? = some goal then
        match firstUnused proof with
        | some i => .error (.unused i)
        | none => .ok trace
      else .error .wrongGoal

/-- `Theory::new` followed by `Theory::check`. -/
def check (rules : Array Rule) (facts : Array Atom) (goal : Atom)
    (proof : List Step) : Result (Array Atom) :=
  match validateTheory rules with
  | .error e => .error e
  | .ok _ => replay rules facts goal proof true

/-- `Theory::new` followed by `Theory::check_rule`. -/
def checkRule (rules : Array Rule) (claim : Rule) (proof : List Step) :
    Result (Array Atom) :=
  match validateTheory rules with
  | .error e => .error e
  | .ok _ =>
    match claim.validate maxWork with
    | .error e => .error e
    | .ok _ => replay rules claim.body.toArray claim.head proof false

/-! ## What the statements mean

A model gives every constant a value and says which rows each relation has.
Nothing is assumed about it. Two constants may denote the same value. -/

structure Model (D : Type u) where
  constant : Nat → D
  holds : Nat → List D → Prop

def Model.value (M : Model D) (v : Nat → D) : Term → D
  | .constant c => M.constant c
  | .slot i => v i

def Model.sat (M : Model D) (v : Nat → D) (a : Atom) : Prop :=
  M.holds a.relation (a.terms.map (M.value v))

/-- A rule is valid when every choice of values for its slots that satisfies
the body also satisfies the head. -/
def Model.valid (M : Model D) (r : Rule) : Prop :=
  ∀ v, (∀ a ∈ r.body, M.sat v a) → M.sat v r.head

/-! ## Soundness -/

/-- `env'` keeps every binding of `env`. -/
def Env.le (env env' : Env) : Prop := ∀ i t, env i = some t → env' i = some t

theorem Env.le_refl (env : Env) : env.le env := fun _ _ h => h

theorem Env.le_trans {a b c : Env} (h : a.le b) (k : b.le c) : a.le c :=
  fun i t e => k i t (h i t e)

theorem Env.le_set {env : Env} {i : Nat} (t : Term) (h : env i = none) :
    env.le (env.set i t) := by
  intro j u hj
  by_cases e : j = i
  · subst e; simp [h] at hj
  · simp [Env.set, e, hj]

/-- The values that the applied rule's slots take. An unbound slot keeps an
arbitrary one. -/
def assign (M : Model D) (v : Nat → D) (env : Env) : Nat → D := fun i =>
  match env i with
  | some t => M.value v t
  | none => v i

theorem matchTerms_sound (M : Model D) (v : Nat → D) :
    ∀ (ps as : List Term) (env env' : Env), matchTerms env ps as = some env' →
      env.le env' ∧ ∀ fin : Env, env'.le fin →
        ps.map (M.value (assign M v fin)) = as.map (M.value v) := by
  intro ps
  induction ps with
  | nil =>
    intro as env env' h
    cases as with
    | nil => simp [matchTerms] at h; subst h; exact ⟨Env.le_refl _, by simp⟩
    | cons => simp [matchTerms] at h
  | cons p ps ih =>
    intro as env env' h
    cases as with
    | nil => cases p <;> simp [matchTerms] at h
    | cons a as =>
      cases p with
      | constant c =>
        simp only [matchTerms] at h
        split at h
        · next e =>
          obtain ⟨le, eq⟩ := ih as env env' h
          refine ⟨le, fun fin hf => ?_⟩
          simp [eq fin hf, ← e, Model.value]
        · cases h
      | slot i =>
        simp only [matchTerms] at h
        split at h
        · next t ht =>
          split at h
          · next e =>
            subst e
            obtain ⟨le, eq⟩ := ih as env env' h
            refine ⟨le, fun fin hf => ?_⟩
            have hi := hf i t (le i t ht)
            simp [eq fin hf, Model.value, assign, hi]
          · cases h
        · next hn =>
          obtain ⟨le, eq⟩ := ih as _ env' h
          refine ⟨Env.le_trans (Env.le_set a hn) le, fun fin hf => ?_⟩
          have hi := hf i a (le i a (by simp [Env.set]))
          simp [eq fin hf, Model.value, assign, hi]

theorem matchAtom_sound (M : Model D) (v : Nat → D) {env env' : Env} {p row : Atom}
    (h : matchAtom env p row = some env') :
    env.le env' ∧ ∀ fin : Env, env'.le fin →
      M.sat v row → M.sat (assign M v fin) p := by
  unfold matchAtom at h
  split at h
  · next hr =>
    obtain ⟨le, eq⟩ := matchTerms_sound M v _ _ _ _ h
    refine ⟨le, fun fin hf hs => ?_⟩
    simpa [Model.sat, hr, eq fin hf] using hs
  · cases h

theorem matchBody_sound (M : Model D) (v : Nat → D) (trace : Array Atom) (step : Nat)
    (ht : ∀ a ∈ trace, M.sat v a) :
    ∀ (ps : List Atom) (inputs : List Nat) (env : Env) (work : Nat) (env' : Env)
      (work' : Nat), inputs.length = ps.length →
      matchBody trace step env work ps inputs = .ok (env', work') →
      env.le env' ∧ ∀ fin : Env, env'.le fin →
        ∀ p ∈ ps, M.sat (assign M v fin) p := by
  intro ps
  induction ps with
  | nil =>
    intro inputs env work env' work' _ h
    simp [matchBody] at h
    obtain ⟨rfl, _⟩ := h
    exact ⟨Env.le_refl _, by simp⟩
  | cons p ps ih =>
    intro inputs env work env' work' hl h
    cases inputs with
    | nil => simp at hl
    | cons n inputs =>
      simp only [matchBody] at h
      split at h
      · cases h
      · next row hrow =>
        split at h
        · cases h
        · split at h
          · cases h
          · next mid hm =>
            obtain ⟨le₁, s₁⟩ := matchAtom_sound M v hm
            obtain ⟨le₂, s₂⟩ := ih inputs mid _ env' work' (by simpa using hl) h
            refine ⟨Env.le_trans le₁ le₂, fun fin hf q hq => ?_⟩
            cases List.mem_cons.mp hq with
            | inl e =>
              subst e
              exact s₁ fin (Env.le_trans le₂ hf) (ht row (Array.mem_of_getElem? hrow))
            | inr hq => exact s₂ fin hf q hq

theorem instantiate_sound (M : Model D) (v : Nat → D) (env : Env) :
    ∀ (ts out : List Term), instantiate env ts = .ok out →
      out.map (M.value v) = ts.map (M.value (assign M v env)) := by
  intro ts
  induction ts with
  | nil => intro out h; simp [instantiate] at h; subst h; rfl
  | cons t ts ih =>
    intro out h
    simp only [instantiate] at h
    split at h
    · cases h
    · next u hu =>
      split at h
      · cases h
      · next rest hr =>
        cases h
        cases t with
        | constant c => simp at hu; subst hu; simp [ih rest hr, Model.value]
        | slot i => simp at hu; simp [ih rest hr, Model.value, assign, hu]

theorem applyRule_sound (M : Model D) (v : Nat → D) (rules : Array Rule)
    (hr : ∀ r ∈ rules, M.valid r) (trace : Array Atom)
    (ht : ∀ a ∈ trace, M.sat v a) {step work rule : Nat} {inputs : List Nat}
    {a : Atom} {work' : Nat}
    (h : applyRule rules trace step work rule inputs = .ok (a, work')) :
    M.sat v a := by
  unfold applyRule at h
  split at h
  · cases h
  · next r hget =>
    split at h
    · next hl =>
      split at h
      · cases h
      · next env w hb =>
        split at h
        · cases h
        · split at h
          · cases h
          · next terms hi =>
            cases h
            have body := (matchBody_sound M v trace step ht _ _ _ _ _ _ hl hb).2
              env (Env.le_refl env)
            have head := hr r (Array.mem_of_getElem? hget) _ body
            simpa [Model.sat, instantiate_sound M v env _ _ hi] using head
    · cases h

theorem runStep_sound (M : Model D) (v : Nat → D) (rules : Array Rule)
    (hr : ∀ r ∈ rules, M.valid r) (facts : Array Atom)
    (hf : ∀ a ∈ facts, M.sat v a) (ground : Bool) (trace : Array Atom)
    (ht : ∀ a ∈ trace, M.sat v a) {work : Nat} {step : Step} {a : Atom} {work' : Nat}
    (h : runStep rules facts ground trace work step = .ok (a, work')) :
    M.sat v a := by
  cases step with
  | assume n =>
    simp only [runStep] at h
    split at h
    · cases h
    · next fact hget =>
      split at h
      · cases h
      · cases h; exact hf _ (Array.mem_of_getElem? hget)
  | apply rule inputs => exact applyRule_sound M v rules hr trace ht h

theorem runSteps_sound (M : Model D) (v : Nat → D) (rules : Array Rule)
    (hr : ∀ r ∈ rules, M.valid r) (facts : Array Atom)
    (hf : ∀ a ∈ facts, M.sat v a) (ground : Bool) :
    ∀ (proof : List Step) (trace : Array Atom) (work : Nat) (out : Array Atom),
      (∀ a ∈ trace, M.sat v a) →
      runSteps rules facts ground trace work proof = .ok out →
      ∀ a ∈ out, M.sat v a := by
  intro proof
  induction proof with
  | nil => intro trace work out ht h; simp [runSteps] at h; subst h; exact ht
  | cons step rest ih =>
    intro trace work out ht h
    simp only [runSteps] at h
    split at h
    · cases h
    · next a w hs =>
      refine ih _ _ _ (fun b hb => ?_) h
      cases Array.mem_push.mp hb with
      | inl hb => exact ht b hb
      | inr e => subst e; exact runStep_sound M v rules hr facts hf ground trace ht hs

theorem replay_sound (M : Model D) (v : Nat → D) {rules : Array Rule}
    (hr : ∀ r ∈ rules, M.valid r) {facts : Array Atom}
    (hf : ∀ a ∈ facts, M.sat v a) {goal : Atom} {proof : List Step} {ground : Bool}
    {trace : Array Atom} (h : replay rules facts goal proof ground = .ok trace) :
    M.sat v goal ∧ ∀ a ∈ trace, M.sat v a := by
  unfold replay at h
  split at h
  · cases h
  · split at h
    · cases h
    · split at h
      · cases h
      · split at h
        · cases h
        · next out hrun =>
          split at h
          · next hback =>
            split at h
            · cases h
            · cases h
              have all := runSteps_sound M v rules hr facts hf ground proof #[] _ _
                (by simp) hrun
              exact ⟨all goal (Array.mem_of_back? hback), all⟩
          · cases h

/-- **An accepted certificate proves its goal.** In every model where the rules
are valid and the facts hold, the goal holds, and so does every line of the
returned trace. -/
theorem check_sound {rules : Array Rule} {facts : Array Atom} {goal : Atom}
    {proof : List Step} {trace : Array Atom}
    (h : check rules facts goal proof = .ok trace)
    (M : Model D) (v : Nat → D)
    (hr : ∀ r ∈ rules, M.valid r) (hf : ∀ a ∈ facts, M.sat v a) :
    M.sat v goal ∧ ∀ a ∈ trace, M.sat v a := by
  unfold check at h
  split at h
  · cases h
  · exact replay_sound M v hr hf h

/-- **An accepted rule follows from the theory.** It is valid in every model of
the rules, so it holds for every choice of values for its slots, including
choices that give two slots the same value. -/
theorem checkRule_sound {rules : Array Rule} {claim : Rule} {proof : List Step}
    {trace : Array Atom} (h : checkRule rules claim proof = .ok trace)
    (M : Model D) (hr : ∀ r ∈ rules, M.valid r) : M.valid claim := by
  intro v hb
  unfold checkRule at h
  split at h
  · cases h
  · split at h
    · cases h
    · exact (replay_sound M v hr (by simpa using hb) h).1

/-! ## The same result as a derivation

The least set of atoms that contains the facts and is closed under the rules. -/

def Term.subst (s : Nat → Term) : Term → Term
  | .constant c => .constant c
  | .slot i => s i

def Atom.subst (s : Nat → Term) (a : Atom) : Atom := ⟨a.relation, a.terms.map (·.subst s)⟩

inductive Derives (rules : Array Rule) (facts : Array Atom) : Atom → Prop where
  | fact : a ∈ facts → Derives rules facts a
  | rule (s : Nat → Term) : r ∈ rules →
      (∀ b ∈ r.body, Derives rules facts (b.subst s)) → Derives rules facts (r.head.subst s)

/-- The model whose values are terms and whose rows are the derivable ones. -/
def termModel (rules : Array Rule) (facts : Array Atom) : Model Term where
  constant := .constant
  holds r ts := Derives rules facts ⟨r, ts⟩

theorem termModel_sat (rules : Array Rule) (facts : Array Atom) (s : Nat → Term)
    (a : Atom) : (termModel rules facts).sat s a ↔ Derives rules facts (a.subst s) := by
  have : (termModel rules facts).value s = Term.subst s := by
    funext t; cases t <;> rfl
  unfold Model.sat
  rw [this]
  rfl

theorem Atom.subst_slot (a : Atom) : a.subst .slot = a := by
  have : Term.subst Term.slot = id := by funext t; cases t <;> rfl
  simp [Atom.subst, this]

/-- An accepted goal is derivable from the facts by the rules. -/
theorem check_derives {rules : Array Rule} {facts : Array Atom} {goal : Atom}
    {proof : List Step} {trace : Array Atom}
    (h : check rules facts goal proof = .ok trace) : Derives rules facts goal := by
  have := (check_sound h (termModel rules facts) .slot
    (fun r hr s hb => (termModel_sat _ _ s _).mpr
      (.rule s hr fun b m => (termModel_sat _ _ s _).mp (hb b m)))
    (fun a ha => (termModel_sat _ _ _ _).mpr (by simpa [Atom.subst_slot] using .fact ha))).1
  simpa [Atom.subst_slot] using (termModel_sat _ _ _ _).mp this

end Ebo.Kernel
