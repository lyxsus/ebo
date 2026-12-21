"""Preflight the one-file example. The only executable entry uses a fixed fixture."""

import json
from dataclasses import dataclass
from pathlib import Path
from typing import cast

from lark import Token, Tree

from conformance.model import (
    Context,
    Profile,
    Query,
    View,
    instantiate,
    read_turtle,
    verify,
    vocabulary,
)
from grammar import parse


@dataclass(frozen=True)
class Read:
    resource: str


@dataclass(frozen=True)
class Snapshot:
    read: Read
    profile: Profile


@dataclass(frozen=True)
class Match:
    snapshot: Snapshot
    query: Query


@dataclass(frozen=True)
class Request:
    match: Match
    key: tuple[str, ...]


def local(node):
    if isinstance(node, Tree) and node.data == "ref":
        (name,) = node.children
        if isinstance(name, Token) and name.type == "NAME":
            return str(name)
    raise ValueError("expected a local name")


def labels(args):
    result = {}
    for arg in args:
        if not isinstance(arg, Tree) or arg.data != "named_arg":
            raise ValueError("expected a labeled argument")
        label, value = arg.children
        if str(label) in result:
            raise ValueError("duplicate label")
        result[str(label)] = value
    return result


def prepare(source: str) -> Request:
    """One static program with immutable definitions and a final why request.

    No callback or file path is available during this pass. Resource names are
    opaque manifest keys. Only the caller decides which dependency they name.
    """
    program = parse(source)
    resolve = vocabulary(program)
    bindings = {}
    for statement in program.children:
        if not isinstance(statement, Tree):
            raise TypeError("unsupported statement")
        if statement.data == "definition":
            head, expr = statement.children
            bindings[local(head)] = expr
        elif statement.data not in ("namespace", "call"):
            raise ValueError("unsupported statement")
    builtins = {"load", "snapshot", "match", "why"}
    if set(bindings) & builtins:
        raise ValueError("shadowing a built-in is outside this fixture")

    def term(node):
        if isinstance(node, Tree) and node.data == "ref" and node.children[0] in bindings:
            raise ValueError("use explicit RDF qualification for a shadowed term")
        return resolve(node)

    done = {}
    active = set()

    def lookup(name):
        if name in done:
            return done[name]
        if name not in bindings or name in active:
            raise ValueError(f"unresolved name or strict cycle at {name}")
        active.add(name)
        done[name] = lower(bindings[name])
        active.remove(name)
        return done[name]

    def lower(node):
        if not isinstance(node, Tree):
            raise TypeError("unsupported literal")
        if node.data == "ref":
            return lookup(local(node))
        if node.data == "pattern":
            return instantiate(source, node, term, {})
        if node.data != "call":
            raise ValueError("unsupported expression")
        head, *args = node.children
        op = local(head)
        if op == "load" and len(args) == 1:
            token = args[0]
            if isinstance(token, Token) and token.type == "STRING":
                return Read(json.loads(str(token)))
        if op == "snapshot" and len(args) == 2:
            read = lower(args[0])
            named = labels(args[1:])
            if isinstance(read, Read) and set(named) == {"infer"}:
                profile = local(named["infer"])
                if profile in ("none", "subclass"):
                    return Snapshot(read, cast(Profile, profile))
        if op == "match" and len(args) == 2:
            snapshot, query = map(lower, args)
            if isinstance(snapshot, Snapshot) and isinstance(query, Query):
                return Match(snapshot, query)
        if op == "why" and args:
            match = lower(args[0])
            named = labels(args[1:])
            if isinstance(match, Match):
                columns = tuple(v[1:] for v in match.query.outputs)
                if set(named) == set(columns):
                    return Request(match, tuple(term(named[name]) for name in columns))
        raise ValueError(f"unsupported call or invalid arguments at {op}")

    for name in bindings:
        if isinstance(lookup(name), Request):
            raise TypeError("expected an explicit observation")
    calls = [x for x in program.children if isinstance(x, Tree) and x.data == "call"]
    if len(calls) != 1 or calls[0] is not program.children[-1]:
        raise ValueError("expected one final observation")
    request = lower(calls[0])
    if not isinstance(request, Request):
        raise TypeError("expected a why request")
    return request


def observe(request: Request, grants):
    query = request.match.query
    snapshot = request.match.snapshot
    resource = snapshot.read.resource
    if resource not in grants:
        raise PermissionError("no host reader for the requested dependency")
    facts = read_turtle(grants[resource]())
    ctx = Context(facts, snapshot.profile)
    view = View(ctx)
    keys = sorted({k for k, _ in view.witnesses(query)})
    missing = {k: issues for k in keys if (issues := view.missing(query, k))}
    proofs = tuple(view.explain(query, request.key))
    if not all(verify(ctx, query, request.key, proof) for proof in proofs):
        raise AssertionError("invalid witness")
    return keys, missing, proofs


def main():
    root = Path(__file__).resolve().parents[1] / "examples"
    request = prepare((root / "review.rdfx").read_text(encoding="utf-8"))
    keys, missing, proofs = observe(
        request, {"./review.ttl": lambda: (root / "review.ttl").read_text(encoding="utf-8")}
    )
    if missing or not proofs:
        raise ValueError("incomplete reference fixture")
    print(
        json.dumps(
            {
                "columns": request.match.query.outputs,
                "keys": keys,
                "selected": request.key,
                "witnesses": [
                    {
                        "terms": dict(zip(proof.query.variables, proof.values, strict=True)),
                        "paths": [
                            [proof.context.occurrences[i] for i in path] for path in proof.paths
                        ],
                    }
                    for proof in proofs
                ],
            },
            indent=2,
        )
    )


if __name__ == "__main__":
    main()
