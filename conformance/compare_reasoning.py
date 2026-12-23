"""Compare Rust observations with independently evaluated OWL-RL and SHACL graphs.

Run with the locked conformance group. No network or inference in the Rust
process is enabled by the Python oracle. Only the declared projections count.
"""

import argparse
import json
import subprocess
from collections import Counter
from functools import lru_cache
from pathlib import Path
from tempfile import TemporaryDirectory

from owlrl import OWLRL_Semantics, RDFS_Semantics
from pyshacl import validate
from rdflib import RDF, SH, BNode, Graph, Literal, Namespace, URIRef
from rdflib.util import from_n3

from conformance.check_views import R, closure, graphs
from test_examples import ROOT

X = Namespace("urn:test:")
PREFIXES = """
@prefix : <urn:test:> .
@prefix rdfs: <http://www.w3.org/2000/01/rdf-schema#> .
@prefix sh: <http://www.w3.org/ns/shacl#> .
@prefix owl: <http://www.w3.org/2002/07/owl#> .
@prefix xsd: <http://www.w3.org/2001/XMLSchema#> .
"""


def request(cli: Path, file: Path):
    done = subprocess.run(
        [cli, "run", "--json", file],
        capture_output=True,
        text=True,
        timeout=30,
        cwd=file.parent.parent,
        check=False,
    )
    if done.returncode or done.stderr:
        raise AssertionError((file, done.stderr))
    return json.loads(done.stdout)


def identity(term):
    if isinstance(term, BNode):
        return "_:"
    if isinstance(term, Literal):
        return term.n3()
    return None if term is None else str(term)


def actual(report):
    def term(v):
        return "_:" if isinstance(v, str) and v.startswith("_:") else v

    issues = Counter(
        tuple(
            term(v[k]) for k in ("focus", "component", "path", "value", "sourceShape", "severity")
        )
        for v in report["results"]
    )
    assert report["conforms"] == (not issues)
    return issues


def expected(g, shapes):
    ok, result, _ = validate(g, shacl_graph=shapes, inference="none", inplace=False)
    if not isinstance(result, Graph):
        raise TypeError(str(result))
    issues = Counter(
        tuple(
            identity(result.value(v, p))
            for p in (
                SH.focusNode,
                SH.sourceConstraintComponent,
                SH.resultPath,
                SH.value,
                SH.sourceShape,
                SH.resultSeverity,
            )
        )
        for v in result.objects(None, SH.result)
    )
    assert bool(ok) == (not issues)
    return issues


def examples(binary):
    total = 0
    for name, policy, inputs in (
        ("targets", "policy", ["g", "inferred"]),
        ("qualified", "policy", ["g"]),
        ("anonymous", "shape", ["a", "b"]),
        ("existence", "needsEdge", ["g"]),
    ):
        data = graphs(name)
        doc = request(binary, ROOT / "reasoning" / (name + ".ebo"))
        observations = doc["observations"]
        reports = [r for r in observations if isinstance(r, dict) and r["kind"] == "validation"]
        for case, report in zip(inputs, reports, strict=True):
            g = closure(data["g"], RDFS_Semantics) if case == "inferred" else data[case]
            oracle = expected(g, data[policy])
            if actual(report) != oracle:
                raise AssertionError((name, case, actual(report), oracle))
            total += 1
        if name == "existence":
            assert observations[-1]["keys"] == []
            assert not list(closure(data["g"], OWLRL_Semantics).objects(R.bo, R.employer))
    alias = graphs("aliases")
    values = request(binary, ROOT / "reasoning/aliases.ebo")["values"]
    edit = Graph().add((R.bo, R.employer, R.west))
    for view in ("raw", "inferred", "edited"):
        oracle = []
        for key in ("a", "b"):
            g = alias[key]
            if view == "edited":
                g = g - edit
            if view != "raw":
                g = closure(g, OWLRL_Semantics)
            oracle.append(not expected(g, alias["check"]))
        assert values[view] == oracle, (view, values, oracle)
        total += len(oracle)
    print(f"{total} validation decisions from five original Ebo programs agree with pySHACL.")


def graph(text: str):
    return Graph().parse(data=PREFIXES + text, format="turtle")


