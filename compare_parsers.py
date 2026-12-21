"""Replay the reference suite against a built RDFx binary. Compare acceptance, formatting and tree shape."""

import argparse
import subprocess
import unittest
from collections import Counter
from contextlib import ExitStack
from functools import cache
from unittest.mock import patch

import test_examples
import test_grammar
import test_namespaces
from grammar import parse


def main() -> int:
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("binary", help="Path to the built rdfx executable")
    binary = cli.parse_args().binary
    counts = Counter()

    @cache
    def rust_accepts(source, start):
        result = subprocess.run(
            [binary, "check", "--start", start, "-"],
            check=False,
            input=source,
            encoding="utf-8",
            capture_output=True,
            timeout=5,
        )
        if result.returncode not in (0, 1):
            raise RuntimeError(f"{source!r}: {result.stderr}")
        counts[start] += 1
        return result.returncode == 0

    @cache
    def formatted(source, start):
        args = [binary, "fmt", "--start", start, "-"]
        result = subprocess.run(
            args, input=source, encoding="utf-8", capture_output=True, timeout=5, check=False
        )
        if result.returncode:
            raise AssertionError(f"Failed to format {start} {source!r}: {result.stderr}")
        again = subprocess.run(
            [*args[:-1], "--check", "-"],
            input=result.stdout,
            encoding="utf-8",
            capture_output=True,
            timeout=5,
            check=False,
        )
        if again.returncode:
            raise AssertionError(f"Unstable format for {start} {source!r}: {again.stderr}")
        return parse(result.stdout, start)

    def compare(source, start="program"):
        accepted = rust_accepts(source, start)
        try:
            tree = parse(source, start)
        except SyntaxError:
            if accepted:
                raise AssertionError(f"Only Rust accepted {start} {source!r}") from None
            raise
        if not accepted:
            raise AssertionError(f"Only Python accepted {start} {source!r}")
        if tree != formatted(source, start):
            raise AssertionError(f"Formatting changed the reference tree for {start} {source!r}")
        return tree

    suite = unittest.TestSuite()
    with ExitStack() as stack:
        for module in (test_examples, test_grammar, test_namespaces):
            stack.enter_context(patch.object(module, "parse", compare))
            suite.addTests(unittest.defaultTestLoader.loadTestsFromModule(module))
        outcome = unittest.TextTestRunner(failfast=True).run(suite)
    print(f"{counts.total()} distinct inputs by entry point: {dict(counts)}")
    print(f"{formatted.cache_info().currsize} accepted inputs checked for stable formatting")
    return int(not outcome.wasSuccessful())


if __name__ == "__main__":
    raise SystemExit(main())
