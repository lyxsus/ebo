#!/usr/bin/env python3
"""Expose the kernel reduction of a failing closed rule case, not a certificate."""
import subprocess
import tempfile
from pathlib import Path

from programs import CASES, ROOT, cases, translate


PROBES = """
-- Reduce the guards independently to reveal an opaque or stuck term.
set_option pp.maxDepth 20
#reduce ("?x".startsWith "?")
#reduce decide ("?x".utf8ByteSize < 2)
#reduce ([Ebo.Part.var "?x", Ebo.Part.name "urn:x:p"].contains (.var "?x"))
#reduce Ebo.checkedRule
  [(.var "?x", .name "urn:x:p", .var "?y"),
   (.var "?y", .name "urn:x:p", .var "?z")]
  (.var "?x", .name "urn:x:p", .var "?z")
#reduce program.answer Ebo.Host.unknown 24 0
#reduce program.candidate 24 0
#reduce program.answer Ebo.Host.unknown 1000 0
"""


def main():
    with tempfile.TemporaryDirectory(prefix="ebo-rule-diagnostic-") as temporary:
        directory = Path(temporary)
        failing = next(cases(directory, [CASES / "answers_rules.ebo"]))
        translate(failing)
        if not failing.lean:
            raise RuntimeError("Could not translate the existing rule fixture")
        source = failing.lean
        if "#certify files program" not in source or "#answers program" not in source:
            raise RuntimeError("Unexpected generated certificate layout")
        source = source.replace("#certify files program", "", 1)
        source = source.replace("#answers program", PROBES, 1)
        path = directory / "rule.lean"
        path.write_text(source)
        print(f"Kernel reduction diagnostic for {failing.name}", flush=True)
        subprocess.run(
            ["lake", "env", "lean", str(path)],
            cwd=ROOT / "lean",
            check=True,
            timeout=90,
        )


if __name__ == "__main__":
    main()
