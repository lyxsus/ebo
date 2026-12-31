#!/usr/bin/env python3
"""Write Ebo programs as Lean, compile them and compare the results.

Build both first, from the repository root:

    cargo build --locked -p ebo-cli --bin ebo
    (cd lean && lake build)
    python3 lean/programs.py [--only PART] [--random N] [--seed S] [FILE...]

Without a file it takes the cases in lean/cases, every program in examples/, and
N random programs from generate.ebo. This is a test of the Lean definitions against
the Rust runtime. It is not a proof about the Rust runtime.

Each file in lean/cases says by its name what must happen to its programs:

- answers, patterns, tensors: Ebo and Lean give the same answer to every result.
- obligations: all results proved and compared, including an invalid path obligation.
- failures: Ebo refuses or fails, and Lean proves that the program fails.
- unsupported: Lean says that a result is unknown.
- rejected: Ebo's linker or checker refuses. The linker's refusal means that there
  is no Lean file. After the checker's, Lean says that the result is unknown.

A line `# ---` separates the programs of one file, and what stands before the
first one is put before all of them.
"""

from copy import deepcopy
import argparse
import collections
import itertools
import json
import math
import os
import random
import re
import struct
import subprocess
import sys
import tempfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
EBO = ROOT / "target/debug/ebo"
CASES = ROOT / "lean/cases"
WORKERS = os.cpu_count() or 2
SECONDS = 60


class Mismatch(Exception):
    """Ebo and Lean disagree, or Lean refuses what Ebo wrote."""


class Program:
    def __init__(self, name, path, expect=None):
        self.name, self.path, self.expect = name, path, expect
        self.lean = None
        self.counts = collections.Counter()
        self.state = None
        self.problem = None
        self.blank_report = None
        self.blank_names = {}
        self.blank_labels = {}


def run(*command, cwd=ROOT):
    # The benchmark explicitly supplies only its own local RDF inputs.
    env = None
    if command[:3] == (EBO, "proof", "lean") and len(command) == 4:
        env = os.environ.copy()
        env.pop("EBO_LEAN_INPUT_ROOT", None)
        source = Path(command[3])
        examples_dir = (ROOT / "examples").resolve()
        if (cwd / source).resolve().is_relative_to(examples_dir):
            env["EBO_LEAN_INPUT_ROOT"] = str(examples_dir)
    try:
        return subprocess.run(
            [str(c) for c in command],
            cwd=cwd,
            env=env,
            capture_output=True,
            text=True,
            check=False,
            timeout=SECONDS * 5,
        )
    except subprocess.TimeoutExpired as late:
        return subprocess.CompletedProcess(command, 124, "", f"no end after {late.timeout} s")


# ---- Comparing values ----


def terms(value):
    """The blank nodes in a printed term, in order."""
    return re.findall(r"_:[0-9A-Za-z_]+", value) if isinstance(value, str) else []


def blank_parts(value, rdf_only=False):
    """Split around blank terms, without treating RDF literal text as identity."""
    if not rdf_only:
        return re.split(r"_:[0-9A-Za-z_]+", value), terms(value)
    if re.fullmatch(r"_:[0-9A-Za-z_]+", value):
        return ["", ""], [value]
    if not value.startswith("<<("):
        return [value], []
    # In a quoted triple, only blank tokens outside literals and IRIs can
    # participate in renaming. Keep escaped quote characters in their literal.
    spans = []
    i, quote, iri = 0, False, False
    while i < len(value):
        char = value[i]
        if quote:
            if char == "\\":
                i += 2
                continue
            if char == '"':
                quote = False
        elif iri:
            if char == ">":
                iri = False
        elif value.startswith("<<(", i):
            i += 3
            continue
        elif char == '"':
            quote = True
        elif char == "<":
            iri = True
        elif char == "_" and (i == 0 or value[i - 1].isspace() or value[i - 1] == "("):
            match = re.match(r"_:[0-9A-Za-z_]+", value[i:])
            if match:
                end = i + len(match[0])
                if end == len(value) or value[end].isspace() or value[end] == ")":
                    spans.append((i, end))
                    i = end
                    continue
        i += 1
    parts, names, end = [], [], 0
    for start, stop in spans:
        parts.append(value[end:start])
        names.append(value[start:stop])
        end = stop
    parts.append(value[end:])
    return parts, names


