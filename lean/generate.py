"""Random Ebo programs for programs.py. A seed always gives the same ones.

A third of them query random graphs. A third compute with functions, blocks and
lists, whose names often shadow each other. The last third compute with tensors.
Some programs of each kind fail.
"""

import random

NODES = ["a", "b", "c", "d"]
PREDICATES = ["p", "q", "r"]
LITERALS = ["1", "01", '"1"', '"x"', '"x"@en', '"x"@EN', "true", "1.5", "-2", '"x"^^<urn:t>']
COLUMNS = ["?x", "?y", "?z"]
QUERY = """...std::prelude.
...std::collections.
...std::rdf::prelude.
:: = <urn:x:>.
"""


# ---- Graphs and patterns ----


def thing(r, depth):
    kind = r.random()
    if kind < 0.5:
        return r.choice(NODES)
    if kind < 0.65:
        return r.choice(["_:m", "_:n"])
    if kind < 0.85 or depth == 0:
        return r.choice(LITERALS)
    if kind < 0.93:
        return f"{{ {r.choice(PREDICATES)} {thing(r, depth - 1)} }}"
    if kind < 0.97:
        return "[" + ", ".join(thing(r, depth - 1) for _ in range(r.randint(0, 3))) + "]"
    return f"<<({r.choice(NODES)} {r.choice(PREDICATES)} {r.choice(NODES)})>>"


def graph(r):
    facts = []
    for _ in range(r.randint(0, 7)):
        subject = r.choice(NODES + ["_:m", "_:n"])
        if r.random() < 0.1:
            facts.append(f"{subject}: K.")
        else:
            things = ", ".join(thing(r, 2) for _ in range(r.randint(1, 2)))
            facts.append(f"{subject} {{ {r.choice(PREDICATES)} {things} }}.")
    return "graph { " + " ".join(facts) + " }"


def pattern(r, columns, wrong):
    """A pattern with these columns. Sometimes one of them is not bound."""
    names = columns + r.sample(["?u", "?v"], r.randint(0, 2))
    atoms = []
    for _ in range(r.randint(1, 3)):
        subject = r.choice(names + ["?x", r.choice(NODES)])
        if r.random() < 0.1:
            atoms.append(f"{subject}: K.")
            continue
        other = r.choice(names * 2 + [r.choice(NODES), r.choice(LITERALS), "$cap"])
        atoms.append(f"{subject} {r.choice(PREDICATES)} {other}.")
    text = " ".join(atoms)
    if not wrong:
        text += "".join(f" ?x p {c}." for c in columns if c not in text.replace(".", "").split())
    return f"pattern({', '.join(columns)}) {{ {text} }}"


def plan(r, columns, depth, wrong):
    kind = r.random() if depth else 0
    if wrong and r.random() < 0.15:
        columns = r.sample(COLUMNS, r.randint(1, 2))
    if kind < 0.35:
        return pattern(r, columns, wrong)
    if kind < 0.55:
        op = r.choice(["|", "|", "&"])
        return f"({plan(r, columns, depth - 1, wrong)} {op} {plan(r, columns, depth - 1, wrong)})"
    if kind < 0.65:
        # A join of two different sets of columns, brought back by a projection.
        more = r.sample(COLUMNS, r.randint(1, 3))
        less = [c for c in columns if c not in more]
        joined = f"({plan(r, more, depth - 1, wrong)} & {plan(r, less, depth - 1, wrong)})"
        return f"project({', '.join([joined, *columns])})"
    if kind < 0.8:
        more = columns + [c for c in COLUMNS if c not in columns][: r.randint(0, 1)]
        r.shuffle(more)
        return f"project({', '.join([plan(r, more, depth - 1, wrong), *columns])})"
    if kind < 0.9 and len(columns) < 3:
        extra = next(c for c in COLUMNS if c not in columns)
        inner = plan(r, columns + [extra], depth - 1, wrong)
        count = r.randint(0 if wrong else 1, 2)
        return f"atLeast({inner}, {count}, by: [{', '.join(columns)}], distinct: {extra})"
    keys = r.sample(columns, r.randint(0, len(columns)))
    return f"({plan(r, columns, depth - 1, wrong)} - {plan(r, keys, depth - 1, wrong)})"


def query(r):
    wrong = r.random() < 0.15
    lines = [f"g = {graph(r)}.", f"h = {graph(r)}.", f"cap = {r.choice(['::a', '1', 'g', '[1]'] if wrong else ['::a', '::b', '1'])}."]
    for i in range(1 if wrong else 4):
        columns = r.sample(COLUMNS, r.randint(0, 3))
        lines.append(f"P{i} = {plan(r, columns, 3, wrong)}.")
        closed = r.choice(["complete: true", "complete: true", "complete: [::p, ::q]"])
        view = r.choice(["g", "h", f"snapshot(g, {closed})", f"snapshot(h, {closed})"])
        lines.append(f"match({view}, P{i}).")
    lines.append("g == h.")
    lines.append("count(g).")
    return QUERY + "\n".join(lines) + "\n"