@lru_cache(maxsize=1024)
def follows(rules, premises, conclusion):
    local = Graph()
    for t in premises:
        local.add(t)
    return conclusion in closure(local, rules)


def replay(trace, asserted, rules, path: Path):
    """Check only cited premises, with no other facts in the reasoner's graph."""
    local = {}
    for step in trace["steps"]:
        i = step["id"]
        assert i not in local
        s, p, o = step["triple"]
        t = (URIRef(s), URIRef(p), from_n3(o) if o.startswith('"') else URIRef(o))
        if step["rule"] == "asserted":
            assert t in asserted, (path, t)
            assert step["origins"]
            for origin in step["origins"]:
                assert origin["source"].startswith(str(path.resolve())), (origin, path)
                if path.suffix == ".ttl":
                    assert origin["events"] and min(origin["events"]) >= 1
                else:
                    source = path.read_bytes()
                    assert origin["ranges"]
                    for start, end in origin["ranges"]:
                        assert 0 <= start < end <= len(source)
                        assert source[start:end].decode().strip() in {o, o.removeprefix(str(R))}
        else:
            assert step["premises"]
            predecessors = tuple(local[k] for k in step["premises"])
            assert follows(rules, predecessors, t), (path, step, predecessors)
        local[i] = t
    return [local[k] for k in trace["roots"]]


def contract_proofs(binary):
    count = 0
    for name, rules in (("inference", OWLRL_Semantics), ("contracts", RDFS_Semantics)):
        path = ROOT / f"reasoning/{name}.ebo"
        doc = request(binary, path)
        body = doc["observations"][-1]["witnesses"][0][0]
        source = graphs(name)["g"]
        traces = [*body["derivations"], *(c["evidence"] for c in body["checks"])]
        traces.extend(c["evidence"] for c in doc.get("checks", []) if c["evidence"])
        if name == "contracts":
            traces.append(doc["observations"][0]["evidence"])
        conclusions = {t for trace in traces for t in replay(trace, source, rules, path)}
        assert (R.bo, RDF.type, R.Researcher) in conclusions
        assert (R.bo, R.employer, R.lab) in conclusions
        assert (
            R.lab,
            RDF.type,
            R.Company if name == "contracts" else R.Organization,
        ) in conclusions
        count += len(traces)
    print(f"Replayed {count} body and type traces from the original inline graph sources.")


def inference(binary, root):
    choices = [
        ":worksFor rdfs:subPropertyOf :affiliation .",
        ":affiliation rdfs:domain :Staff ; rdfs:range :Lab .",
        ":Staff rdfs:subClassOf :Researcher .",
        ":affiliation owl:inverseOf :employs .",
        ":east owl:sameAs :west .",
        ":Lab owl:equivalentClass :Employer .",
        ":worksFor owl:equivalentProperty :job .",
    ]
    seeds = ":bo :worksFor :east . :west :employs :cy . :Lab rdfs:subClassOf :Org ."
    probes = ["type", "worksFor", "affiliation", "employs", "job"]
    classes = [X.Staff, X.Researcher, X.Employer, X.Org, X.Lab]
    universe = [X.bo, X.cy, X.east, X.west]
    lines = [":: = <urn:test:>."]
    reference = {}
    requests = []
    for mask in range(1 << len(choices)):
        text = seeds + "\n" + "\n".join(s for i, s in enumerate(choices) if mask & (1 << i))
        path = root / f"case{mask}.ttl"
        path.write_text(PREFIXES + text)
        lines.append(f'g{mask} = load("{path.name}").')
        for profile, rules in (("rdfsClosure", RDFS_Semantics), ("owlRL", OWLRL_Semantics)):
            facts = closure(graph(text), rules)
            ctx = f"v{mask}{profile}"
            lines.append(f"{ctx} = snapshot(g{mask}, infer: {profile}).")
            for p in probes:
                key = f"r{mask}{profile}{p}"
                pred = RDF.type if p == "type" else X[p]
                lines.append(f"{key} = match({ctx},pattern(?s,?o) {{ ?s <{pred}> ?o. }}).")
                reference[key] = {
                    (str(s), str(o))
                    for s in universe
                    for o in (classes if p == "type" else universe)
                    if (s, pred, o) in facts
                }
                if reference[key]:
                    s, o = max(reference[key])
                    lines.append(f"why({key},s: <{s}>,o: <{o}>).")
                    requests.append((path, rules, (URIRef(s), pred, URIRef(o))))
    program = root / "inference.ebo"
    program.write_text("\n".join(lines))
    doc = request(binary, program)
    got = doc["values"]
    for item, (path, rules, wanted_triple) in zip(doc["observations"], requests, strict=True):
        trace = item["witnesses"][0][0]["derivations"][0]
        asserted = Graph().parse(data=path.read_text(), format="turtle")
        assert replay(trace, asserted, rules, path) == [wanted_triple]
    print(f"Replayed {len(requests):,} selected proofs from Turtle inputs with OWL-RL.")
    for key, wanted in reference.items():
        values = {
            (s, o)
            for s, o in got[key]["keys"]
            if URIRef(s) in universe and URIRef(o) in classes + universe
        }
        if values != wanted:
            raise AssertionError((key, values, wanted))
    print(
        f"{len(reference):,} projected relations across 128 graphs and two profiles agree with OWL-RL."
    )