def matching(ours, theirs, names, rdf_only=False):
    """Whether two sets of rows are equal up to the names of blank nodes."""
    if len(ours) != len(theirs):
        return False
    if not ours:
        return True
    # The row with the fewest candidates first keeps the search short.
    def renamed(row, other, names):
        names = dict(names)
        taken = set(names.values())
        for a, b in zip(row, other):
            if not isinstance(a, str) or not isinstance(b, str):
                if a != b:
                    return None
                continue
            old_parts, old = blank_parts(a, rdf_only)
            new_parts, new = blank_parts(b, rdf_only)
            if len(old) != len(new) or old_parts != new_parts:
                return None
            for x, y in zip(old, new):
                if x not in names and y not in taken:
                    names[x] = y
                    taken.add(y)
                elif names.get(x) != y:
                    return None
        return names if len(row) == len(other) else None

    options = [
        [(i, n) for i, other in enumerate(theirs) if (n := renamed(row, other, names)) is not None]
        for row in ours
    ]
    at = min(range(len(ours)), key=lambda i: len(options[i]))
    rest = ours[:at] + ours[at + 1 :]
    return any(matching(rest, theirs[:i] + theirs[i + 1 :], n, rdf_only) for i, n in options[at])



def witness_projection(proof, columns):
    """Project a native proof onto its public columns, retaining multiplicity.

    Native bodies keep private bindings, paths, source sites and full derivation
    traces. Validate those structures and the trace roots before comparing the
    public witness keys that Lean actually models. An unsupported proof shape
    or ambiguous projected binding is a mismatch, not omitted evidence.
    """
    values = {column: set() for column in columns}

    def triple(row):
        return isinstance(row, list) and len(row) == 3 and all(isinstance(x, str) for x in row)

    def body(step):
        bindings = step.get("bindings")
        paths = step.get("paths")
        origins = step.get("origins")
        traces = step.get("derivations")
        if not isinstance(bindings, dict) or not all(
            isinstance(k, str) and isinstance(v, str) for k, v in bindings.items()
        ):
            return False
        if not isinstance(paths, list) or not all(
            isinstance(path, list) and all(map(triple, path)) for path in paths
        ):
            return False
        if not isinstance(origins, list) or len(origins) != len(paths) or not all(
            isinstance(items, list) and all(
                isinstance(item, dict) and isinstance(item.get("events"), list)
                and isinstance(item.get("ranges"), list) for item in items
            ) for items in origins
        ):
            return False
        if not isinstance(traces, list) or not all(
            isinstance(step.get(k), str) and step[k] for k in ("site", "snapshot")
        ) or not all(isinstance(step.get(k), list) for k in ("checks", "unproven")):
            return False
        root_facts = set()
        for trace in traces:
            if (
                not isinstance(trace, dict)
                or not isinstance(trace.get("roots"), list)
                or not isinstance(trace.get("steps"), list)
            ):
                return False
            known = {}
            for fact in trace["steps"]:
                if not isinstance(fact, dict) or type(fact.get("id")) is not int or not triple(fact.get("triple")):
                    return False
                if fact["id"] in known or not isinstance(fact.get("rule"), str):
                    return False
                if fact["rule"] == "asserted":
                    sources = fact.get("origins")
                    if not isinstance(sources, list) or not all(
                        isinstance(source, dict) and isinstance(source.get("source"), str)
                        and source["source"] and isinstance(source.get("events"), list)
                        and isinstance(source.get("ranges"), list) for source in sources
                    ):
                        return False
                known[fact["id"]] = tuple(fact["triple"])
            if not all(type(root) is int and root in known for root in trace["roots"]):
                return False
            root_facts.update(known[root] for root in trace["roots"])
            for fact in trace["steps"]:
                if "premises" in fact and (
                    not isinstance(fact["premises"], list)
                    or not all(type(root) is int and root in known for root in fact["premises"])
                ):
                    return False
        edges = {tuple(edge) for path in paths for edge in path}
        if not edges <= root_facts or not set(bindings.values()) <= {term for edge in edges for term in edge}:
            return False
        for column in values.keys() & bindings.keys():
            values[column].add(bindings[column])
        return True

    def visit(steps):
        if not isinstance(steps, list):
            return False
        for step in steps:
            if not isinstance(step, dict):
                return False
            kind = step.get("kind")
            if kind == "body":
                if not body(step):
                    return False
            elif kind == "atLeast":
                groups = step.get("groups")
                required = step.get("required")
                if not isinstance(groups, list) or type(required) is not int or not 0 < required <= len(groups):
                    return False
                if step.get("count") != len(groups):
                    return False
                for group in groups:
                    if not isinstance(group, dict) or not isinstance(group.get("value"), str):
                        return False
                    witnesses = group.get("witnesses")
                    if not isinstance(witnesses, list) or not witnesses or not all(map(visit, witnesses)):
                        return False
            elif kind == "absent":
                if not isinstance(step.get("pattern"), str) or not isinstance(step.get("complete"), list):
                    return False
            else:
                return False
        return True

    if not visit(proof) or any(len(v) != 1 for v in values.values()):
        return None
    return [next(iter(values[column])) for column in columns]


