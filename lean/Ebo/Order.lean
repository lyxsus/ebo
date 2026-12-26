/- Structurally recursive stable ordering used by the exact evaluator. -/

namespace Ebo

/-- Put `x` before the first item that is not below it. Sorting by these insertions
keeps the order of equal items, and the kernel can run it. -/
def insertBy {α : Type} (le : α → α → Bool) (x : α) : List α → List α
  | [] => [x]
  | y :: rest => bif le x y then x :: y :: rest else y :: insertBy le x rest

def sortBy {α : Type} (le : α → α → Bool) (items : List α) : List α :=
  items.foldr (insertBy le) []

end Ebo