def constraints(binary, root):
    shapes = """
    :card a sh:NodeShape ; sh:targetClass :Reviewer ;
        sh:property :emp, :work, :contact, :near, :parent, :home, :either, :reachable, :related ;
        sh:xone ( [ sh:property [ sh:path :email ; sh:minCount 1 ] ]
                  [ sh:property [ sh:path :phone ; sh:minCount 1 ] ] ) ;
        sh:or ( [ sh:class :Fellow ] [ sh:not [ sh:class :Staff ] ] ) .
    :emp sh:path :employer ; sh:class :Company ; sh:maxCount 1 ;
        sh:qualifiedValueShape [ sh:class :Company ] ; sh:qualifiedMinCount 1 .
    :work sh:path :employer ; sh:qualifiedValueShape [ sh:class :Company ] ;
        sh:qualifiedMaxCount 1 .
    :contact sh:path :email ; sh:datatype xsd:string ; sh:minCount 1 .
    :parent sh:path [ sh:inversePath :manages ] ; sh:minCount 1 .
    :home sh:path ( :employer :city ) ; sh:minCount 1 ; sh:maxCount 1 .
    :either sh:path [ sh:alternativePath ( :phone :email ) ] ; sh:minCount 1 .
    :near sh:path [ sh:zeroOrOnePath :knows ] ; sh:minCount 2 .
    :reachable sh:path [ sh:oneOrMorePath :knows ] ; sh:hasValue :bo .
    :related sh:path [ sh:zeroOrMorePath :knows ] ; sh:minCount 2 .
    :direct sh:targetNode :bo ; sh:and ( [ sh:class :Reviewer ] [ sh:class :Staff ] ) .
    :recipient sh:targetObjectsOf :employer ; sh:nodeKind sh:IRI ; sh:node [ sh:class :Company ] .
    :author sh:targetSubjectsOf :phone ; sh:not [ sh:class :Staff ] .
    """
    choices = [
        ":bo :employer :east .",
        ":bo :employer :west .",
        ":west a :Company .",
        ':bo :email "bo@example.org" .',
        ':bo :phone "555" . :cy :manages :bo .',
        ":bo a :Staff ; :knows :cy . :cy :knows :bo .",
        ":bo a :Fellow ; :email 17 .",
    ]
    seeds = """
    :bo a :Junior . :Junior rdfs:subClassOf :Reviewer .
    :east a :Company ; :city :here . :west :city :here .
    """
    (root / "shapes.ttl").write_text(PREFIXES + shapes)
    lines = ['policy = load("shapes.ttl").']
    reference = {}
    for mask in range(1 << len(choices)):
        text = seeds + "\n" + "\n".join(s for i, s in enumerate(choices) if mask & (1 << i))
        path = root / f"v{mask}.ttl"
        path.write_text(PREFIXES + text)
        key = f"report{mask}"
        lines.append(f'{key} = validate(load("{path.name}"),policy).')
        reference[key] = expected(graph(text), graph(shapes))
    program = root / "validate.ebo"
    program.write_text("\n".join(lines))
    reports = request(binary, program)["values"]
    for key, oracle in reference.items():
        issues = actual(reports[key])
        if issues != oracle:
            raise AssertionError((key, "extra", issues - oracle, "missing", oracle - issues))
    n = sum(c.total() for c in reference.values())
    print(f"{len(reference)} validation reports, {n:,} top-level findings agree with pySHACL.")