def rejection_rows(ours, theirs):
    """Flatten a matching pair of definite reasons into tagged semantic rows.

    Source-local labels are not reproduced by Lean; the native proof is checked
    above and remains available unaltered. Public witness tuples are compared
    together with all accepted/rejected keys using a single blank-node mapping.
    """
    if not matching([ours["key"]], [theirs["key"]], {}, rdf_only=True):
        return None
    a, b = ours["reason"], theirs["reason"]
    kind = a["kind"]
    if b.get("kind") != kind:
        return None
    left = ["rejected", len(ours["key"]), *ours["key"], kind]
    right = ["rejected", len(theirs["key"]), *theirs["key"], kind]
    if kind == "missing_positive_evidence":
        return [([left], [right])] if a == b == {"kind": kind} else None
    columns = a["columns"]
    ls, rs = [left + [*columns]], [right + [*columns]]

    def witnesses(projected, proofs, prefix_a, prefix_b):
        if not isinstance(proofs, list) or not proofs or len(projected) != len(proofs):
            return None
        found = [witness_projection(proof, columns) for proof in proofs]
        if any(key is None for key in found):
            return None
        return (
            [prefix_a + ["witness", *key] for key in projected],
            [prefix_b + ["witness", *key] for key in found],
        )

    if kind == "excluded":
        if not isinstance(b.get("pattern"), str) or not b["pattern"]:
            return None
        rows = witnesses(a["witnesses"], b.get("witnesses"), left, right)
        return [(ls + rows[0], rs + rows[1])] if rows else None
    if kind != "insufficient_count":
        return None
    if any(a[k] != b.get(k) for k in ("column", "required", "count")):
        return None
    ag, bg = a["groups"], b.get("groups")
    if (
        not isinstance(bg, list) or len(ag) != len(bg)
        or len(bg) != a["count"] or not a["count"] < a["required"]
        or len({group.get("value") for group in bg}) != len(bg)
    ):
        return None

    # A group value can itself be a blank term. Pair groups without discarding
    # value/witness correlation, then check the shared bijection at the end.
    def pair_groups(i, available, previous_l, previous_r):
        if i == len(ag):
            yield previous_l, previous_r
            return
        first = ag[i]
        for j, second in enumerate(available):
            if not isinstance(second, dict) or "value" not in second:
                continue
            if not matching([[first["value"]]], [[second["value"]]], {}, rdf_only=True):
                continue
            ga, gb = left + ["group", first["value"]], right + ["group", second["value"]]
            rows = witnesses(first["witnesses"], second.get("witnesses"), ga, gb)
            if rows:
                yield from pair_groups(
                    i + 1, available[:j] + available[j + 1:],
                    previous_l + [ga] + rows[0], previous_r + [gb] + rows[1]
                )

    ls[0] += [a["column"], a["required"], a["count"]]
    rs[0] += [b["column"], b["required"], b["count"]]
    return [(ls + l, rs + r) for l, r in pair_groups(0, bg, [], [])]


def same_rejections(expected, answer):
    """Compare every definite rejection and positive key under one bijection."""
    ours, theirs = answer.get("rejected", []), expected.get("rejected", [])
    if not isinstance(ours, list) or not isinstance(theirs, list) or len(ours) != len(theirs):
        return False
    if not ours:
        return matching(answer["keys"], expected["keys"], {})
    left = [["accepted", *key] for key in answer["keys"]]
    right = [["accepted", *key] for key in expected["keys"]]

    def compare(i, available, ls, rs):
        if i == len(ours):
            return matching(ls, rs, {}, rdf_only=True)
        for j, row in enumerate(available):
            try:
                candidates = rejection_rows(ours[i], row)
                if candidates and any(
                    compare(i + 1, available[:j] + available[j + 1:], ls + a, rs + b)
                    for a, b in candidates
                ):
                    return True
            except (KeyError, TypeError, ValueError):
                continue
        return False

    return compare(0, theirs, left, right)

