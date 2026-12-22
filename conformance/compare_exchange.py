"""Check portable wire identity, delta queries and journal replay through independent CLI processes."""

import argparse
import json
import subprocess
from collections import Counter
from pathlib import Path
from tempfile import TemporaryDirectory

from conformance.check_review import BO, EXAMPLES, FACTS, FELLOW, GRAPHS, LOGIC, X, sparql
from conformance.model import Context


def main(binary: Path, root: Path) -> None:
    def run(*args, error: str | None = None):
        response = subprocess.run(
            [binary, *args], cwd=root, capture_output=True, text=True, timeout=30, check=False
        )
        if error:
            assert response.returncode and not response.stdout and error in response.stderr, (
                response
            )
            return ""
        assert not response.returncode and not response.stderr, response.stderr
        return response.stdout

    def read(*args):
        return json.loads(run(*args))

    code = EXAMPLES / "data/program.ebo"
    assert read("data", "exchange", "inspect", code)["expression"] == "@0 * @0"
    copy = root / "copy.ebo"
    copy.write_text(run("data", "exchange", "roundtrip", code))
    for n in range(-4, 5):
        square = read("data", "exchange", "invoke", str(n), copy)
        assert square["result"] == str(n * n)
        assert square["steps"][-1]["inputs"] == [0, 0]
    copy.write_text(run("data", "exchange", "emit", "received", EXAMPLES / "math/exchange.ebo"))
    assert read("data", "exchange", "invoke", "7", copy)["result"] == "22"
    copy.write_text(run("data", "exchange", "emit", "filled", EXAMPLES / "math/binders.ebo"))
    assert read("data", "exchange", "inspect", copy)["free"] == ["?y"]
    run("data", "exchange", "invoke", copy, error="only closed")
    copy.write_text(code.read_text().replace("body product;", "body product; requires <urn:file>;"))
    run("data", "exchange", "invoke", "7", copy, error="authority denied")
    print("Two programs crossed a process boundary. Binder identity, captures and denials agree.")

    db = root / "history"
    seed = read("db", "commit", "--journal", db, "0", EXAMPLES / "review.ttl")
    head = seed["id"]
    original = run("db", "show", db, head)
    delta = root / "delta.ebo"
    shapes = root / "policy.ebo"
    shapes.write_text(
        f":: = <{X}>. sh:: = <http://www.w3.org/ns/shacl#>. "
        "s: sh::NodeShape {sh::targetClass Researcher; sh::property {sh::path email; sh::minCount 1}}."
    )
    facts = set(FACTS)
    states = [facts.copy()]
    edits = [LOGIC, GRAPHS, FELLOW, LOGIC, GRAPHS, FELLOW]
    for i, triple in enumerate(edits):
        delta.write_text(" ".join(f"<{term}>" for term in triple) + ".")
        edit = (delta, "-") if triple in facts else ("-", delta)
        head = read("db", "patch", db, head, *edit, "--name", f"revision {i}")["id"]
        facts.symmetric_difference_update([triple])
        states.append(facts.copy())
    delta.unlink()
    (db / ".pending-aborted").write_bytes(b'{"sequence":7,')
    assert read("db", "head", db)["id"] == head
    run("db", "patch", db, seed["id"], "-", shapes, error="J003")
    assert read("db", "head", db)["id"] == head
    history = read(
        "db",
        "watch",
        db,
        EXAMPLES / "queries/live.ebo",
        "works",
        "--infer",
        "subclass",
        "--by",
        "r",
        "--verify",
        "--shapes",
        shapes,
    )["revisions"]
    prior = set()
    for rev, state in zip(history, states, strict=True):
        answers = sparql(Context(tuple(state), "subclass"))
        keys = {binding[:2] for binding in answers}
        w = rev["watch"]
        assert rev["verified"] and set(map(tuple, w["keys"])) == keys
        assert w["witnesses"] == len(answers)
        assert set(map(tuple, w["added"])) == keys - prior
        assert set(map(tuple, w["removed"])) == prior - keys
        assert {group["by"][0]: group["count"] for group in w["counts"]} == Counter(
            k[0] for k in keys
        )
        targets = {X + name for name in ["cy", "di", "eli"]}
        if FELLOW in state:
            targets.add(X + "bo")
        for field in ("targets", "results"):
            assert {r["focus"] for r in rev["validation"][field]} == targets
        prior = keys
    assert history[1]["watch"]["evidenceChanged"] == [list(BO)]
    assert not history[2]["watch"]["evidenceChanged"]
    assert history[2]["watch"]["removed"] == [list(BO)]
    assert run("db", "show", db, seed["id"]) == original
    assert run("db", "show", db, history[2]["id"]) != original
    print(
        f"{len(states)} journal snapshots match fresh SPARQL, proof graphs, counts and target sets."
    )

    policy = root / "limit.ebo"
    policy.write_text(
        f":: = <{X}>. sh:: = <http://www.w3.org/ns/shacl#>. "
        "s: sh::NodeShape {sh::targetNode bo; sh::property {sh::path employer; sh::maxCount 1}}."
    )
    program = root / "aliases.ebo"
    program.write_text(f":: = <{X}>. employers=pattern(?e){{bo employer ?e.}}.")
    for explicit in [False, True]:
        store = root / f"aliases-{explicit}"
        delta.write_text(
            f":: = <{X}>. west <http://www.w3.org/2002/07/owl#sameAs> lab. bo employer west."
            + (" bo employer lab." if explicit else "")
        )
        base = read("db", "commit", "--journal", store, "0", delta)["id"]
        delta.write_text(f":: = <{X}>. bo employer west.")
        read("db", "patch", store, base, delta, "-", "--name", "drop west")
        before, after = read(
            "db",
            "watch",
            store,
            program,
            "employers",
            "--infer",
            "owlRL",
            "--verify",
            "--shapes",
            policy,
        )["revisions"]
        assert len(before["watch"]["keys"]) == 2 and not before["validation"]["conforms"]
        assert len(after["watch"]["keys"]) == 2 * int(explicit)
        assert after["validation"]["conforms"] != explicit
    print("Both alias histories and the last-support deletion agree with the asserted edges.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    with TemporaryDirectory() as tmp:
        main(parser.parse_args().binary.resolve(), Path(tmp))
