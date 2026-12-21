"""Executable specification for a finite positive pattern over one ground IRI graph.

The host supplies the Turtle bytes and profile. Only the pattern and vocabulary
are extracted from source. No imports, calls, effects or general evaluator.
"""

from collections import defaultdict, deque
from dataclasses import dataclass
from itertools import chain
from typing import Literal

import pyoxigraph as ox
from lark import Token, Tree

from grammar import parse

TYPE = "http://www.w3.org/1999/02/22-rdf-syntax-ns#type"
SUB = "http://www.w3.org/2000/01/rdf-schema#subClassOf"
type Triple = tuple[str, str, str]
type Profile = Literal["none", "subclass"]


def read_turtle(text: str) -> tuple[Triple, ...]:
    occurrences = []
    for q in ox.parse(input=text, format=ox.RdfFormat.TURTLE):
        terms = q.subject, q.predicate, q.object
        if not all(isinstance(t, ox.NamedNode) for t in terms):
            raise ValueError("reference fragment requires IRI terms")
        occurrences.append(tuple(t.value for t in terms))
    return tuple(occurrences)


@dataclass(frozen=True)
class Query:
    outputs: tuple[str, ...]
    atoms: tuple[Triple, ...]
    promises: tuple[tuple[str, str], ...] = ()

    def __post_init__(self):
        if any(p.startswith("?") for _, p, _ in self.atoms):
            raise ValueError("only fixed predicates in this fragment")
        if len(set(self.outputs)) != len(self.outputs):
            raise ValueError("duplicate output")
        if not set(self.outputs) <= set(self.variables):
            raise ValueError("unbound output")
        if any(v not in self.outputs or t.startswith("?") for v, t in self.promises):
            raise ValueError("expected a class name on a projected variable")

    @property
    def variables(self):
        return tuple(sorted({x for t in self.atoms for x in t if x.startswith("?")}))


def vocabulary(tree):
    """Resolve static RDF names in the examples, independently of any module loader."""
    vocab = {}
    for ns in tree.find_data("namespace"):
        *prefix, iri = ns.children
        if not isinstance(iri, Token) or iri.type != "IRI":
            raise ValueError("expected a concrete vocabulary")
        label = str(prefix[0]) if prefix else ""
        if label in vocab:
            raise ValueError("duplicate vocabulary")
        vocab[label] = ox.NamedNode(str(iri)[1:-1]).value

    def resolve(node):
        if isinstance(node, Tree) and node.data == "ref":
            (name,) = node.children
            if not isinstance(name, Token):
                raise ValueError("expected a single name")
            if name.type == "IRI":
                return ox.NamedNode(str(name)[1:-1]).value
            if name.type in ("NAME", "QUALIFIED"):
                label, _, suffix = str(name).rpartition("::")
                if label not in vocab:
                    raise ValueError(f"missing vocabulary for {name}")
                return ox.NamedNode(vocab[label] + suffix).value
        raise ValueError(f"unsupported reference {node}")

    return resolve


def fields(properties):
    for field in properties.children:
        pred, *objects = field.children
        for obj in objects:
            yield pred, obj


def pairs(source, tail):
    # Two classes and one short triple have the same punctuation-free Lark
    # children. Consult the original token. None stands for a class header.
    start = tail.meta.start_pos
    if source[start] == ":" and not source.startswith("::", start):
        for cls in tail.children:
            if not isinstance(cls, Tree) or cls.data != "fields":
                yield None, cls
    elif source[start] != "{":
        pred, obj = tail.children
        yield pred, obj
    for block in tail.children:
        if isinstance(block, Tree) and block.data == "fields":
            yield from fields(block.children[0])


def pattern_in(source: str) -> Query:
    """The single pattern must consist of IRI facts with simple fields or headers."""
    tree = parse(source)
    (pattern,) = tree.find_data("pattern")
    return instantiate(source, pattern, vocabulary(tree), {})


def instantiate(source, pattern, resolve, captures) -> Query:
    """The test host supplies any named captures as already resolved IRIs."""

    def term(node):
        if isinstance(node, Token):
            if node.type == "VAR":
                return str(node)
            if node.type == "CAPTURE":
                if node[1:] not in captures:
                    raise ValueError("unbound capture")
                return ox.NamedNode(captures[node[1:]]).value
        return resolve(node)

    outputs, atoms, promises = [], [], []
    for child in pattern.children:
        if isinstance(child, Tree) and child.data == "output":
            name, *hints = child.children
            outputs.append(term(name))
            promises.extend((term(name), term(hint)) for hint in hints)
            continue
        if not isinstance(child, Tree) or child.data != "pattern_fact":
            raise ValueError("expected a positive triple pattern")
        subject, tail = child.children
        for pred, obj in pairs(source, tail):
            atoms.append((term(subject), TYPE if pred is None else term(pred), term(obj)))
    return Query(tuple(outputs), tuple(atoms), tuple(promises))