def bits(value):
    """A finite number with its sign, so that the two zeros differ."""
    return struct.pack("<d", value) if type(value) is float else None


def real(parts):
    """The number that Lean gives by its sign, its digits and its exponent."""
    value = math.ldexp(parts["man"], parts["exp"])
    return -value if parts["neg"] else value


def path_report(answer):
    """Distinguish the closed-path observation from an ordinary record with a kind field."""
    return (
        isinstance(answer, dict)
        and answer.get("kind") in ("path", "obligation", "projection")
        and answer.keys() == {
            "kind", "operation", "label", "graph", "infer", "min", "max", "complete",
            "valid", "status", "exists", "keys", "values", "witness_count", "obligations",
        }
    )


def same(expected, answer, source=None):
    """Whether Ebo's JSON says what Lean's does."""
    if isinstance(expected, list) and isinstance(answer, list):
        return len(expected) == len(answer) and all(
            same(x, y, source) for x, y in zip(expected, answer)
        )
    if isinstance(expected, dict) and isinstance(answer, dict):
        kind = answer.get("kind")
        if path_report(answer):
            # Only the runtime knows the run-local source identity. All other fields
            # (including ordered keys and values, bounds and reasons) must match.
            snapshot = expected.get("snapshot")
            profile = answer["infer"]
            if profile not in ("none", "subclass", "rdfsClosure", "owlRL"):
                return False
            if not isinstance(snapshot, str) or not re.fullmatch(r".+ DEFAULT " + profile, snapshot):
                return False
            if source is not None and (profile != "none" or snapshot != f"{source} DEFAULT none"):
                return False
            if kind == "projection":
                source = snapshot.removesuffix(" DEFAULT none")
            expected = {k: v for k, v in expected.items() if k != "snapshot"}
        if kind == "keyedMap" and answer.keys() == {"kind", "axis", "values"}:
            axis = expected.get("axis")
            if not isinstance(axis, dict) or expected.keys() != answer.keys():
                return False
            identity = axis.get("snapshot")
            if not isinstance(identity, str) or not re.fullmatch(r".+ DEFAULT none", identity):
                return False
            if source is not None and identity != f"{source} DEFAULT none":
                return False
            expected = {**expected, "axis": {k: v for k, v in axis.items() if k != "snapshot"}}
        if kind == "tensor":
            # Ebo shows the first cells of a large tensor.
            cells, shown = answer["cells"], expected.get("preview", [])
            if ("axes" in answer) != ("axes" in expected):
                return False
            if "axes" in answer and not same(expected["axes"], answer["axes"], source):
                return False
            return (
                all(same(expected.get(k), answer[k]) for k in ("kind", "dtype", "shape", "bytes"))
                and len(shown) == min(len(cells), 16)
                and expected.get("truncated") is (len(cells) > 16)
                and all(map(same, shown, cells))
            )
        if kind == "rows":
            return (
                expected.get("kind") == "rows"
                and expected["columns"] == answer["columns"]
                and expected["witness_count"] == answer["witness_count"]
                and expected.get("unproven", []) == answer.get("unproven", [])
                and same_rejections(expected, answer)
            )
        if kind == "graph" and answer.keys() in (
            {"kind", "triples", "blank_nodes"}, {"kind", "triples", "blank_nodes", "facts"}
        ):
            # CLI graph summaries include both counts. Positive cases also
            # compare every listed triple in whole().
            fields = {"kind", "triples", "blank_nodes"}
            return (
                isinstance(expected.get("source"), str)
                and expected.keys() == fields | {"source"}
                and all(same(expected[k], answer[k], source) for k in fields)
            )
        if kind == "snapshot" and "coverage" in answer:
            # The run-local source is outside the model. Check the remaining
            # fields exactly, including profile and closure declarations.
            return (
                isinstance(expected.get("source"), str)
                and expected.keys() == answer.keys() | {"source"}
                and all(same(expected[k], answer[k], source) for k in answer)
            )
        if kind == "pattern":
            return expected == answer
        keys = expected.keys() == answer.keys()
        return keys and all(same(expected[k], answer[k], source) for k in answer)
    if isinstance(answer, dict) and answer.get("kind") == "float":
        return bits(expected) == bits(real(answer))
    # Ebo prints a whole number as text where JSON readers may round it: in a tensor
    # from 2^53 on, elsewhere beyond 64 bits.
    if type(answer) is int and abs(answer) >= 2**53 and isinstance(expected, str):
        return expected == str(answer)
    return type(expected) is type(answer) and expected == answer


