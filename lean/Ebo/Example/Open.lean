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

/-! The syntax tree of every file, and the proof that the program is what it means. -/
section
open Ebo.Syntax

def «1 source» : Syntax.Node :=
  (node
    1
    "Definition"
    "square ="
    [
      (node 2 "Parameters" "( )" [(node 3 "Parameter" "x" [])]),
      (node
        4
        "Binary"
        "*"
        [
          (node 5 "Reference" "x" [] (link := .node 3)),
          (node 6 "Reference" "x" [] (link := .node 3))])])

def «7 source» : Syntax.Node :=
  (node
    7
    "Definition"
    "shifted ="
    [
      (node 8 "Parameters" "( )" [(node 9 "Parameter" "x" [])]),
      (node
        10
        "Call"
        "( )"
        [
          (node 11 "Reference" "square" [] (link := .node 1)),
          (node
            12
            "Binary"
            "+"
            [
              (node 13 "Reference" "x" [] (link := .node 9)),
              (node
                14
                "Literal"
                "1"
                []
                (value := some (.typed "1" "http://www.w3.org/2001/XMLSchema#integer")))])])])

def «15 source» : Syntax.Node :=
  (node
    15
    "Definition"
    "expanded ="
    [
      (node 16 "Parameters" "( )" [(node 17 "Parameter" "t" [])]),
      (node
        18
        "Binary"
        "+"
        [
          (node
            19
            "Binary"
            "+"
            [
              (node
                20
                "Binary"
                "*"
                [
                  (node 21 "Reference" "t" [] (link := .node 17)),
                  (node 22 "Reference" "t" [] (link := .node 17))]),
              (node
                23
                "Binary"
                "*"
                [
                  (node
                    24
                    "Literal"
                    "2"
                    []
                    (value := some (.typed "2" "http://www.w3.org/2001/XMLSchema#integer"))),
                  (node 25 "Reference" "t" [] (link := .node 17))])]),
          (node
            26
            "Literal"
            "1"
            []
            (value := some (.typed "1" "http://www.w3.org/2001/XMLSchema#integer")))])])

def «27 source» : Syntax.Node :=
  (node
    27
    "Definition"
    "coincidence ="
    [
      (node 28 "Parameters" "( )" [(node 29 "Parameter" "x" [])]),
      (node
        30
        "Binary"
        "+"
        [
          (node
            31
            "Binary"
            "*"
            [
              (node
                32
                "Literal"
                "3"
                []
                (value := some (.typed "3" "http://www.w3.org/2001/XMLSchema#integer"))),
              (node 33 "Reference" "x" [] (link := .node 29))]),
          (node
            34
            "Literal"
            "1"
            []
            (value := some (.typed "1" "http://www.w3.org/2001/XMLSchema#integer")))])])

def «35 source» : Syntax.Node :=
  (node
    35
    "Definition"
    "distributed ="
    [
      (node
        36
        "Parameters"
        "( , , )"
        [
          (node 37 "Parameter" "x" []),
          (node 38 "Parameter" "y" []),
          (node 39 "Parameter" "z" [])]),
      (node
        40
        "Binary"
        "+"
        [
          (node
            41
            "Binary"
            "*"
            [
              (node 42 "Reference" "x" [] (link := .node 37)),
              (node 43 "Reference" "y" [] (link := .node 38))]),
          (node
            44
            "Binary"
            "*"
            [
              (node 45 "Reference" "x" [] (link := .node 37)),
              (node 46 "Reference" "z" [] (link := .node 39))])])])

def «47 source» : Syntax.Node :=
  (node
    47
    "Definition"
    "factored ="
    [
      (node
        48
        "Parameters"
        "( , , )"
        [
          (node 49 "Parameter" "a" []),
          (node 50 "Parameter" "b" []),
          (node 51 "Parameter" "c" [])]),
      (node
        52
        "Binary"
        "*"
        [
          (node 53 "Reference" "a" [] (link := .node 49)),
          (node
            54
            "Group"
            "( )"
            [
              (node
                55
                "Binary"
                "+"
                [
                  (node 56 "Reference" "b" [] (link := .node 50)),
                  (node 57 "Reference" "c" [] (link := .node 51))])])])])

def files : List Syntax.Node :=
  [
    (node
      0
      "Root"
      "open.ebo"
      [«1 source», «7 source», «15 source», «27 source», «35 source», «47 source»])]

end

#certify files program

#answers program

end Program