# ---- Expressions ----


class Scope:
    """The names in scope, with the kind of each: int, bool, text, list or a function."""

    def __init__(self, names):
        self.names = names

    def of(self, kind):
        return [n for n, k in self.names.items() if k == kind]

    def with_(self, **more):
        return Scope({**self.names, **more})


def name(r):
    # So few names shadow each other all the time.
    return r.choice(["a", "b", "c", "d"])


def expression(r, kind, scope, depth):
    """An expression that is mostly of this kind."""
    known = scope.of(kind)
    if known and r.random() < 0.35:
        return r.choice(known)
    if depth <= 0:
        return leaf(r, kind)
    e = lambda k, s=scope: expression(r, k, s, depth - 1)
    common = r.random()
    if common < 0.1:
        return f"if({e('bool')}, {e(kind)}, {e(kind)})"
    if common < 0.17:
        return f"if {{ {e('bool')} => {e(kind)}; {e('bool')} => {e(kind)}; else => {e(kind)} }}"
    if common < 0.3:
        return block(r, kind, scope, depth)
    if common < 0.38:
        x = name(r)
        return f"({x} => {e(kind, scope.with_(**{x: 'int'}))})({e('int')})"
    if common < 0.43:
        return f"[{e(kind)}, {e(kind)}][{r.choice(['0', '1', '1', e('int')])}]"
    if common < 0.48:
        return f"(m: {e(kind)}, n: {e('int')})::m"
    functions = scope.of("function")
    if kind == "int":
        if functions and common < 0.68:
            return called(r, r.choice(functions), e)
        if common < 0.74:
            return f"count({e('list')})"
        if common < 0.78:
            return f"({e('int')} / {e('int')})"
        return f"({e('int')} {r.choice('+-*')} {e('int')})"
    if kind == "bool":
        if common < 0.75:
            k = r.choice(["int", "int", "text", "list", "bool"])
            return f"({e(k)} {r.choice(['==', '!='] + ['<', '<=', '>', '>='] * (k == 'int'))} {e(k)})"
        if common < 0.8:
            return f"!({e('bool')})"
        return f"({e('bool')} {r.choice(['&', '|', 'implies'])} {e('bool')})"
    if kind == "list":
        x, y = name(r), name(r)
        inner = scope.with_(**{x: "int"})
        if common < 0.65:
            return f"[{e('int', inner)} for {x} in {e('list')}]"
        if common < 0.8:
            return f"[{e('int', inner)} for {x} in {e('list')} if {e('bool', inner)}]"
        if common < 0.88:
            both = inner.with_(**{y: "int"})
            return f"[{e('int', both)} for {x} in {e('list')} for {y} in {e('list', inner)}]"
        return "[" + ", ".join(e("int") for _ in range(r.randint(0, 3))) + "]"
    return leaf(r, kind)


def leaf(r, kind):
    if kind == "int":
        return str(r.choice([0, 1, 1, 2, 2, 3, 5]))
    if kind == "bool":
        return r.choice(["true", "false"])
    if kind == "text":
        return r.choice(['"a"', '"b"', '""'])
    return r.choice(["[1, 2]", "[]", "[3]"])


def called(r, f, e):
    """A call of a function of two parameters, `one` and `two`."""
    a, b = e("int"), e("int")
    return f + r.choice([f"({a}, {b})", f"(one: {a}, two: {b})", f"(two: {a}, one: {b})", f"({a}, two: {b})"])


def definitions(r, scope, depth):
    names = r.sample(["a", "b", "c", "d"], r.randint(1, 3))
    lines = []
    for n in names:
        kind = r.choice(["int", "int", "bool", "list", "function"])
        # A definition sees the outer names and the ones before it.
        outer = Scope({k: v for k, v in scope.names.items() if k not in names or k in names[: names.index(n)]})
        if kind == "function":
            inside = outer.with_(one="int", two="int")
            lines.append(f"{n}(one, two) = {expression(r, 'int', inside, depth - 1)}.")
        else:
            lines.append(f"{n} = {expression(r, kind, outer, depth - 1)}.")
        scope = scope.with_(**{n: kind})
    return lines, scope


def block(r, kind, scope, depth):
    lines, inner = definitions(r, scope, depth)
    r.shuffle(lines)
    return "{ " + " ".join(lines) + f" {expression(r, kind, inner, depth - 1)} }}"