def comparable(answer):
    """Ebo prints functions, derivations and names such as `Int` in forms of their own."""
    return not any(f'"kind": "{k}"' in json.dumps(answer) for k in ("function", "standard", "weights", "derivation", "masked"))


# ---- One program ----


def translate(program):
    """Write the Lean file and check that it is about the graph of the program."""
    written = run(EBO, "proof", "lean", program.path)
    if written.returncode:
        if run(EBO, "check", program.path).returncode == 0:
            program.problem = f"not translated: {written.stderr}"
        program.state = "rejected"
        return
    program.state = "translated"
    program.lean = written.stdout


def facts(text):
    """Triples of a syntax graph, without the digest in the names of its nodes."""
    return sorted(re.sub(r"(urn:ebo:syntax:program:)[0-9a-f]+:", r"\1", t) for t in text)


def lean(batch, directory):
    """Compile some programs as one Lean file, each in a namespace of its own."""
    text, starts = ["import Ebo.Answers\n"], []
    line = 2
    for i, program in enumerate(batch):
        body = program.lean.split("import Ebo.Answers\n", 1)[1]
        body = re.sub(r"^(namespace|end) Program$", rf"\1 Program{i}", body, flags=re.M)
        starts.append(line)
        text.append(body)
        line += body.count("\n")
    file = directory / f"batch{id(batch)}.lean"
    file.write_text("".join(text))
    out = run("lake", "env", "lean", "--json", file, cwd=ROOT / "lean")
    said = collections.defaultdict(dict)
    for message in map(json.loads, out.stdout.splitlines()):
        at = sum(start <= message["pos"]["line"] for start in starts) - 1
        if message["severity"] == "information":
            said[at].update(json.loads(message["data"]))
        else:
            said[at].setdefault("errors", []).append(message["data"])
    for i, program in enumerate(batch):
        found = said[i]
        if "errors" in found or not {"facts", "results"} <= found.keys():
            errors = "\n".join(found.get("errors", [out.stderr or "no result"]))
            program.problem = f"Lean refuses the file: {errors}"
            continue
        program.state = "certified"
        program.results, program.facts = found["results"], found["facts"]


def compare(program):
    """Compare what Lean proved with what `ebo run` prints."""
    graph = run(EBO, "proof", "lean", "--graph", program.path).stdout.splitlines()
    if facts(graph) != sorted(program.facts):
        raise Mismatch("the syntax tree in the Lean file is not the graph of the program")
    if any(f"\n#answers_with_{kind} program inputs\n" in program.lean
           for kind in ("inputs", "datasets")):
        program.counts["programs with file inputs"] += 1
        program.counts["proved with file inputs"] += sum(
            bool(r.get("proved") and r.get("fileInputs")) for r in program.results.values()
        )
    program.counts["graphs"] += 1
    results = program.results
    answers = {k: r["answer"] for k, r in results.items() if "answer" in r}
    failed = {k: r["failed"] for k, r in results.items() if "failed" in r}
    open_ = {k for k, r in results.items() if "unknown" in r or "limit" in r}
    program.counts["results"] += len(results)
    program.counts["proved"] += sum(r.get("proved", False) for r in results.values())
    program.counts["unknown"] += sum("unknown" in r for r in results.values())
    program.counts["limit"] += sum("limit" in r for r in results.values())
    program.counts["unproved"] += sum("proved" not in r for r in results.values()) - len(open_)

    ran = run(EBO, "run", "--json", program.path)
    report = json.loads(ran.stdout) if ran.stdout.strip() else None
    if program.expect == "obligations":
        # Match every observation, including the ones after an invalid lookup.
        if ran.returncode or not isinstance(report, dict):
            raise Mismatch("an obligation must let the program continue")
        observations = report.get("observations")
        values = report.get("values")
        if not isinstance(observations, list) or not isinstance(values, dict):
            raise Mismatch("missing observations or named values")
        if results.keys() != values.keys() | {str(i) for i in range(len(observations))}:
            raise Mismatch("Lean and Ebo report different sets of results")
    if ran.returncode == 0 and failed:
        raise Mismatch(f"Lean proves that the program fails, but it runs: {failed}")
    if ran.returncode and not failed and not open_:
        raise Mismatch(f"Lean has every result, but the program fails: {ran.stderr}")
    if ran.returncode:
        program.counts["failing"] += 1
        # Look at each definition by itself, since one failure ends the run.
        for name in failed.keys() | (answers.keys() if report is None else set()):
            if name.isdigit():
                continue
            alone = run(EBO, "run", "--json", "--select", name, program.path)
            if name in failed:
                if alone.returncode == 0:
                    raise Mismatch(f"{name}: Lean proves a failure, but Ebo gives a value")
                program.counts["agreed failures"] += 1
            elif alone.stdout.strip():
                check(program, name, json.loads(alone.stdout), answers[name])
            else:
                raise Mismatch(f"{name}: Ebo fails, Lean gives {answers[name]}: {alone.stderr}")
        # A result without a name can't be run alone.
        nameless = [k for k in failed if k.isdigit()]
        if len(nameless) == 1 and len(failed) == 1 and not open_:
            program.counts["agreed failures"] += 1
        elif nameless:
            program.counts["not compared"] += len(nameless)
        if report is None:
            program.counts["not compared"] += sum(k.isdigit() for k in answers)
            return
    for name, answer in answers.items():
        check(program, name, report, answer)
    whole(program, {k: a for k, a in answers.items() if not k.isdigit()})


