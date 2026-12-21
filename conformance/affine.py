"""Exact, finite observation summaries. Each row is one feature on all worlds."""

from dataclasses import dataclass
from fractions import Fraction

type Row = tuple[int | Fraction, ...]
type Edit = tuple[int, ...]  # old world index -> new index
type Matrix = tuple[Row, ...]


def pull(row: Row, edit: Edit) -> Row:
    return tuple(row[i] for i in edit)


def apply(matrix: Matrix, vector: Row) -> Row:
    return tuple(sum(a * b for a, b in zip(row, vector, strict=True)) for row in matrix)


def exact(matrix: Matrix, width: int) -> bool:
    return all(len(row) == width and all(type(x) in (int, Fraction) for x in row) for row in matrix)


def total(edits: dict[str, Edit], n: int) -> bool:
    return all(
        len(e) == n and all(type(j) is int and 0 <= j < n for j in e) for e in edits.values()
    )


def unit(n: int, j: int) -> Row:
    return tuple(int(i == j) for i in range(n))


class Span:
    """Retain original measurements. Each reduced pivot has a linear recipe."""

    def __init__(self):
        self.rows = []
        self.pivots = []

    def reduce(self, row: Row):
        rest = list(map(Fraction, row))
        coefficients = [Fraction(0)] * len(self.rows)
        for column, pivot, recipe in self.pivots:
            scale = rest[column]
            if scale:
                for i, value in enumerate(pivot):
                    rest[i] -= scale * value
                for i, value in enumerate(recipe):
                    coefficients[i] += scale * value
        return rest, coefficients

    def add(self, row: Row):
        residual, weights = self.reduce(row)
        for column, value in enumerate(residual):
            if value:
                pivot = tuple(x / value for x in residual)
                recipe = (*(-x / value for x in weights), Fraction(1) / value)
                self.pivots.append((column, pivot, recipe))
                self.rows.append(row)
                return True
        return False

    def coordinates(self, row: Row) -> Row:
        rest, weights = self.reduce(row)
        if any(rest):
            raise ValueError("missing measurement")
        return tuple(weights)

    def unique_null_direction(self) -> Row:
        """Solve the homogeneous equations when the solution is unique up to scale."""
        if not self.rows or len(self.rows[0]) != len(self.pivots) + 1:
            raise ValueError("expected one free coefficient")
        return self.null_basis()[0]

    def null_basis(self) -> Matrix:
        """A direction per free column of a nonempty homogeneous system."""
        free = set(range(len(self.rows[0]))) - {i for i, _, _ in self.pivots}
        basis = []
        for j in sorted(free):
            solution = list(unit(len(self.rows[0]), j))
            for i, pivot, _ in reversed(self.pivots):
                solution[i] = -sum(a * b for a, b in zip(pivot, solution, strict=True))
            basis.append(tuple(solution))
        return tuple(basis)


@dataclass(frozen=True)
class Summary:
    basis: Matrix  # Includes the constant 1, free for normalized inputs.
    decoder: Matrix
    updates: dict[str, Matrix]
    origins: tuple[tuple[tuple[str, ...], int], ...]  # edit word and observer index
    columns: tuple[int, ...]  # square submatrix of basis
    inverse: Matrix  # independently checkable lower bound

    @property
    def states(self):
        return set(zip(*self.basis, strict=True))

    def distinguish(self, i: int, j: int):
        """The first distinguishing row found in breadth-first order."""
        for row, origin in zip(self.basis, self.origins, strict=True):
            if row[i] != row[j]:
                return origin
        return None


def synthesize(goals: Matrix, edits: dict[str, Edit]) -> Summary:
    """Close the row span under primitive edits. No history bound or list of histories."""
    if not goals:
        raise ValueError("an observation is required")
    n = len(goals[0])
    if not n or not exact(goals, n):
        raise ValueError("expected exact rectangular observation rows")
    if not total(edits, n):
        raise ValueError("edit must be a total transition on these worlds")
    span = Span()
    span.add((1,) * n)
    origins: list[tuple[tuple[str, ...], int]] = [((), -1)]
    for j, goal in enumerate(goals):
        if span.add(goal):
            origins.append(((), j))
    head = 1
    while head < len(span.rows):
        word, observer = origins[head]
        for name, edit in edits.items():
            if span.add(pull(span.rows[head], edit)):
                origins.append(((name, *word), observer))
        head += 1
    basis = tuple(span.rows)
    decoder = tuple(span.coordinates(row) for row in goals)
    updates = {
        label: tuple(span.coordinates(pull(row, edit)) for row in basis)
        for label, edit in edits.items()
    }
    columns = tuple(j for j, _, _ in span.pivots)
    square = Span()
    for row in basis:
        square.add(pull(row, columns))
    inverse = tuple(square.coordinates(unit(len(basis), i)) for i in range(len(basis)))
    return Summary(basis, decoder, updates, tuple(origins), columns, inverse)


def certifies(plan: Summary, goals: Matrix, edits: dict[str, Edit]) -> bool:
    """Replay decoding, updates, feature origins and an inverse minor. No search."""
    if not goals or not goals[0] or not plan.basis or set(edits) != set(plan.updates):
        return False
    n = len(goals[0])
    d = len(plan.basis)
    if not exact((*goals, *plan.basis), n) or plan.basis[0] != (1,) * n:
        return False
    if not total(edits, n) or len(plan.decoder) != len(goals) or len(plan.origins) != d:
        return False
    if any(len(mat) != d for mat in (plan.inverse, *plan.updates.values())):
        return False
    if not all(exact(mat, d) for mat in (plan.decoder, plan.inverse, *plan.updates.values())):
        return False
    if len(plan.columns) != d or any(type(i) is not int or not 0 <= i < n for i in plan.columns):
        return False
    if plan.origins[0] != ((), -1):
        return False
    for row, (word, index) in zip(plan.basis[1:], plan.origins[1:], strict=True):
        if type(index) is not int or not 0 <= index < len(goals):
            return False
        expected = goals[index]
        for name in reversed(word):
            if name not in edits:
                return False
            expected = pull(expected, edits[name])
        if expected != row:
            return False
    columns = tuple(zip(*plan.basis, strict=True))
    if any(apply(plan.inverse, columns[i]) != unit(d, j) for j, i in enumerate(plan.columns)):
        return False
    for i, vector in enumerate(columns):
        if apply(plan.decoder, vector) != tuple(row[i] for row in goals):
            return False
        for label, edit in edits.items():
            if apply(plan.updates[label], vector) != columns[edit[i]]:
                return False
    return True