@dataclass(frozen=True, eq=False)
class Context:
    # This object is the opaque snapshot token. Re-loading identical bytes makes
    # a new instance even when every asserted fact happens to compare equal.
    occurrences: tuple[Triple, ...]
    profile: Profile

    def __post_init__(self):
        if self.profile not in ("none", "subclass"):
            raise ValueError("unsupported profile")


@dataclass(frozen=True)
class Certificate:
    context: Context
    query: Query
    values: tuple[str, ...]  # All variables, in Query.variables order.
    paths: tuple[tuple[int, ...], ...]  # One assertion chain per atom.


def verify(ctx: Context, query: Query, key: tuple[str, ...], proof: Certificate) -> bool:
    """Replay one body witness against raw occurrences, without trusting the matcher.

    Completeness of the set of rows and output promises are separate obligations.
    """
    if proof.context is not ctx or query != proof.query:
        return False
    if len(query.variables) != len(proof.values) or len(query.atoms) != len(proof.paths):
        return False
    env = dict(zip(query.variables, proof.values, strict=True))
    if tuple(env[v] for v in query.outputs) != key:
        return False
    for atom, path in zip(query.atoms, proof.paths, strict=True):
        if not path or any(type(i) is not int or not 0 <= i < len(ctx.occurrences) for i in path):
            return False
        s, p, obj = ctx.occurrences[path[0]]
        for i in path[1:]:
            if p != TYPE or ctx.profile != "subclass":
                return False
            child, edge, parent = ctx.occurrences[i]
            if child != obj or edge != SUB:
                return False
            obj = parent
        if (s, p, obj) != tuple(env.get(x, x) for x in atom):
            return False
    return True


class View:
    """A bounded model of the read interface. Keeps one predecessor per type."""

    def __init__(self, ctx: Context):
        self.ctx = ctx
        self.sources = defaultdict(list)
        for i, row in enumerate(ctx.occurrences):
            self.sources[row].append(i)
        self.parent = {}
        if ctx.profile == "subclass":
            up = defaultdict(list)
            frontier = deque()
            for t in sorted(self.sources):
                if t[1] == SUB:
                    up[t[0]].append(t)
                if t[1] == TYPE:
                    frontier.append(t)
            while frontier:
                row = frontier.popleft()
                for edge in up[row[2]]:
                    inferred = row[0], TYPE, edge[2]
                    if inferred not in self.sources and inferred not in self.parent:
                        self.parent[inferred] = row, edge
                        frontier.append(inferred)

        self.index = defaultdict(list)
        for row in chain(self.sources, self.parent):
            s, p, o = row
            for key in [(s, p, o), (s, p, None), (None, p, o), (None, p, None)]:
                self.index[key].append(row)

    def path(self, row: Triple) -> tuple[int, ...]:
        edges = []
        while row in self.parent:
            row, edge = self.parent[row]
            edges.append(self.sources[edge][0])
        return (self.sources[row][0], *reversed(edges))

    def missing(self, query: Query, key: tuple[str, ...]):
        env = dict(zip(query.outputs, key, strict=True))
        return {
            (env[v], TYPE, cls)
            for v, cls in query.promises
            if (env[v], TYPE, cls) not in self.index
        }

    def witnesses(
        self, query: Query, key: tuple[str, ...] | None = None, *, stats=None, reorder=True
    ):
        """A bound key restricts the search for why(). Select the smallest bucket."""
        initial = {} if key is None else dict(zip(query.outputs, key, strict=True))

        def bucket(atom, bindings):
            lookup = tuple(bindings.get(x) if x.startswith("?") else x for x in atom)
            return self.index.get(lookup, ())

        def search(pending, env):
            if not pending:
                yield env
                return
            pick = (
                min(pending, key=lambda i: (len(bucket(query.atoms[i], env)), i))
                if reorder
                else min(pending)
            )
            atom = query.atoms[pick]
            for row in bucket(atom, env):
                if stats is not None:
                    stats["visits"] += 1
                new = env.copy()
                for x, value in zip(atom, row, strict=True):
                    if x.startswith("?") and new.setdefault(x, value) != value:
                        break
                else:
                    yield from search(pending - {pick}, new)

        for env in search(frozenset(range(len(query.atoms))), initial):
            yield tuple(env[v] for v in query.outputs), tuple(env[v] for v in query.variables)

    def explain(self, query: Query, key: tuple[str, ...]):
        for _, values in self.witnesses(query, key):
            env = dict(zip(query.variables, values, strict=True))
            paths = tuple(self.path((env.get(s, s), p, env.get(o, o))) for s, p, o in query.atoms)
            yield Certificate(self.ctx, query, values, paths)