def bind_blanks(program, report, expected, answer, paths):
    """Use one bijection per Rust run, only at Lean's actual blank term positions."""
    if program.blank_report is not report:
        program.blank_report = report
        program.blank_names.clear()
        program.blank_labels.clear()
    # Never alter the recorded Lean result or reorder the rows of a list.
    root = [deepcopy(answer)]
    for path in paths:
        ours, theirs, key = root, [expected], 0
        for step in path:
            ours, theirs, key = ours[key], theirs[key], step
            if isinstance(ours, list) and isinstance(theirs, list) and type(key) is int:
                if 0 <= key < min(len(ours), len(theirs)):
                    continue
            if isinstance(ours, dict) and isinstance(theirs, dict) and type(key) is str:
                if key in ours and key in theirs:
                    continue
            raise Mismatch(f"RDF blank at a missing position {path}")
        old, new = ours[key], theirs[key]
        if not isinstance(old, str) or not re.fullmatch(r"_:b[0-9]+_[0-9]+", old):
            raise Mismatch(f"invalid symbolic blank at {path}")
        if not isinstance(new, str) or not re.fullmatch(r"_:[0-9A-Za-z_]+", new):
            raise Mismatch(f"missing RDF blank at {path}")
        if (program.blank_names.setdefault(old, new) != new
                or program.blank_labels.setdefault(new, old) != old):
            raise Mismatch(f"inconsistent RDF blank identity at {path}")
        ours[key] = new
    return root[0]


def check(program, name, report, answer):
    found = report.get("observations" if name.isdigit() else "values", {})
    if not comparable(answer) or not name.isdigit() and name not in found:
        program.counts["not compared"] += 1
        return
    expected = found[int(name)] if name.isdigit() else found[name]
    source = None
    if program.expect == "obligations":
        # One named graph per fixture. Nested paths must also use its snapshot.
        graph = report.get("values", {}).get("g")
        if not isinstance(graph, dict) or graph.get("kind") != "graph":
            raise Mismatch("missing source graph")
        source = graph.get("source")
        if not isinstance(source, str) or not source:
            raise Mismatch("missing graph identity")
    paths = program.results[name].get("blankPaths")
    if paths:
        answer = bind_blanks(program, report, expected, answer, paths)
    if not same(expected, answer, source):
        raise Mismatch(f"{name}: Ebo gives {json.dumps(expected)}, Lean {json.dumps(answer)}")
    if (path_report(answer) and answer["kind"] == "obligation"
            and answer["status"] == "invalid" and answer["operation"] == "unique"):
        program.counts["invalid unique"] += 1
    program.counts["compared"] += 1


def whole(program, answers):
    """Compare every triple of the named graphs, since `ebo run` only counts them."""
    names = [k for k, a in answers.items() if isinstance(a, dict) and a.get("kind") == "graph"]
    if not names or program.expect is None:
        return
    more = program.path.with_name(program.path.stem + ".triples.ebo")
    asked = "".join(f"std::rdf::triples({name}).\n" for name in names)
    more.write_text(program.path.read_text() + "\n" + asked)
    ran = run(EBO, "run", "--json", more)
    if not ran.stdout.strip() or (program.expect == "obligations" and ran.returncode):
        raise Mismatch(f"Ebo can't list the triples: {ran.stderr}")
    found = json.loads(ran.stdout)["observations"][-len(names) :]
    for name, triples in zip(names, found):
        theirs = [[t["subject"], t["predicate"], t["object"]] for t in triples]
        if not matching(answers[name]["facts"], theirs, {}):
            raise Mismatch(f"{name}: Ebo's graph {theirs}, Lean's {answers[name]['facts']}")
        program.counts["whole graphs"] += 1


