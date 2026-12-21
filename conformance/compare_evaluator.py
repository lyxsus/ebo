"""Run the Rust CLI from another directory and replay its answers against the Python model."""

import argparse
import csv
import json
import subprocess
from collections import Counter
from itertools import permutations
from pathlib import Path
from tempfile import TemporaryDirectory

from conformance.check_review import FACTS, GRAPHS, HERE, LOGIC, SOURCE, TTL
from conformance.model import TYPE
from conformance.request import observe, prepare


def turtle(rows):
    return "".join(f"<{s}> <{p}> <{o}> .\n" for s, p, o in rows)


def selections():
    with (HERE / "review.tsv").open(encoding="utf-8", newline="") as file:
        keys = {(row["r"], row["w"]) for row in csv.DictReader(file, delimiter="\t")}
    for r, w in sorted(keys):
        yield SOURCE.replace("r: bo, w: b1", f"w: ::{w}, r: ::{r}")


def cases():
    yield "original", SOURCE, TTL
    for source in selections():
        for profile in ("subclass", "none"):
            program = source.replace("subclass", profile)
            yield "all keys", program, TTL
            for i in range(len(FACTS)):
                yield "single retractions", program, turtle(FACTS[:i] + FACTS[i + 1 :])
        yield "two retractions", source, turtle(row for row in FACTS if row not in (LOGIC, GRAPHS))
        yield "duplicate assertion", source, TTL + turtle([GRAPHS])
        yield "split private slot", source.replace("topic ?t", "topic ?other", 1), TTL
        yield "explicit type", source.replace("?r: Researcher", f"?r <{TYPE}> Researcher"), TTL
        yield "reversed columns", source.replace("pattern(?r, ?w)", "pattern(?w, ?r)"), TTL

    atoms = ("q optedIn ?r.", "q topic ?u.", "?r: Researcher.", "?w author ?r.", "?w topic ?u.")
    before, body = SOURCE.split("pattern(?r, ?w) {")
    _, after = body.split("\n}.")
    for order in permutations(atoms):
        source = before + "pattern(?r, ?w) { " + " ".join(order) + " }." + after
        yield "permutations", " ".join(source.split()), turtle(reversed(FACTS))
    hinted = SOURCE.replace("pattern(?r,", "pattern(?r: Researcher,").replace("?r: Researcher.", "")
    yield "hint", hinted, TTL.replace(":cy a :Researcher ;", ":cy")
    yield "hint", hinted.replace("subclass", "none"), TTL
    yield "qualified", SOURCE.replace("q {", "::q {").replace("author ?r", "::author ?r"), TTL
    yield "aliases", SOURCE.replace("works =", "works = p. p ="), TTL
    yield "empty graph", SOURCE, ""

    prelude = ':: = <urn:x:>. ctx = snapshot(load("./review.ttl"), infer: subclass). '
    # With no output columns the single possible key exposes *all* hidden
    # bindings. Exercise loops, joins, failed branches and disconnected products.
    edges = [(f"urn:x:{s}", "urn:x:p", f"urn:x:{o}") for s in "ab" for o in "ab"]
    for mask in range(1 << len(edges)):
        data = turtle(row for i, row in enumerate(edges) if mask & (1 << i))
        for body in (
            "?x p ?x.",
            "?x p ?y. ?y p ?x.",
            "?x p ?y. ?x p ?z.",
            "?x p ?y. ?y p ?z. ?z p ?x.",
            "a p ?x. ?x p b.",
            "?x p ?y. ?z p ?u.",
            "?x p ?y. ?y p ?z. ?z p ?z.",
        ):
            source = f"{prelude}why(match(ctx, pattern() {{ {body} }}))."
            yield "two-node graphs", source, data

    graph = """
        @prefix : <urn:x:> .
        @prefix r: <http://www.w3.org/2000/01/rdf-schema#> .
        :s a :A, :B ; :p :s, :t .
        :A r:subClassOf :D, :C .
        :B r:subClassOf :C .
        :D r:subClassOf :F .
        :C r:subClassOf :G .
        :G r:subClassOf :T .
        :F r:subClassOf :T .
        :T r:subClassOf :A .
        :t :p :s .
    """
    for signature, body, key in (
        ("", "", ""),
        ("", "?x p ?x.", ""),
        ("", "s p ?x.", ""),
        ("", "t p t.", ""),
        ("?x", "?x: T.", ", x: s"),
        ("?x", "?x: ?c.", ", x: s"),
        ("?x", "?x: A, T { p s, t }.", ", x: s"),
        ("?x", "?x p ?x. ?x p ?x.", ", x: s"),
        ("?x, ?c", "?x: ?c.", ", x: s, c: G"),
        ("?c", f"s <{TYPE}> ?c.", ", c: C"),
    ):
        source = f"{prelude}p1 = pattern({signature}) {{ {body} }}. why(match(ctx, p1){key})."
        yield "other patterns", source, graph


def compare(binary: Path, directory: Path, source: str, ttl: str):
    request = prepare(source)
    keys, missing, proofs = observe(request, {"./review.ttl": lambda: ttl})
    query = request.match.query
    program = directory / "example.rdfx"
    program.write_text(source, encoding="utf-8")
    (directory / "review.ttl").write_text(ttl, encoding="utf-8")
    run = subprocess.run(
        [binary, "run", "--json", program],
        cwd=directory.parent,
        check=False,
        encoding="utf-8",
        capture_output=True,
        timeout=10,
    )
    if run.returncode != int(bool(missing)):
        raise AssertionError((run.returncode, run.stderr))
    if ("[E003]" in run.stderr) != (not proofs) or ("[E004]" in run.stderr) != bool(missing):
        raise AssertionError(f"unexpected diagnostics {run.stderr!r}")
    actual = json.loads(run.stdout)
    expected = {
        "columns": list(query.outputs),
        "keys": [list(key) for key in keys],
        "selected": list(request.key),
        "witnesses": [
            {
                "terms": dict(zip(query.variables, proof.values, strict=True)),
                "paths": [
                    [list(proof.context.occurrences[i]) for i in path] for path in proof.paths
                ],
            }
            for proof in sorted(proofs, key=lambda p: p.values)
        ],
    }
    if missing:
        expected["unproven"] = [
            {"key": list(key), "variable": var, "class": cls}
            for var, cls in query.promises
            for key, issues in missing.items()
            if (key[query.outputs.index(var)], TYPE, cls) in issues
        ]
    if actual != expected:
        raise AssertionError({"expected": expected, "actual": actual})
    return len(proofs), sum(len(proof.paths) for proof in proofs)


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("binary", type=Path, help="Path to the built rdfx executable")
    binary = cli.parse_args().binary.resolve(strict=True)
    counts = Counter()
    witnesses = paths = 0
    with TemporaryDirectory() as scratch:
        directory = Path(scratch) / "sources"
        directory.mkdir()
        # A mistaken cwd-relative load would encounter this malformed file.
        (directory.parent / "review.ttl").write_text("<broken>", encoding="utf-8")
        for label, source, ttl in cases():
            try:
                n, m = compare(binary, directory, source, ttl)
            except Exception as exc:
                exc.add_note(f"{label} case {counts[label] + 1}\n{source}\n{ttl}")
                raise
            witnesses += n
            paths += m
            counts[label] += 1
    print(f"Matched {counts.total()} requests, {witnesses} witnesses and {paths} paths.")
    print(dict(counts))


if __name__ == "__main__":
    main()
