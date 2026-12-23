import Ebo.Kernel
import Ebo.Polynomial

/-!
Reads certificate cases that the Rust code wrote, with the answer Rust gave,
and runs the Lean checkers on them. Any difference is an error.

A case is a sequence of words. Every list starts with its length.
See `crates/ebo-runtime/src/obligation.rs` for the writer.
-/

open Ebo

/-- The words, and how many have been read. -/
abbrev Parser := ReaderT (Array String) (StateT Nat (Except String))

def finished : Parser Bool := return (← get) ≥ (← read).size

def word : Parser String := do
  let i ← get
  let some w := (← read)[i]? | throw "unexpected end of input"
  set (i + 1)
  return w

def parsed (kind : String) (value : Option α) (w : String) : Parser α :=
  match value with
  | some v => return v
  | none => do throw s!"expected {kind} at word {← get}, found {w}"

def nat : Parser Nat := do let w ← word; parsed "a number" w.toNat? w
def int : Parser Int := do let w ← word; parsed "an integer" w.toInt? w

def list (item : Parser α) : Parser (List α) := do
  let mut items := #[]
  for _ in [0:← nat] do items := items.push (← item)
  return items.toList

namespace Kernel
open Ebo.Kernel

def term : Parser Term := do
  let w ← word
  let n := (w.drop 1).toNat?
  if w.startsWith "c" then parsed "a term" (n.map .constant) w
  else if w.startsWith "s" then parsed "a term" (n.map .slot) w
  else parsed "a term" none w

def atom : Parser Atom := return { relation := ← nat, terms := ← list term }
def rule : Parser Rule := return { body := ← list atom, head := ← atom }

def step : Parser Step := do
  match ← word with
  | "assume" => return .assume (← nat)
  | "apply" => return .apply (← nat) (← list nat)
  | w => parsed "a step" none w

def verdict : Parser (Result (Array Atom)) := do
  match ← word with
  | "accepted" => return .ok (← list atom).toArray
  | "Limit" => return .error .limit
  | "Empty" => return .error .empty
  | "FreeVariable" => return .error .freeVariable
  | "NonGround" => return .error .nonGround
  | "WrongGoal" => return .error .wrongGoal
  | "Assumption" => return .error (.assumption (← nat))
  | "Reference" => return .error (.reference (← nat))
  | "UnknownRule" => return .error (.unknownRule (← nat))
  | "Mismatch" => return .error (.mismatch (← nat))
  | "Unused" => return .error (.unused (← nat))
  | w => parsed "a verdict" none w

/-- Whether the certificate was accepted, and whether Rust and Lean agree on
the exact error or on every line of the trace. -/
def run (universal : Bool) : Parser (Bool × Bool) := do
  let rules := (← list rule).toArray
  let facts ← list atom
  let goal ← atom
  let proof ← list step
  let expected ← verdict
  let result :=
    if universal then checkRule rules ⟨facts, goal⟩ proof
    else check rules facts.toArray goal proof
  let same := match result, expected with
    | .ok a, .ok b => a == b
    | .error a, .error b => a == b
    | _, _ => false
  return (result.isOk, same)

end Kernel

namespace Polynomial
open Ebo.Polynomial

def row : Parser Row := do
  match ← word with
  | "input" => return .input (← nat)
  | "literal" => return .literal (← int)
  | "add" => return .add (← nat) (← nat)
  | "mul" => return .mul (← nat) (← nat)
  | "copy" => return .copy (← nat)
  | w => parsed "an operation" none w

def sample : Parser Sample := return { point := ← list int, lhs := ← int, rhs := ← int }

def run : Parser (Bool × Bool) := do
  let a ← list row
  let b ← list row
  let degrees ← list nat
  let samples ← list sample
  let expected ← word
  let accepted := !degrees.isEmpty && check a b degrees samples
  return (accepted, expected == if accepted then "accepted" else "rejected")

end Polynomial

structure Totals where
  accepted : Nat := 0
  rejected : Nat := 0

partial def cases (totals : Totals) : Parser Totals := do
  if ← finished then return totals
  let kind ← word
  let name ← word
  let (accepted, same) ← match kind with
    | "check" => Kernel.run false
    | "rule" => Kernel.run true
    | "identity" => Polynomial.run
    | w => throw s!"unknown case kind {w}"
  unless same do throw s!"Rust and Lean disagree on {kind} {name}"
  cases <| if accepted then { totals with accepted := totals.accepted + 1 }
    else { totals with rejected := totals.rejected + 1 }

def main (args : List String) : IO UInt32 := do
  let [file] := args | IO.eprintln "usage: ebo-lean-check FILE"; return 2
  let words := (← IO.FS.readFile file).split Char.isWhitespace |>.filter (· ≠ "") |>.toArray
  match (cases {}).run words |>.run 0 with
  | .error e => IO.eprintln s!"error: {e}"; return 1
  | .ok (t, _) =>
    if t.accepted + t.rejected = 0 then IO.eprintln "error: no cases"; return 1
    IO.println s!"Rust and Lean agree: {t.accepted} accepted, {t.rejected} rejected"
    return 0
