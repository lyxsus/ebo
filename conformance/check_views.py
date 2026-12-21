"""Run the graph literals of five examples through third-party validators."""

import json
import unittest

from lark import Token, Tree
from owlrl import DeductiveClosure, OWLRL_Semantics, RDFS_Semantics
from pyshacl import validate
from rdflib import RDF, SH, BNode, Graph, Literal, Namespace, URIRef
from rdflib.collection import Collection
from rdflib.compare import isomorphic

from conformance.check_review import EXAMPLES, FACTS, TTL, X
from conformance.model import fields, pairs, vocabulary
from grammar import parse

R = Namespace(X)


def graphs(name):
    """Only static graph bodies and unions of previous bodies. No call execution."""
    source = (EXAMPLES / "reasoning" / f"{name}.rdfx").read_text()
    program = parse(source)
    resolve = vocabulary(program)
    result = {}
    labels = {}

    def value(graph, node):
        if isinstance(node, Token):
            if node.type == "BLANK":
                return labels.setdefault(str(node), BNode())
            if node.type == "STRING":
                return Literal(json.loads(str(node)))
            if node.type == "NUMBER" and str(node).isdigit():
                return Literal(int(str(node)))
        elif node.data == "ref":
            return URIRef(resolve(node))
        elif node.data == "blank":
            blank = BNode()
            for ps in node.children:
                for p, o in fields(ps):
                    graph.add((blank, URIRef(resolve(p)), value(graph, o)))
            return blank
        elif node.data == "collection":
            if not node.children:
                return RDF.nil
            head = BNode()
            Collection(graph, head, [value(graph, c) for c in node.children])
            return head
        raise ValueError(f"outside graph fixture fragment: {node}")

    def build(expr):
        if expr.data == "union":
            left, right = expr.children
            return build(left) + build(right)
        if expr.data == "ref":
            return result[str(expr.children[0])]
        if expr.data != "graph_value":
            raise ValueError("expected literal graphs")
        graph = Graph()
        for fact in expr.children[0].children:
            subject, tail = fact.children
            s = value(graph, subject)
            for p, obj in pairs(source, tail):
                graph.add((s, RDF.type if p is None else URIRef(resolve(p)), value(graph, obj)))
        return graph

    for definition in program.find_data("definition"):
        head, *_, expr = definition.children
        if isinstance(expr, Tree) and expr.data in ("graph_value", "union"):
            result[str(head.children[0])] = build(expr)
    return result


def closure(data, rules):
    result = data + Graph()
    DeductiveClosure(rules).expand(result)
    return result


def failures(data, shapes):
    ok, report, _ = validate(data, shacl_graph=shapes, inference="none", inplace=False)
    if not isinstance(report, Graph):
        raise TypeError(f"expected a validation report graph, received {report}")
    issues = {
        (report.value(x, SH.focusNode), report.value(x, SH.sourceConstraintComponent))
        for x in report.subjects(RDF.type, SH.ValidationResult)
    }
    if bool(ok) != (not issues):
        raise AssertionError("inconsistent report")
    return issues


class Views(unittest.TestCase):
    def test_second_turtle_reader(self):
        graph = Graph().parse(data=TTL, format="turtle")
        self.assertEqual({tuple(map(str, t)) for t in graph}, set(FACTS))

    def test_range_inference_changes_the_shacl_targets(self):
        g = graphs("targets")
        raw = g["g"]
        self.assertFalse(failures(raw, g["policy"]))
        inferred = closure(raw, RDFS_Semantics)
        self.assertNotIn((R.bo, RDF.type, R.Researcher), raw)
        self.assertIn((R.bo, RDF.type, R.Researcher), inferred)
        self.assertEqual(failures(inferred, g["policy"]), {(R.bo, SH.MinCountConstraintComponent)})

    def test_a_retraction_distinguishes_equal_materializations(self):
        g = graphs("aliases")
        raw = (g["a"], g["b"])
        views = [closure(a, OWLRL_Semantics) for a in raw]
        self.assertEqual(set(views[0]), set(views[1]))
        edit = Graph().add((R.bo, R.employer, R.west))
        edited = [closure(a - edit, OWLRL_Semantics) for a in raw]
        for data, expected in [
            (raw, [True, False]),
            (views, [False, False]),
            (edited, [True, False]),
        ]:
            self.assertEqual([not failures(d, g["check"]) for d in data], expected)
        self.assertEqual(set(edited[0].objects(R.bo, R.employer)), set())
        self.assertEqual(set(edited[1].objects(R.bo, R.employer)), {R.west, R.lab})

    def test_a_blank_node_witness_can_affect_cardinality(self):
        g = graphs("anonymous")
        self.assertFalse(isomorphic(g["a"], g["b"]))
        self.assertFalse(failures(g["a"], g["shape"]))
        self.assertEqual(failures(g["b"], g["shape"]), {(R.bo, SH.MaxCountConstraintComponent)})

    def test_qualified_employer_and_contact_choice(self):
        g = graphs("qualified")
        self.assertEqual(failures(g["g"], g["policy"]), {(R.cy, SH.XoneConstraintComponent)})
        g["g"].remove((R.west, RDF.type, R.Company))
        self.assertIn(
            (R.bo, SH.QualifiedMinCountConstraintComponent), failures(g["g"], g["policy"])
        )

    def test_no_named_endpoint_from_the_existential(self):
        g = graphs("existence")
        self.assertEqual(failures(g["g"], g["needsEdge"]), {(R.bo, SH.MinCountConstraintComponent)})
        # The rules here only check for named output. They cannot establish OWL DL completeness.
        self.assertFalse(list(closure(g["g"], OWLRL_Semantics).objects(R.bo, R.employer)))
