"""Standalone syntax checks. No RDF store, solver or network access."""

import unittest
from collections import Counter
from functools import cache
from itertools import groupby, permutations
from pathlib import Path

from lark import Token

from grammar import parse, parser

HERE = Path(__file__).parent


@cache
def lex(source: str) -> tuple[str, ...]:
    return tuple(map(str, parser().lex(source)))


def corpus():
    return [
        line.split("\t", 1)
        for line in (HERE / "syntax-cases.tsv").read_text(encoding="utf-8").splitlines()
    ]


class GrammarTests(unittest.TestCase):
    def test_scope_cases(self):
        for row in (HERE / "scope-cases.tsv").read_text(encoding="utf-8").splitlines():
            mode, source = row.split("\t", 1)
            for start, accepted in (("program", mode != "no"), ("dataset", mode == "data")):
                with self.subTest(source=source, start=start):
                    if accepted:
                        parse(source, start)
                    else:
                        with self.assertRaises(SyntaxError):
                            parse(source, start)

    def test_32_cases_in_four_layouts(self):
        cases = corpus()
        self.assertEqual(len(cases), 32)
        for label, source in cases:
            entry = "program" if "pattern" in label else "dataset"
            tokens = lex(source)
            tight = ""
            prev = ""
            for t in tokens:
                if (
                    prev
                    and prev not in ("{", "[", "(", "<<(", ":", ";", ",", "=", "^^")
                    and t not in ("}", "]", ")", ")>>", ".", ":", ";", ",", "=", "^^", "{", "(")
                ):
                    tight += " "
                tight += t
                prev = t
            baseline = parse(source, entry)
            for variant in (source, tight, " ".join(tokens), "\n".join(tokens)):
                with self.subTest(label=label, source=variant):
                    self.assertEqual(parse(variant, entry), baseline)
                    if entry == "dataset":
                        self.assertEqual(parse(variant).children, baseline.children)

    def test_single_punctuation_changes(self):
        edits = 0
        accepted = []
        for label, source in corpus():
            tokens = lex(source)
            pattern = "pattern" in label
            # Mutate the fact inside the pattern, keeping its enclosing scope.
            first, end = (tokens.index("{") + 1, len(tokens) - 2) if pattern else (0, len(tokens))
            for i in range(first, end):
                if tokens[i] not in {
                    ":",
                    "=",
                    ".",
                    ";",
                    ",",
                    "&",
                    "{",
                    "}",
                    "[",
                    "]",
                    "<<(",
                    ")>>",
                }:
                    continue
                for replacement in ("", ",", ";", ".", ":", "=", "&"):
                    if replacement == tokens[i]:
                        continue
                    edits += 1
                    text = " ".join([*tokens[:i], replacement, *tokens[i + 1 :]])
                    try:
                        parse(text, "program" if pattern else "dataset")
                    except SyntaxError:
                        continue
                    accepted.append((label, tokens[i], replacement))
        self.assertEqual(edits, 1254)
        self.assertEqual(accepted, [("many values", ",", "."), ("typed pattern", ",", ".")])

    def test_all_six_fact_permutations(self):
        facts = [
            ("type", "Researcher"),
            ("type", "Reviewer"),
            ("employer", "lab"),
            ("employer", "west"),
            ("topic", "graphs"),
            ("topic", "logic"),
        ]
        for order in permutations(facts):
            classes = [o for p, o in order if p == "type"]
            fields = [(p, o) for p, o in order if p != "type"]
            body = "; ".join(
                p + " " + ", ".join(o for _, o in group)
                for p, group in groupby(fields, key=lambda pair: pair[0])
            )
            source = "bo: " + ", ".join(classes) + " { " + body + " }."
            tree = parse(source, "dataset")
            tail = next(tree.find_data("tail"))
            parsed = [("type", str(ref.children[0])) for ref in tail.children[:-1]]
            for field in tree.find_data("field"):
                prop, *objects = [str(ref.children[0]) for ref in field.children]
                parsed.extend((prop, o) for o in objects)
            self.assertEqual(Counter(parsed), Counter(facts))
            tokens = lex(source)
            tight = source.replace(": ", ":").replace(", ", ",").replace("; ", ";")
            tight = tight.replace(" { ", "{").replace(" }", "}")
            for variant in (tight, " ".join(tokens), "\n".join(tokens)):
                self.assertEqual(parse(variant, "dataset"), tree)

    def test_examples(self):
        examples = HERE / "examples"
        for name in ("data", "expressions", "review"):
            text = (examples / f"{name}.ebo").read_text(encoding="utf-8")
            parse(text)
            if name == "data":
                parse(text, "dataset")
            else:
                with self.assertRaises(SyntaxError):
                    parse(text, "dataset")

    def test_the_three_colon_positions(self):
        tree = parse(
            "bo: Person. employee: Person = bo. people = pattern(?r: Person) { ?r: Person. }."
        )
        self.assertEqual([n.data for n in tree.children], ["fact", "definition", "definition"])
        self.assertEqual(len(list(tree.find_data("output"))), 1)
        self.assertEqual(len(list(tree.find_data("pattern_fact"))), 1)

    def test_expression_quotation(self):
        for text in ("<<2+3>>", "<<f(2)>>", "<< <urn:x> >>", "<< <<x>> >>", "<< (2+3)*4 >>"):
            parse(text, "expression")
        parse("claim { reifies <<(a p b)>> }.", "dataset")
        for text in ("<<>>", "<<x + >>", "<<x"):
            with self.assertRaises(SyntaxError):
                parse(text, "expression")

    def test_expressions(self):
        for source, root in (
            ("square(?x) == 9", "compare"),
            ("Fellow <: Researcher", "compare"),
            ("?n in 1..4", "membership"),
            ("AtLeast(2)(?n)", "call"),
            ("x => x + 1", "lambda_expr"),
            ("if { x => 1; else => 2 }", "choice"),
            ("if { x < 1 => y => y; ready => 2; else => else => 3; }", "choice"),
            ("if(x, 1, 2)", "call"),
            ("if ready then 1 else 2", "conditional"),
            ("if ready then if warm then left else middle else right", "conditional"),
            ("if ready then 1 else if warm then 2 else 3", "conditional"),
            ("if ready then x => x + 1 else y => y", "conditional"),
            ("if ready then (1 + 2) else 3", "conditional"),
            ("when { x: 1; otherwise: 2; }", "guarded_choice"),
            ("when { x < 1: when { y: 2; otherwise: 3 }; otherwise: 4 }", "guarded_choice"),
            ("A -> B -> C", "arrow_type"),
            ("x in A implies x in B", "implies"),
            ("[1, -2, 3e-2]", "list_expr"),
            ("graph { bo: Fellow. }", "graph_value"),
            ("{ location: { city: String }; label: (Name | Tag)* }", "structure"),
        ):
            with self.subTest(source=source):
                self.assertEqual(parse(source, "expression").children[0].data, root)

    def test_contextual_conditional_keywords(self):
        for source in (
            "if = 1. then = if. else = then.",
            "if(ready, then, else)",
            "then + else",
            "if { ready => then; else => else }",
            "when { if: then; otherwise: else }",
        ):
            with self.subTest(source=source):
                parse(source, "program" if "." in source else "expression")
        for source in (
            "if ready then 1",
            "if ready else 2",
            "if ready then else 2",
            "if ready then 1 else",
            "if ready then 1 else 2 else 3",
            "if ready then (1 else 2",
        ):
            with self.subTest(source=source), self.assertRaises(SyntaxError):
                parse(source, "expression")

    def test_parenthesized_conditional_disambiguation(self):
        def shape(node):
            if isinstance(node, str):
                return str(node)
            if node.data == "ref":
                return str(node.children[0])
            return (str(node.data), *map(shape, node.children))

        for source, expected in (
            ("if (a & b) then x else y",
             ("conditional", ("grouped", ("intersection", "a", "b")), "x", "y")),
            ("if ((a)) then x else y",
             ("conditional", ("grouped", ("grouped", "a")), "x", "y")),
            ("if(a,b,c)", ("call", "if", "a", "b", "c")),
            ("if(if(a,then,else),b,c)",
             ("call", "if", ("call", "if", "a", "then", "else"), "b", "c")),
            ("if (a) then if (b) then if(c,d,e) else f else g",
             ("conditional", ("grouped", "a"),
              ("conditional", ("grouped", "b"), ("call", "if", "c", "d", "e"), "f"), "g")),
            ("(if: if(a,b,c), then: if (a) then then else else, else: if)",
             ("record", ("named_arg", "if", ("call", "if", "a", "b", "c")),
              ("named_arg", "then", ("conditional", ("grouped", "a"), "then", "else")),
              ("named_arg", "else", "if"))),
        ):
            with self.subTest(source=source):
                self.assertEqual(shape(parse(source, "expression").children[0]), expected)

        for source in (
            "if (a) then x",
            "if ((a) then x else y",
            "if (a) then if (b) then x else y",
            "(value: if (a) then x, else: y)",
        ):
            with self.subTest(source=source), self.assertRaises(SyntaxError):
                parse(source, "expression")

    def test_conditional_precedence_and_right_association(self):
        def shape(node):
            if isinstance(node, str):
                return str(node)
            if node.data == "ref":
                return str(node.children[0])
            return (str(node.data), *map(shape, node.children))

        def read(source):
            return shape(parse(source, "expression").children[0])

        self.assertEqual(
            read("if test then yes else no"),
            ("conditional", "test", "yes", "no"),
        )
        # A conditional is a full expression. Parentheses are needed to use
        # it as a product operand, call argument, or postfix receiver.
        for source in ("if a then b else c + d", "f(if a then b else c)", "(if a then b else c)(x)"):
            parse(source, "expression")
        for source in ("x + if a then b else c", "f(if a then b else c,)"):
            with self.subTest(source=source), self.assertRaises(SyntaxError):
                parse(source, "expression")

    def test_a_choice_needs_conditions_and_a_final_arm(self):
        for source in (
            "if { x => 1 }",
            "if { else => 1 }",
            "if { x => 1; }",
            "if { x => 1, else => 2 }",
            "if { x => 1; else 2 }",
            "if { x => 1; else => 2; y => 3 }",
            "when { x: 1 }",
            "when { otherwise: 1 }",
            "when { x: 1; }",
            "when { x: 1; otherwise: 2; y: 3 }",
            "when { x: 1; otherwise: 2; otherwise: 3 }",
        ):
            with self.subTest(source=source), self.assertRaises(SyntaxError):
                parse(source, "expression")
        # Without an arrow the same braces still describe a resource.
        fact = parse("if { likes tea }.").children[0]
        self.assertEqual(fact.data, "fact")
        self.assertEqual(parse("when { likes tea }.").children[0].data, "fact")
        guard = parse("[x for x in xs if if { x => a; else => b }]", "expression")
        self.assertEqual(guard.children[0].data, "comprehension")

    def test_precedence_and_associativity(self):
        def shape(node):
            if isinstance(node, str):
                return str(node)
            if node.data == "ref":
                return str(node.children[0])
            return (str(node.data), *map(shape, node.children))

        def read(s):
            return shape(parse(s, "expression").children[0])

        self.assertEqual(read("A | B & C"), ("union", "A", ("intersection", "B", "C")))
        self.assertEqual(read("a-b-c"), ("minus", ("minus", "a", "b"), "c"))
        self.assertEqual(read("-2^3^4"), ("negative", ("power", "2", ("power", "3", "4"))))
        self.assertEqual(read("A@B@x+b"), ("plus", ("contract", ("contract", "A", "B"), "x"), "b"))
        self.assertEqual(read("a & b == c"), ("intersection", "a", ("compare", "b", "==", "c")))
        self.assertEqual(read("A -> B -> C"), ("arrow_type", "A", ("arrow_type", "B", "C")))

    def test_lexical_boundaries_and_locations(self):
        tree = parse('# test\nx=1. y=2.5. z=1..3. s { p "#."@en; x <urn:x#1> }.')
        self.assertEqual(len(tree.children), 4)
        self.assertEqual(tree.children[0].meta.line, 2)
        self.assertEqual(parse("a<b", "expression").children[0].data, "compare")
        tagged = parse('"Hi"@en--ltr', "expression").children[0]
        assert isinstance(tagged, Token)
        self.assertEqual(tagged.type, "LOCALIZED")
        self.assertEqual(parse('"Hi" @ v', "expression").children[0].data, "contract")
        self.assertEqual(parse("bo:Person."), parse("bo : Person ."))
        self.assertNotEqual(parse("bo:Person."), parse("bo::Person."))

    def test_modules_are_syntax_only(self):
        parse('import "https://example.invalid/no-fetch" as ext.')
        parse('import {Researcher, Reviewer} from "./missing".')
        parse('namespace p "urn:review:". graph p::g {}.', "dataset")

    def test_dataset_rejects_code_and_holes(self):
        for source in (
            'import "./people" as p.',
            "x = 42.",
            "f(3).",
            "Fellow <: Researcher.",
            "bo { employer ?org }.",
            "bo { employer $org }.",
            "?x: Researcher.",
            "graph g { value = 3. }.",
            "check { rule <<(?x p q)>> }.",
        ):
            with self.subTest(source=source), self.assertRaises(SyntaxError):
                parse(source, "dataset")

    def test_definition_heads(self):
        parse("square(x: Int): Int = x * x. Square(x, y) = y == square(x).")
        parse("AtLeast(n)(x) = x >= n. x = 2. y: Int = 3.")
        with self.assertRaisesRegex(SyntaxError, "Use =="):
            parse("square(?x) = 9.")
        for source in (
            "x = 1. x = 2.",
            "let z = 3.",
            "f(3) = 4.",
            "f(x + 1) = 2.",
            "f(a, a) = 0.",
            "f(x: Int)(x) = x.",
            "p::x = 2.",
            "p::f(x) = x.",
            "42(x) = x.",
            "people = pattern(?x, ?x) { ?x: Person. }.",
            "a = $outside.",
            "?x = 2.",
        ):
            with self.subTest(source=source), self.assertRaises(SyntaxError):
                parse(source)

    def test_never_guess_missing_separators(self):
        for source in (
            "bo: Researcher | Reviewer.",
            "bo: Researcher & Reviewer.",
            "bo: Researcher, .",
            "bo { employer lab west north }.",
            "bo { employer lab topic graphs }.",
            "bo { employer lab, }.",
            "bo { employer lab; }.",
            "bo { employer lab }",
            "bo { topic [graphs logic] }.",
            "bo { employer lab # }.",
            'bo { title "bad\\q" }.',
            "bo { employer lab; ; topic graphs }.",
            "1 < x < 2.",
            "a == b == c.",
            "s = pattern(?r) { ?r: Researcher }.",
            'bo { name "hi"@en^^xsd::string }.',
        ):
            with self.subTest(source=source), self.assertRaises(SyntaxError):
                parse(source)

    def test_missing_colon_must_not_change_a_class_into_a_predicate(self):
        parse("bo: Researcher { employer lab }.", "dataset")
        parse("bo { employer { name lab } }.", "dataset")
        for source in ("bo Researcher { employer lab }.", "ex::bo uni::Researcher { p v }."):
            with self.assertRaises(SyntaxError):
                parse(source, "dataset")
            with self.assertRaises(SyntaxError):
                parse(source)
        with self.assertRaises(SyntaxError):
            parse("p = pattern(?r) { ?r Researcher { employer ?org }. }.")

    def test_a_period_can_legitimately_start_another_statement(self):
        one = parse("bo: Researcher, Reviewer { employer lab }.", "dataset")
        two = parse("bo: Researcher. Reviewer { employer lab }.", "dataset")
        self.assertEqual((len(one.children), len(two.children)), (1, 2))