def judge(program):
    """Whether a case ended as the name of its file says."""
    c = program.counts
    if program.expect in ("answers", "patterns", "tensors"):
        good = program.state == "certified" and not c["failing"] | c["unknown"] | c["limit"]
    elif program.expect == "obligations":
        good = (
            program.state == "certified"
            and c["invalid unique"] > 0
            and c["whole graphs"] == 1
            and c["results"] == c["proved"] == c["compared"]
            and not (c["failing"] or c["agreed failures"] or c["not compared"]
                     or c["unknown"] or c["limit"] or c["unproved"])
        )
    elif program.expect == "failures":
        good = program.state == "certified" and c["agreed failures"] and not c["not compared"]
    elif program.expect == "unsupported":
        good = program.state == "certified" and c["unknown"]
    elif program.expect == "rejected":
        good = program.state == "rejected" or c["failing"]
    else:
        good = True
    if not good:
        raise Mismatch(f"expected {program.expect}, but it is {program.state} with {dict(c)}")


# ---- All programs ----


def cases(directory, files=None):
    for file in files or sorted(CASES.glob("*.ebo")):
        first, *parts = re.split(r"^# ---.*\n", file.read_text(), flags=re.M)
        for i, part in enumerate(parts or [""]):
            path = directory / f"{file.stem}_{i}.ebo"
            path.write_text(first + part)
            yield Program(f"{file.relative_to(ROOT)} #{i}: {part.strip()}", path, file.stem.split("_")[0])


def examples():
    for path in sorted((ROOT / "examples").rglob("*.ebo")):
        if "invalid" not in path.parts:
            yield Program(str(path.relative_to(ROOT)), path)


def random_programs(directory, seed, count):
    for start in range(0, count, 12):
        end = min(start + 12, count)
        options = dict(start=start, end=end, seed=seed % (2**64))
        batch = run(EBO, "apply", "lean/generate.ebo", "programs", json.dumps([options]))
        if batch.returncode:
            raise RuntimeError(batch.stderr)
        for i, text in zip(range(start, end), json.loads(batch.stdout), strict=True):
            path = directory / f"random_{i}.ebo"
            path.write_text(text)
            yield Program(f"random {i} of seed {seed}:\n{text}", path, "random")


def kept():
    """Whether the file that Example/Identities.lean is about is up to date."""
    file = ROOT / "lean/Ebo/Example/Open.lean"
    written = run(EBO, "proof", "lean", "integration/reflection/open.ebo")
    if written.stdout == file.read_text():
        return True
    print(f"{file} differs from what ebo proof lean writes", file=sys.stderr)
    return False


def sorting(directory, seed):
    """Test what RuleIr.lean assumes about two standard functions."""
    r = random.Random(seed)
    lists = [[r.randint(-3, 2 ** r.randint(1, 20)) for _ in range(r.randint(0, 60))] for _ in range(300)]
    path = directory / "sorting.ebo"
    calls = "".join(f"(order: sortOrder({l}), keys: uniqueKeys({l})).\n" for l in lists)
    path.write_text("...std::prelude.\n...std::collections.\n" + calls)
    found = json.loads(run(EBO, "run", "--json", path).stdout)["observations"]
    for numbers, result in zip(lists, found, strict=True):
        order = sorted(range(len(numbers)), key=lambda i: numbers[i])
        if result["order"] != order or sorted(result["keys"]) != sorted(set(numbers)):
            print(f"sortOrder or uniqueKeys is wrong on {numbers}", file=sys.stderr)
            return False
    print("sortOrder is stable and uniqueKeys keeps each number once, on 300 random lists.")
    return True


def guarded(step, program):
    if program.problem is None:
        try:
            step(program)
        except Mismatch as why:
            program.problem = str(why)


