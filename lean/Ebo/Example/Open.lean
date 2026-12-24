/- open.ebo, written by `ebo proof lean`. -/
import Ebo.Answers

namespace Program
open Ebo

def «square 1» : Expr :=
  (.lam [3 /- x -/] (.bin .mul (.name 3 /- x -/) (.name 3 /- x -/)))

def «shifted 7» : Expr :=
  (.lam
    [9 /- x -/]
    (.call (.name 1 /- square -/) [(.bin .add (.name 9 /- x -/) (.int 1))]))

def «expanded 15» : Expr :=
  (.lam
    [17 /- t -/]
    (.bin
      .add
      (.bin
        .add
        (.bin .mul (.name 17 /- t -/) (.name 17 /- t -/))
        (.bin .mul (.int 2) (.name 17 /- t -/)))
      (.int 1)))

def «coincidence 27» : Expr :=
  (.lam [29 /- x -/] (.bin .add (.bin .mul (.int 3) (.name 29 /- x -/)) (.int 1)))

def «distributed 35» : Expr :=
  (.lam
    [37 /- x -/, 38 /- y -/, 39 /- z -/]
    (.bin
      .add
      (.bin .mul (.name 37 /- x -/) (.name 38 /- y -/))
      (.bin .mul (.name 37 /- x -/) (.name 39 /- z -/))))

def «factored 47» : Expr :=
  (.lam
    [49 /- a -/, 50 /- b -/, 51 /- c -/]
    (.bin .mul (.name 49 /- a -/) (.bin .add (.name 50 /- b -/) (.name 51 /- c -/))))

def results : List (String × Expr) :=
  []

def statements : List Expr :=
  []

def program : Ebo.Program where
  defs := [
    (1, «square 1»),
    (7, «shifted 7»),
    (15, «expanded 15»),
    (27, «coincidence 27»),
    (35, «distributed 35»),
    (47, «factored 47»)]
  results := results
  statements := statements

/-! The numbers of the definitions in the first file. -/
namespace Names
def «square» : Nat := 1
def «shifted» : Nat := 7
def «expanded» : Nat := 15
def «coincidence» : Nat := 27
def «distributed» : Nat := 35
def «factored» : Nat := 47
end Names

#answers program

end Program