def pipeline(binary, root):
    """Check M3 linking, typed signatures, OWL and SHACL in a single program."""
    schema = """
    :employs owl:inverseOf :employer .
    :employer rdfs:domain :Engineer ; rdfs:range :Company .
    :Engineer rdfs:subClassOf :Staff .
    :parent a owl:TransitiveProperty .
    """
    policy = """
    :policy sh:targetClass :Staff ;
      sh:property [ sh:path (:employer :parent) ;
                    sh:qualifiedValueShape [ sh:class :International ] ;
                    sh:qualifiedMinCount 1 ] ;
      sh:property [ sh:path [ sh:inversePath :employs ] ; sh:maxCount 1 ] ;
      sh:xone ([ sh:property [ sh:path :phone ; sh:minCount 1 ] ]
               [ sh:property [ sh:path :email ; sh:minCount 1 ] ]) .
    """
    choices = [
        ":lab :employs :bo .",
        ":lab :parent :region .",
        ":region :parent :global .",
        ":global a :International .",
        ':bo :email "bo@example.org" .',
        ':bo :phone "555" .',
        ":other :employs :bo .",
    ]
    lib = root / "library"
    lib.mkdir()
    (lib / "schema.ttl").write_text(PREFIXES + schema)
    (lib / "policy.ttl").write_text(PREFIXES + policy)
    (lib / "checks.ebo").write_text("""
        :: = <urn:test:>.
        schema = load("schema.ttl").
        policy = load("policy.ttl").
        employees = pattern(?r: Staff) { ?r employer ?e. }.
        audit(v: Snapshot): Validation = validate(v,policy).
    """)
    lines = ['lib=import("./library/checks.ebo").']
    reference = {}
    for mask in range(1 << len(choices)):
        data = "\n".join(f for j, f in enumerate(choices) if mask & (1 << j))
        (root / f"staff{mask}.ttl").write_text(PREFIXES + data)
        lines.extend(
            [
                f'v{mask}=materialize(lib::schema | load("staff{mask}.ttl"),owlRL).',
                f"rows{mask}=match(v{mask},lib::employees).",
                f"issues{mask}=lib::audit(v{mask}).",
            ]
        )
        facts = closure(graph(schema + data), OWLRL_Semantics)
        people = {str(s) for s in facts.subjects(X.employer, None)}
        assert all((URIRef(s), RDF.type, X.Staff) in facts for s in people)
        reference[mask] = (people, expected(facts, graph(policy)))
    program = root / "pipeline.ebo"
    program.write_text("\n".join(lines))
    doc = request(binary, program)
    # Two checks at one place each, once per mask. A report lists the first 16
    # successful checks of a place and names it when more succeeded.
    listed = min(len(reference), 16)
    assert len(doc["checks"]) == 2 * listed
    assert len(doc.get("checksOmitted", [])) == (2 if len(reference) > listed else 0)
    assert all(c["status"] == "established" for c in doc["checks"])
    for mask, (people, oracle) in reference.items():
        rows = doc["values"][f"rows{mask}"]
        assert rows["keys"] == [[k] for k in sorted(people)] and not rows["unproven"], mask
        issues = actual(doc["values"][f"issues{mask}"])
        if issues != oracle:
            raise AssertionError((mask, "extra", issues - oracle, "missing", oracle - issues))
    count = sum(c.total() for _, c in reference.values())
    print(
        f"Cross-module OWL and SHACL pipeline agrees on {len(reference)} inputs and {count} findings."
    )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    binary = parser.parse_args().binary.resolve(strict=True)
    examples(binary)
    contract_proofs(binary)
    with TemporaryDirectory(prefix="ebo-m4-") as tmp:
        root = Path(tmp)
        inference(binary, root)
        constraints(binary, root)
        pipeline(binary, root)
