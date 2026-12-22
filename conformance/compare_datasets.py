"""Compare CLI output with separately written TriG, including the named graph catalogue."""

import argparse
import re
import subprocess
from collections import Counter
from pathlib import Path
from tempfile import TemporaryDirectory

import pyoxigraph as ox
import rdflib
from rdflib.compare import isomorphic

from test_examples import DATA, ROOT

FIXTURES = Path(__file__).parent / "data"
FORMATS = {
    "trig": ox.RdfFormat.TRIG,
    "nquads": ox.RdfFormat.N_QUADS,
    "turtle": ox.RdfFormat.TURTLE,
    "ntriples": ox.RdfFormat.N_TRIPLES,
}

# Quad iterators hide empty graphs. Insert a sentinel assertion inside each
# explicit GRAPH block for a *second* comparison. This deliberately covers
# the header style in the handwritten fixtures and the writer, not arbitrary TriG.
HEADER = re.compile(rb"(?m)^GRAPH\s+(?:<[^>]*>|:\w+|_:\w+)\s*\{")
MARKER = b" <urn:ebo:test:s> <urn:ebo:test:p> <urn:ebo:test:o> . "


def marked(source: bytes) -> bytes:
    return HEADER.sub(lambda m: m[0] + MARKER, source)


def canonical(source, syntax=ox.RdfFormat.TRIG):
    data = ox.Dataset(ox.parse(source, format=syntax))
    data.canonicalize(ox.CanonicalizationAlgorithm.UNSTABLE)
    return data


def rdflib_graph(source):
    # Use one blank mapping across graphs. Give each quad a fresh node and
    # four distinct arcs so RDFLib can check the whole dataset as one graph.
    data = rdflib.Dataset()
    data.parse(data=source, format="trig")
    graph = rdflib.Graph()
    fields = [rdflib.URIRef(f"urn:ebo:test:slot{i}") for i in range(4)]
    for quad in data.quads((None, None, None, None)):
        row = rdflib.BNode()
        for field, term in zip(fields, quad, strict=True):
            graph.add((row, field, data.default_graph.identifier if term is None else term))
    return graph


def compare(binary: Path, cwd: str, path: Path, counts: Counter):
    def run(*args, source=None, refuse=False):
        result = subprocess.run(
            [binary, *args, path if source is None else "-"],
            check=False,
            input=source,
            capture_output=True,
            cwd=cwd,
            timeout=15,
        )
        if refuse:
            if result.returncode != 1 or result.stdout or b"[D004]" not in result.stderr:
                raise AssertionError((path, args, "expected refusal", result))
            counts["refusals"] += 1
        elif result.returncode or result.stderr:
            raise AssertionError((path, args, result.stderr))
        return result.stdout

    oracle = (FIXTURES / f"{path.stem}.trig").read_bytes()
    expected = canonical(oracle)
    catalogue = canonical(marked(oracle))
    named = {q.graph_name for q in expected if not isinstance(q.graph_name, ox.DefaultGraph)}
    empty = len(catalogue) - len(expected) > len(named)
    modern = any(
        isinstance(q.object, ox.Triple)
        or (isinstance(q.object, ox.Literal) and q.object.direction is not None)
        for q in expected
    )
    if run("data", "roundtrip") != path.read_bytes():
        raise AssertionError((path, "source changed"))
    fresh = run("data", "export", "--format", "ebo")
    if run("data", "export", source=fresh) != fresh:
        raise AssertionError((path, "unstable regenerated Ebo"))
    if canonical(marked(run("data", "export", "--format", "trig", source=fresh))) != catalogue:
        raise AssertionError((path, "regenerated Ebo changed the dataset"))
    counts["datasets"] += 1
    counts["triples"] += len(expected)

    for name, syntax in FORMATS.items():
        for version in ("1.1", "1.2"):
            refuse = (
                (version == "1.1" and modern)
                or (name == "nquads" and empty)
                or (name in {"turtle", "ntriples"} and bool(named or empty))
            )
            output = run(
                "data", "export", "--format", name, "--rdf-version", version, refuse=refuse
            )
            if refuse:
                continue
            if canonical(output, syntax) != expected:
                raise AssertionError((path, name, version, "changed quads"))
            counts["exports"] += 1
            if name == "trig":
                if canonical(marked(output)) != catalogue:
                    raise AssertionError((path, "changed graph catalogue"))
                if version == "1.1":
                    if not isomorphic(rdflib_graph(marked(oracle)), rdflib_graph(marked(output))):
                        raise AssertionError((path, "RDFLib disagrees"))
                    counts["rdflib"] += 1


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    binary = parser.parse_args().binary.resolve(strict=True)
    paths = sorted([*(ROOT / name for name in DATA), *(ROOT / "data").glob("*.ebo")])
    if sorted(p.stem for p in paths) != sorted(p.stem for p in FIXTURES.glob("*.trig")):
        raise AssertionError("every data example needs one independent TriG fixture")

    # Negative control. Without graph headers the missing graph is invisible.
    example = (FIXTURES / "data.trig").read_bytes()
    missing = example.replace(b"GRAPH :pending {}", b"")
    if canonical(example) != canonical(missing) or canonical(marked(example)) == canonical(
        marked(missing)
    ):
        raise AssertionError("empty graph control failed")

    counts = Counter()
    normalize = rdflib.NORMALIZE_LITERALS
    try:
        rdflib.NORMALIZE_LITERALS = False
        with TemporaryDirectory() as cwd:
            for path in paths:
                compare(binary, cwd, path, counts)
    finally:
        rdflib.NORMALIZE_LITERALS = normalize
    print(
        f"{counts['datasets']} datasets, {counts['triples']} triples, "
        f"{counts['exports']} matching standard exports, {counts['refusals']} clean refusals, "
        f"{counts['rdflib']} RDFLib checks. Empty graph control passed."
    )


if __name__ == "__main__":
    main()
