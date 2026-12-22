"""Check namespace propagation, shared work identities and shortlist policy through the CLI."""

import argparse
import json
import subprocess
from collections import Counter
from itertools import product
from pathlib import Path
from tempfile import TemporaryDirectory

from test_namespaces import propagate


def request(cli: Path, root: Path, command: str, *, incomplete=False):
    completed = subprocess.run(
        [cli, *command.split(), "--json", str(root / "main.ebo")],
        cwd=root.parent,
        check=False,
        text=True,
        capture_output=True,
    )
    expected_diagnostic = "[P004]" in completed.stderr if incomplete else not completed.stderr
    if completed.returncode != int(incomplete) or not expected_diagnostic:
        raise AssertionError((completed.returncode, completed.stderr))
    return json.loads(completed.stdout)


def namespaces(cli: Path, root: Path):
    # Batch the 27 independent local assignments as distinct names. An outer
    # module ensures even disconnected vertices appear in the link report.
    paths = [root / f"m{i}.ebo" for i in range(3)]
    (root / "main.ebo").write_text(
        "".join(f'm{i} = import("./{p.name}").\n' for i, p in enumerate(paths))
    )
    links = [(i, j) for i in range(3) for j in range(3) if i != j]
    assignments = list(product((None, "X", "Y"), repeat=3))
    counts = Counter()
    for mask in range(64):
        edges = [pair for bit, pair in enumerate(links) if mask & 1 << bit]
        for i, path in enumerate(paths):
            lines = [f'm{j} = import("./m{j}.ebo"). reexport(m{j}).' for a, j in edges if a == i]
            lines.extend(f"x{k} = <urn:test:{s[i]}>." for k, s in enumerate(assignments) if s[i])
            path.write_text("\n".join(lines))
        modules = {
            Path(m["location"]).name: m["exports"]
            for m in request(cli, root, "package link")["modules"]
        }
        for k, local in enumerate(assignments):
            expected = propagate(edges, local)
            for i, path in enumerate(paths):
                report = modules[path.name].get(f"x{k}", {})
                got = [c["iri"] for c in report.get("candidates", [])]
                wanted = sorted(f"urn:test:{s}" for s in expected[i])
                if sorted(got) != wanted:
                    raise AssertionError((edges, local, i, wanted, got))
                if i == 0:
                    counts[len(got)] += 1
    if counts != {0: 224, 1: 1024, 2: 480}:
        raise AssertionError(counts)
    print(
        "1,728 namespace cases, all three modules agree. First module has 224 missing, 1,024 unique and 480 ambiguous."
    )


def witnesses(cli: Path, root: Path):
    # One reviewer, three possible works, three independent facts per work.
    # Compare all assignments as well as projected membership. Every call
    # reuses the same parameterized pattern in a separate lexical module.
    (root / "lib.ebo").write_text(
        ":: = <urn:t:>. onTopic(t) = pattern(?r, ?w) { ?w { author ?r; topic $t }. }."
    )
    prelude = """
    :: = <urn:t:>. lib = import("./lib.ebo").
    a = lib::onTopic(graphs). b = lib::onTopic(logic).
    same = project(a & b, ?r).
    separate = project(a, ?r) & project(b, ?r).
    """
    counts = Counter()
    for low in range(0, 512, 32):
        lines = [prelude]
        cases = {}
        for mask in range(low, low + 32):
            bits = [(mask >> (3 * j)) & 7 for j in range(3)]
            facts = " ".join(
                f"w{j} {atom}."
                for j, bit in enumerate(bits)
                for flag, atom in [(1, "author bo"), (2, "topic graphs"), (4, "topic logic")]
                if bit & flag
            )
            lines.append(f"g{mask} = snapshot(graph {{ {facts} }}).")
            graphs = {f"urn:t:w{j}" for j, b in enumerate(bits) if b & 3 == 3}
            logic = {f"urn:t:w{j}" for j, b in enumerate(bits) if b & 5 == 5}
            together = {(w, w) for w in graphs & logic}
            independent = set(product(graphs, logic))
            counts[bool(together), bool(independent)] += 1
            for plan, expected in [("same", together), ("separate", independent)]:
                name = f"{plan}{mask}"
                lines.append(f"{name} = match(g{mask}, {plan}). why({name}, r: bo).")
                cases[name] = expected
        (root / "main.ebo").write_text("\n".join(lines))
        report = request(cli, root, "run")
        for (name, expected), why in zip(cases.items(), report["observations"], strict=True):
            rows = report["values"][name]
            got = {tuple(step["bindings"]["?w"] for step in proof) for proof in why["witnesses"]}
            keys = [["urn:t:bo"]] if expected else []
            if (got, rows["witness_count"], rows["keys"]) != (expected, len(expected), keys):
                raise AssertionError((name, expected, got, rows))
    if counts != {(False, False): 307, (True, True): 169, (False, True): 36}:
        raise AssertionError(counts)
    print(
        "512 shared-variable graphs agree on keys and complete witness pairs. 307 neither, 169 both, 36 separate only."
    )