def summary(title, programs):
    states = collections.Counter(p.state for p in programs)
    total = sum((p.counts for p in programs), collections.Counter())
    print(f"{title.capitalize()}: {len(programs)} programs")
    print(f"  {states['rejected']} rejected by Ebo's linker or checker")
    print(f"  {len(programs) - states['rejected']} linked and translated")
    print(f"  {states['certified']} compiled and certified by Lean")
    print(f"  {total['graphs']} with the syntax graph that ebo reports")
    print(f"  {total['failing']} that `ebo run` ends with an error")
    print(f"  {total['results']} results in Lean:")
    print(f"    {total['proved']} proved, {total['unknown']} unsupported, "
          f"{total['limit']} at the step limit, {total['unproved']} values without a theorem")
    print(f"    {total['compared']} answers equal to Ebo's, "
          f"{total['agreed failures']} failures that Ebo shares, "
          f"{total['not compared']} not compared")
    if total["programs with file inputs"]:
        conditional = total["proved with file inputs"]
        print(f"    {total['proved'] - conditional} proved without file inputs, "
              f"{conditional} proved using explicit RDF inputs")
    if total["whole graphs"]:
        print(f"    {total['whole graphs']} graphs equal triple by triple")
    print(f"  {sum(p.problem is not None for p in programs)} PROBLEMS")


def rejection_controls(directory):
    """Exercise the independent comparator on native and damaged evidence."""
    native = []
    for program in cases(directory, [CASES / "patterns_rejected.ebo"]):
        result = run(EBO, "run", "--json", program.path)
        result.check_returncode()
        native.append(json.loads(result.stdout)["observations"])
    path = directory / "observations.json"
    path.write_text(json.dumps(native))
    result = run(EBO, "apply", "lean/rejections.ebo", "controls", f"@{path}")
    result.check_returncode()
    controls = json.loads(result.stdout)
    count = 0
    for i, (found, expected) in enumerate(zip(native, controls["expected"], strict=True)):
        for j, (actual, predicted) in enumerate(zip(found, expected, strict=True)):
            if not same(actual, predicted):
                raise AssertionError(f"case {i} result {j}: rejected evidence mismatch")
            count += 1
    if count != 15 or len(controls["negative"]) != 12:
        raise AssertionError("rejection control coverage changed")
    for i, (actual, predicted) in enumerate(controls["negative"]):
        if same(actual, predicted):
            raise AssertionError(f"accepted damaged evidence at control {i}")
    print("Rejected evidence: 15 native observations and 12 adversarial controls passed.")


def main():
    options = argparse.ArgumentParser()
    options.add_argument("files", nargs="*", type=Path)
    options.add_argument("--only", choices=["cases", "examples", "random", "rejections"])
    options.add_argument("--random", type=int, default=400, metavar="N")
    options.add_argument("--seed", type=int, default=0)
    asked = options.parse_args()
    with tempfile.TemporaryDirectory() as name, ThreadPoolExecutor(WORKERS) as pool:
        directory = Path(name)
        if asked.only == "rejections":
            if asked.files:
                options.error("rejection controls use a fixed fixture")
            return rejection_controls(directory)
        assumed = asked.files or asked.only == "examples" or sorting(directory, asked.seed)
        groups = {
            "cases": lambda: cases(directory),
            "examples": examples,
            "random": lambda: random_programs(directory, asked.seed, asked.random),
        }
        if asked.files:
            # A file of cases is split and judged as in the full run.
            given = [f.resolve() for f in asked.files]
            ours = [f for f in given if f.parent == CASES]
            groups = {
                "files": lambda: [Program(str(f), f) for f in given if f not in ours]
                + list(cases(directory, ours) if ours else [])
            }
        elif asked.only:
            groups = {asked.only: groups[asked.only]}
        groups = {title: list(find()) for title, find in groups.items()}
        programs = list(itertools.chain(*groups.values()))
        list(pool.map(translate, programs))
        ready = [p for p in programs if p.lean and not p.problem]
        small = [p for p in ready if p.expect]
        batches = [small[i : i + 8] for i in range(0, len(small), 8)]
        batches += [[p] for p in ready if not p.expect]
        list(pool.map(lambda b: lean(b, directory), batches))
        list(pool.map(lambda p: guarded(compare, p), ready))
        for program in programs:
            guarded(judge, program)
        for title, group in groups.items():
            summary(title, group)
    wrong = [p for p in programs if p.problem]
    for program in wrong:
        print(f"\n{program.name}\n{program.problem[:1500]}", file=sys.stderr)
    sys.exit(bool(wrong) or not assumed or not (asked.files or kept()))


if __name__ == "__main__":
    main()