def computation(r):
    lines, scope = definitions(r, Scope({}), 3)
    kind = r.choice(["int", "bool", "list", "text"])
    lines.append(f"{expression(r, kind, scope, 4)}.")
    return "...std::prelude.\n...std::collections.\n" + "\n".join(lines) + "\n"


# ---- Tensors ----

TENSORS = """...std::prelude.
...std::types.
...std::tensor.
...std::math.
...std::nn.
"""
# Numbers that lose digits, are too small for all digits or come near the largest one.
EDGES = ["0", "1", "-1", "2", "3", "0.1", "0.2", "-0.3", "1 / 3", "16777217", "-16777216", "1e-3",
         "1e-30", "1e-45", "3e-45", "1.1754942e-38", "7e37", "-1e38", "0.5", "2.5", "123.456"]


def number(r):
    return r.choice(EDGES) if r.random() < 0.6 else f"{r.uniform(-9, 9):.{r.randint(1, 9)}f}"


def nested(r, shape, cell):
    if not shape:
        return cell(r)
    return "[" + ", ".join(nested(r, shape[1:], cell) for _ in range(shape[0])) + "]"


def dense(r, dtype, shape):
    return dtype + (nested(r, shape, number) if shape else "[1][0]")


def stretched(r, shape):
    """A shape that broadcasts with this one, or sometimes another one."""
    if r.random() < 0.05:
        return [r.randint(1, 4) for _ in shape]
    out = [1 if r.random() < 0.3 else d for d in shape]
    return out[r.randint(0, len(out) - 1) :]


def tensor(r, dtype, shape, depth):
    """An expression that has this dtype and shape, unless it fails."""
    kind = r.random() if depth else 0
    e = lambda s: tensor(r, dtype, s, depth - 1)
    if kind < 0.2:
        other = "Float64" if dtype == "Float32" else "Float32"
        return dense(r, other if r.random() < 0.02 else dtype, shape)
    if kind < 0.45:
        a, b = e(shape), e(stretched(r, shape))
        if r.random() < 0.5:
            a, b = b, a
        return f"({a} {r.choice('+-*/')} {b})"
    if kind < 0.6:
        a, b = e(shape), number(r)
        if r.random() < 0.5:
            a, b = b, a
        return f"(({a}) {r.choice('+-**/')} ({b}))"
    if kind < 0.65:
        return f"(-{e(shape)})"
    if kind < 0.75 and len(shape) >= 2:
        i, j = r.randrange(len(shape)), r.randrange(len(shape))
        inner = list(shape)
        inner[i], inner[j] = inner[j], inner[i]
        return f"transpose({e(inner)}, {i}, {j})"
    if kind < 0.9 and len(shape) >= 2:
        k = r.randint(1, 9)
        *batch, m, n = shape
        return f"({e([*batch, m, k])} @ {e([*(batch if r.random() < 0.6 else []), k, n])})"
    if kind < 0.95 and len(shape) == 2:
        return f'dequantize(quantize({e(shape)}, "{r.choice(["Int4", "Int8"])}"))'
    size = 1
    for d in shape:
        size *= d
    return f"reshape({e([size])}, {shape})"


def reduced(r, value, shape):
    kind = r.randint(0, 7)
    if kind < 3:
        return f'reduceSum({value}, "{["left", "pairwise", "wide"][kind]}")'
    if kind == 3:
        return f"(mean({value}) * {number(r)} - sum({value}))"
    if kind == 4:
        return f"{value}[{', '.join(str(r.randrange(d + (r.random() < 0.1))) for d in shape)}]"
    if kind == 5:
        return f"({value} == {value})"
    if kind == 6:
        return f"toList({value})"
    return value


def dense_program(r):
    lines = []
    for i in range(4):
        if r.random() < 0.15:
            sign, bits = r.choice(["", "U"]), r.choice([1, 3, 4, 8, 16, 32, 64])
            top = 2 ** (bits if sign else bits - 1)
            low = 0 if sign else -top
            pick = lambda r: str(r.choice([low, top - 1, 0 if sign else -1, low + r.randrange(top - low)]) + (r.random() < 0.02))
            value = f"{sign}Int{bits}" + nested(r, [r.randint(1, 3) for _ in range(r.randint(1, 3))], pick)
            lines.append(f"r{i} = {r.choice(['', 'toFloat32'])}({value}).")
            continue
        dtype = r.choice(["Float32", "Float32", "Float64"])
        shape = [r.randint(1, 4) for _ in range(r.randint(1, 3))]
        lines.append(f"t{i} = {tensor(r, dtype, shape, 3)}.")
        lines.append(f"r{i} = {reduced(r, f't{i}', shape)}.")
    return TENSORS + "\n".join(lines) + "\n"


# ---- All kinds ----


def programs(seed, count):
    for i in range(count):
        r = random.Random(f"{seed}/{i}")
        yield (computation, query, dense_program)[i % 3](r)