def shortlist(cli: Path, root: Path):
    examples = Path(__file__).resolve().parent.parent / "examples" / "queries"
    (root / "library.ebo").write_bytes((examples / "library.ebo").read_bytes())
    src = (examples / "shortlist.ebo").read_text(encoding="utf-8")
    policy = src[src.index("colleague(p) =") : src.index("rows = match")]
    optional = (
        "q optedIn bo.",
        "bo: Researcher.",
        "a1 author bo.",
        "a2 author bo.",
        "q author ada.",
        "ada employer lab.",
        "bo employer lab.",
        "q author bo.",
    )
    counts = Counter()
    # The topic is fixed. A reviewer who wrote q gets q itself as an
    # additional distinct work, then faces the author conflict.
    for authors, employers in product((False, True), repeat=2):
        closed = ", ".join(
            name for name, yes in [("author", authors), ("employer", employers)] if yes
        )
        lines = [
            '...std::rdf::prelude. :: = <https://example.org/review/>. lib = src::"./library.ebo".',
            policy,
        ]
        expected = []
        for i, flags in enumerate(product((False, True), repeat=len(optional))):
            opted, typed, first, second, ada, ada_lab, bo_lab, self_author = flags
            facts = " ".join(f for f, yes in zip(optional, flags, strict=True) if yes)
            lines.append(
                f"ctx{i} = snapshot(graph {{ q topic t. a1 topic t. a2 topic t. {facts} }}, complete: [{closed}])."
            )
            lines.append(f"r{i} = match(ctx{i}, eligible(q, 2)). whyNot(r{i},r:bo).")
            if not (opted and typed):
                outcome = "missing_positive_evidence"
            elif sum([first, second, self_author]) < 2:
                outcome = "insufficient_count"
            elif self_author or (ada and ada_lab and bo_lab):
                outcome = "excluded"
            elif not (authors and employers):
                outcome = "incomplete"
            else:
                outcome = "present"
            expected.append(outcome)
        (root / "main.ebo").write_text("\n".join(lines))
        report = request(cli, root, "run", incomplete="incomplete" in expected)
        for i, (want, obs) in enumerate(zip(expected, report["observations"], strict=True)):
            got = "present" if obs["present"] else obs["reason"]["kind"]
            keys = report["values"][f"r{i}"]["keys"]
            if got != want or keys != (
                [["https://example.org/review/bo"]] if want == "present" else []
            ):
                raise AssertionError((closed, i, want, got, keys))
            counts[got] += 1
    print(f"{sum(counts.values()):,} shortlist variants agree. {dict(counts)}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("cli", type=Path)
    cli = parser.parse_args().cli.resolve()
    with TemporaryDirectory() as temp:
        root = Path(temp)
        namespaces(cli, root)
        witnesses(cli, root)
        shortlist(cli, root)


if __name__ == "__main__":
    main()
