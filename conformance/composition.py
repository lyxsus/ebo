"""Small exact searches over observations of sequences. No user code execution."""

from dataclasses import dataclass
from fractions import Fraction
from functools import cache
from itertools import combinations, product
from operator import add, mul, sub, truediv

from conformance.affine import Matrix, Row, Span, apply, unit

OPS = {"+": add, "-": sub, "*": mul, "/": truediv}


def expressions(inputs, budget):
    """Keep the cheapest expression for each exact vector of sample values."""
    levels = [[] for _ in range(budget + 1)]
    seen = set()

    def record(size, name, values):
        if values not in seen:
            seen.add(values)
            levels[size].append((name, values))

    for name, values in inputs.items():
        record(0, name, tuple(map(Fraction, values)))
    for size in range(1, budget + 1):
        for i in range(size):
            for (a, x), (b, y) in product(levels[i], levels[size - 1 - i]):
                for symbol, op in OPS.items():
                    if symbol == "/" and 0 in y:
                        continue
                    record(size, f"({a}{symbol}{b})", tuple(map(op, x, y)))
    return levels


def anchors(matrix: Matrix):
    s = Span()
    indices = []
    for i, row in enumerate(matrix):
        if s.add(row):
            indices.append(i)
    if len(indices) != len(matrix[0]):
        raise ValueError("insufficient independent anchors")
    inverse = tuple(s.coordinates(unit(len(indices), j)) for j in range(len(indices)))
    return tuple(indices), inverse


def transpose(m: Matrix) -> Matrix:
    return tuple(zip(*m, strict=True))


def matmul(a: Matrix, b: Matrix) -> Matrix:
    return transpose(tuple(apply(a, x) for x in transpose(b)))


def fit(row: Row, n: int, indices, inverse: Matrix) -> Matrix:
    """Recover C from observed values on a square anchor set F = V C Vᵀ."""
    square = tuple(tuple(row[n + n * i + j] for j in indices) for i in indices)
    return matmul(matmul(inverse, square), transpose(inverse))


def table(row, n):
    return tuple(row[n + n * i : n + n * (i + 1)] for i in range(n))


def space(rows, n):
    """A necessary bound. All singleton values and pair slices live in one span."""
    s = Span()
    s.add((1,) * n)
    for row in rows:
        s.add(row[:n])
    if len(s.rows) != len(rows) + 1:
        return False
    for row in rows:
        pairs = table(row, n)
        for part in (*pairs, *transpose(pairs)):
            if s.add(part):
                return False
    return True


@dataclass(frozen=True)
class Algebra:
    names: tuple[str, ...]
    forms: tuple[Matrix, ...]  # includes the leading homogeneous coordinate

    def merge(self, x: Row, y: Row) -> Row:
        return tuple(apply((x,), apply(form, y))[0] for form in self.forms)

    def associative(self):
        # Both bracketings are trilinear in homogeneous coordinates.
        d = len(self.forms)
        basis = tuple(unit(d, i) for i in range(d))
        return all(
            self.merge(self.merge(a, b), c) == self.merge(a, self.merge(b, c))
            for a, b, c in product(basis, repeat=3)
        )


def closure(columns, n):
    """Fit a joint merge in at most two coordinates, keeping singleton anchors."""
    candidates = []
    for name, row in columns:
        # With up to two features and a constant, any one feature needs rank <= 3.
        span = Span()
        span.add((1,) * n)
        pairs = table(row, n)
        for part in (row[:n], *pairs, *transpose(pairs)):
            span.add(part)
            if len(span.rows) > 3:
                break
        if len(span.rows) <= 3:
            candidates.append((name, row))
    for k in (1, 2):
        for choice in combinations(candidates, k):
            names, rows = zip(*choice, strict=True)
            if not space(rows, n):
                continue
            one = (1,) * (n + n * n)
            states = transpose((one, *rows))
            indices, inverse = anchors(states[:n])
            forms = tuple(fit(row, n, indices, inverse) for row in (one, *rows))
            yield len(candidates), Algebra(names, forms), states


@cache
def programs(n, size):
    if size == 0:
        return tuple(range(n))
    return tuple(
        (op, a, b)
        for i in range(size)
        for a, b in product(programs(n, i), programs(n, size - 1 - i))
        for op in OPS
    )


def run(expr, values):
    if isinstance(expr, int):
        return values[expr]
    op, x, y = expr
    return OPS[op](run(x, values), run(y, values))


def decoders(inputs, outputs, budget):
    """Enumerate arithmetic trees. Reject ambiguous input states before search."""
    bindings = {}
    for row, value in zip(inputs, outputs, strict=True):
        if bindings.setdefault(row, value) != value:
            return
    for size in range(budget + 1):
        for program in programs(len(inputs[0]), size):
            try:
                if all(run(program, row) == value for row, value in bindings.items()):
                    yield program
            except ZeroDivisionError:
                continue
