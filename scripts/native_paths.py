"""Use the same path spellings for native compilation and the distribution check."""

import os
import subprocess
import sys
from pathlib import Path


def roots(source, build=None, sysroot=None):
    # The last matching rustc rule wins. Bind specific roots after their parents.
    home = Path.home()
    candidates = [
        (home, "/ebo-home"),
        (os.getenv("RUNNER_TEMP"), "/ebo-temp"),
        (os.getenv("CARGO_HOME") or home / ".cargo", "/ebo-cargo"),
        (os.getenv("RUSTUP_HOME") or home / ".rustup", "/ebo-rust"),
        (sysroot, "/ebo-sysroot"),
        (os.getenv("GITHUB_WORKSPACE"), "/ebo-source"),
        (source, "/ebo-source"),
        (os.getenv("CARGO_TARGET_DIR") or source / "target", "/ebo-target"),
    ]
    logical = Path(os.environ.get("PWD") or source)
    if logical.resolve() == source.resolve():
        candidates.append((logical, "/ebo-source"))
    if build is not None:
        candidates.append((build, "/ebo-build"))
    result = {}
    for path, replacement in candidates:
        if not path:
            continue
        path = source / path
        for spelling in (path, path.resolve()):
            if spelling != Path("/"):
                result[spelling] = replacement
    return dict(sorted(result.items(), key=lambda entry: len(entry[0].parts)))


def rustflags(source, sysroot):
    flags = ["--remap-path-scope=macro,debuginfo,object"]
    if sys.platform == "darwin":
        # Apple ld can retain absolute object paths in its debug map (N_OSO).
        flags.append("-Clink-arg=-Wl,-S")
    for path, replacement in roots(source, sysroot=sysroot).items():
        if "\x1f" in str(path):
            raise ValueError("A build path contains Cargo's flag separator")
        flags.append(f"--remap-path-prefix={path}={replacement}")
    return flags


def reject_paths(data, paths, label):
    for path in paths:
        raw = os.fsencode(path)
        if raw + b"/" in data or raw + b"\0" in data or data.endswith(raw):
            raise ValueError(f"Local build path in {label}. Rebuild with scripts/build_native.sh")


if __name__ == "__main__":
    sysroot = subprocess.check_output(["rustc", "--print", "sysroot"], text=True).strip()
    print("\x1f".join(rustflags(Path.cwd(), sysroot)))