class BinaryGrammarTests(unittest.TestCase):
    def test_binary_postfix(self):
        for source in (
            'm: UInt2[2, 2] = base64"5A==". x = m[1,0].',
            "m = f(3)[0][[1, 2]].",
            'b: Bytes = hex"00ff".',
            "p(x: Int8[n, 2]) = x[0,1].",
        ):
            parse(source)
            with self.assertRaises(SyntaxError):
                parse(source, "dataset")
        for source in ("a[].", "a[1,].", "a[,2].", "a[0] = 1.", 'x = base64"AA==".z[].'):
            with self.assertRaises(SyntaxError):
                parse(source)


class NamespaceTests(unittest.TestCase):
    def test_layout_and_triple_boundaries(self):
        compact = "::=<urn:r:>. org::=<urn:o:>. ::bo:org::Researcher{employer org::lab}."
        spaced = (
            ":: = <urn:r:> . org :: = <urn:o:> . ::bo : org::Researcher { employer org::lab } ."
        )
        for mode in ("dataset", "program"):
            tree = parse(compact, mode)
            self.assertEqual(tree, parse(spaced, mode))
            self.assertEqual(tree, parse(spaced.replace(" ", "\n"), mode))
        triple = parse("a ::b ::c.", "dataset")
        self.assertEqual(
            [str(ref.children[0]) for ref in triple.find_data("ref")], ["::b", "::c", "a"]
        )
        self.assertEqual(parse("a::b::c.", "program").children[0].data, "ref")
        self.assertEqual(parse("::bo: ::Person.", "dataset").children[0].data, "fact")

    def test_iri_values_imports_and_lookup(self):
        tree = parse(
            'src = <urn:repo>. org = vocabulary(src). people = import("./people.ebo").'
            "v = org::(key). f(math, x) = math::norm(x). result = ::."
        )
        for node in ("import_value", "lookup", "default_namespace"):
            self.assertEqual(len(list(tree.find_data(node))), 1)
        self.assertEqual(parse("ns::(name)", "expression"), parse("ns :: ( name )", "expression"))
        parse("std::tensor::inverse(A)", "expression")
        parse("v:: = <urn:v:>. v::bo v::p v::graph.", "dataset")
        parse("square(x) = x*x.")

    def test_data_boundary_and_invalid_bindings(self):
        for source in (
            'a = import("./x").',
            "ns = vocabulary(<urn:test:>).",
            "::.",
            "a::(key).",
            "bo: ns::(key).",
            "a::b::c.",
        ):
            with self.subTest(source=source), self.assertRaises(SyntaxError):
                parse(source, "dataset")
        for source in (
            ':: = import("x").',
            'org:: = "url".',
            "a::b:: = <urn:x>.",
            "a:: = <urn:a>. a = 3.",
            ":: = <urn:a>. :: = <urn:b>.",
            'namespace a "urn:x". a:: = <urn:y>.',
            "org::lab = x.",
            "f(ns::key) = key.",
            "ns::().",
            "a:::b.",
        ):
            with self.subTest(source=source), self.assertRaises(SyntaxError):
                parse(source)

    def test_legacy_spellings_remain_readable(self):
        parse('namespace "urn:x". namespace p "urn:p:". p::a: T.', "dataset")
        parse('import {A, B} from "./x". import "./y" as people.')
        with self.assertRaises(SyntaxError):
            parse('import "./x" as p. p:: = <urn:p:>.')


if __name__ == "__main__":
    unittest.main()
